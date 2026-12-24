//! Compact interval lookup in unpaused ticks. Observed event membership
//! always uses replay ticks, including inside a pause.

use super::{Event, Evidence, GameClock, Positions, Replay, TICKS_PER_SECOND, TrackingLaunch, Xy};
use crate::state::game_clock::GamePause;

const BUCKET: usize = 64;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProjectileState {
    pub events: Vec<Event>,
    pub linear: Vec<LinearFlight>,
    pub estimated_tracking: Option<Vec<TrackingEstimate>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LinearFlight {
    pub launch: Event,
    pub estimated_position: Option<Xy>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrackingEstimate {
    pub launch: Event,
    pub origin: Xy,
    pub destination: Xy,
    pub position: Xy,
    pub source_before_delta: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Path {
    pub(crate) origin: Xy,
    pub(crate) destination: Xy,
    pub(crate) duration: f64,
    pub(crate) source_before_delta: bool,
}

impl Path {
    pub(super) fn resolve(
        s: &TrackingLaunch,
        r: &Replay,
        p: &mut Positions,
        before: Option<Xy>,
    ) -> Option<Self> {
        if s.target_projectile_handle.is_some() {
            return None;
        }
        let speed = s.speed.filter(|v| *v > 0)?;
        let current = if s.from_location {
            s.source_position
        } else {
            p.read(r, s.source_handle)
        };
        let origin = current.or(before)?;
        let destination = s.target_position.or_else(|| p.read(r, s.target_handle))?;
        let distance =
            f64::from(destination.0 - origin.0).hypot(f64::from(destination.1 - origin.1));
        (distance > 0.).then_some(Self {
            origin,
            destination,
            source_before_delta: current.is_none(),
            duration: distance * TICKS_PER_SECOND / f64::from(speed),
        })
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Interval {
    pub(crate) event: usize,
    pub(crate) end: Option<u32>,
    pub(crate) path: Option<Path>,
}

#[derive(Debug, Clone, Default)]
pub struct History {
    pub(crate) events: Vec<Event>,
    pub(crate) flights: Vec<Interval>,
    buckets: Vec<Vec<usize>>,
    pub(crate) horizon: u32,
    pub(crate) observed_clock: GameClock,
}

fn game_tick(clock: &GameClock, tick: u32) -> u32 {
    clock
        .unpaused_tick(i64::from(tick))
        .clamp(0, i128::from(tick)) as u32
}

impl History {
    pub(super) fn open(&mut self, event: usize, path: Option<Path>) -> usize {
        let index = self.flights.len();
        self.flights.push(Interval {
            event,
            end: None,
            path,
        });
        index
    }

    pub(super) fn close(&mut self, index: Option<usize>, tick: u32) {
        if let Some(i) = index {
            self.flights[i].end = Some(tick);
        }
    }

    // The final GameClock may backdate a pause or correct its duration later.
    // Use only transitions seen by the end of each successfully decoded packet.
    pub(super) fn observe_clock(&mut self, tick: u32, paused: bool) {
        self.horizon = tick;
        let pauses = &mut self.observed_clock.pauses;
        if let Some(open) = pauses.last_mut().filter(|p| p.end_tick.is_none()) {
            if !paused {
                open.end_tick = Some(i64::from(tick));
            }
        } else if paused {
            pauses.push(GamePause {
                start_tick: i64::from(tick),
                end_tick: None,
            });
        }
    }

    pub(super) fn index(&mut self, replay: &Replay) {
        // Failed dispatch may have advanced replay.tick past the last complete packet.
        if replay.parse_error.is_none() {
            self.horizon = replay.tick;
        }
        let horizon = self.horizon;
        let clock = &self.observed_clock;
        self.events.shrink_to_fit();
        self.flights.shrink_to_fit();
        // Bound both the directory and all references on sparse or corrupt
        // inputs. An empty directory falls back to scanning the same intervals.
        let count = game_tick(clock, horizon) as usize / BUCKET + 1;
        let mut budget = self.events.len().saturating_mul(8);
        if count > budget {
            return;
        }
        let mut buckets = vec![Vec::new(); count];
        for (i, f) in self.flights.iter().enumerate() {
            let start = self.events[f.event].tick;
            if start > horizon || f.end.is_some_and(|end| end <= start) {
                continue;
            }
            let first = game_tick(clock, start);
            let mut last = game_tick(clock, f.end.map_or(horizon, |end| end - 1).min(horizon));
            if let Some(path) = f.path {
                last = last.min(first.saturating_add(path.duration.ceil() as u32));
            }
            let (a, b) = (first as usize / BUCKET, last as usize / BUCKET);
            if a > b || b >= count {
                return;
            }
            let Some(left) = budget.checked_sub(b - a + 1) else {
                return;
            };
            budget = left;
            for bucket in &mut buckets[a..=b] {
                bucket.push(i)
            }
        }
        self.buckets = buckets;
    }

    pub(crate) fn at(&self, tick: u32, estimate: bool) -> ProjectileState {
        let clock = &self.observed_clock;
        let mut state = ProjectileState {
            estimated_tracking: estimate.then(Vec::new),
            ..Default::default()
        };
        if tick > self.horizon {
            return state;
        }
        let first = self.events.partition_point(|e| e.tick < tick);
        state.events.extend(
            self.events[first..]
                .iter()
                .take_while(|e| e.tick == tick)
                .cloned(),
        );
        let now = game_tick(clock, tick);
        let mut visit = |f: &Interval| {
            let event = &self.events[f.event];
            if event.tick > tick || f.end.is_some_and(|end| end <= tick) {
                return;
            }
            let age = now.saturating_sub(game_tick(clock, event.tick));
            match &event.data {
                Evidence::Linear(l) => {
                    let estimated_position =
                        l.origin.zip(l.velocity).filter(|_| l.supported).and_then(
                            |((x, y), (vx, vy))| {
                                let dt = age as f32 / TICKS_PER_SECOND as f32;
                                let (x, y) = (x + vx * dt, y + vy * dt);
                                (x.is_finite() && y.is_finite()).then_some((x, y))
                            },
                        );
                    state.linear.push(LinearFlight {
                        launch: event.clone(),
                        estimated_position,
                    });
                }
                Evidence::Tracking(_) => {
                    let (Some(p), Some(out)) = (f.path, &mut state.estimated_tracking) else {
                        return;
                    };
                    let fraction = f64::from(age) / p.duration;
                    if fraction >= 1. {
                        return;
                    }
                    let (x, y) = p.origin;
                    let (u, v) = p.destination;
                    out.push(TrackingEstimate {
                        launch: event.clone(),
                        origin: p.origin,
                        destination: p.destination,
                        position: (x + (u - x) * fraction as f32, y + (v - y) * fraction as f32),
                        source_before_delta: p.source_before_delta,
                    });
                }
                _ => {}
            }
        };
        if let Some(ids) = self.buckets.get(now as usize / BUCKET) {
            for &i in ids {
                visit(&self.flights[i])
            }
        } else {
            for flight in &self.flights {
                visit(flight)
            }
        }
        state
    }
}
