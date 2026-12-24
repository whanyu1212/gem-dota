//! Packet-end positions from the incremental entity table (Manta entity.go,
//! Clarity Entities.java, OpenDota Parse.java getPreciseLocation).

use super::InventoryHistory;
use super::courier::CourierTracker;
use super::fields::{PositionPaths, read_integer};
use super::visibility::{CanonicalHeroes, HERO_PREFIX, PLAYERS};
use crate::replay::EntityReplayState;
use crate::schema::{FieldPath, SendTableSchema};
use crate::state::entities::{Entity, EntityManager, INDEX_BITS, SLOT_MASK, resolve_field};
use crate::world::StateLayers;
use std::sync::Arc;

/// A living entity's last selected packet and the origin of its coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Movement {
    pub handle: u32,
    pub position: (f32, f32),
    pub sample_tick: u32,
    pub position_tick: u32,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Point {
    pub(crate) sampled: u32,
    pub(crate) changed: u32,
    pub(crate) xy: (f32, f32),
}

/// One uninterrupted live binding. A return to life starts a new segment
/// even if handle and position are identical.
#[derive(Debug, Clone)]
pub(crate) struct Segment {
    pub(crate) handle: u32,
    pub(crate) name: Option<Arc<str>>,
    pub(crate) end: Option<u32>,
    pub(crate) points: Vec<Point>,
}

#[derive(Debug, Default, Clone)]
pub(crate) struct Track {
    pub(crate) segments: Vec<Segment>,
    // Raw changes between selected packets are never exposed until sampled.
    pending: Option<Point>,
}

impl Track {
    fn close(&mut self, tick: u32) {
        if let Some(last) = self.segments.last_mut() {
            last.end.get_or_insert(tick);
        }
        self.pending = None;
    }

    fn observe(
        &mut self,
        tick: u32,
        due: bool,
        handle: u32,
        name: Option<&Arc<str>>,
        xy: (f32, f32),
    ) {
        let current = self
            .segments
            .last_mut()
            .filter(|s| s.end.is_none() && s.handle == handle && s.name.as_ref() == name);
        let point = Point {
            sampled: tick,
            changed: tick,
            xy,
        };
        let Some(segment) = current else {
            self.close(tick);
            self.segments.push(Segment {
                handle,
                name: name.cloned(),
                end: None,
                points: vec![point],
            });
            return;
        };
        // A segment always starts with a point. The latest packet wins if
        // multiple updates share a tick, even on a forced first sample.
        let last = segment
            .points
            .last_mut()
            .expect("segments start with a position");
        if last.sampled == tick {
            *last = Point {
                changed: if last.xy == xy { last.changed } else { tick },
                ..point
            };
            return;
        }
        if self.pending.as_ref().unwrap_or(last).xy != xy {
            self.pending = Some(point);
        }
        if due && let Some(change) = self.pending.take() {
            segment.points.push(Point {
                sampled: tick,
                ..change
            });
        }
    }

    fn at(&self, tick: u32, sampled: u32, name: Option<&str>) -> Option<Movement> {
        self.sample_if(tick, sampled, |s| s.name.as_deref() == name)
    }

    fn sample_if(
        &self,
        tick: u32,
        sampled: u32,
        matches: impl FnOnce(&Segment) -> bool,
    ) -> Option<Movement> {
        let i = self
            .segments
            .partition_point(|s| s.points[0].sampled <= tick);
        let segment = self.segments[..i].last()?;
        if !matches(segment) || segment.end.is_some_and(|end| tick >= end) {
            return None;
        }
        let n = segment.points.partition_point(|p| p.sampled <= tick);
        let p = segment.points[..n].last()?;
        Some(Movement {
            handle: segment.handle,
            position: p.xy,
            sample_tick: sampled.max(p.sampled),
            position_tick: p.changed,
        })
    }
}

/// All tracks share the actual packet schedule. Stationary periods need no
/// repeated per-entity samples. Courier indices follow CourierTracker histories.
#[derive(Debug, Default, Clone)]
pub struct MovementHistory {
    pub(crate) ticks: Vec<u32>,
    pub(crate) heroes: [Track; PLAYERS],
    pub(crate) couriers: Vec<Track>,
}

impl MovementHistory {
    fn sample_at(&self, tick: u32) -> u32 {
        let n = self.ticks.partition_point(|&t| t <= tick);
        self.ticks[..n].last().copied().unwrap_or_default()
    }

    pub(crate) fn hero_at(&self, player: usize, name: &str, tick: u32) -> Option<Movement> {
        self.heroes
            .get(player)?
            .at(tick, self.sample_at(tick), Some(name))
    }

    // The visibility timeline supplies one continuous visible binding. At a
    // reveal, an older sample may still belong to the preceding hidden period.
    pub(crate) fn hero_observation(
        &self,
        player: usize,
        identity: (u32, u32),
        visible_from: u32,
        through: u32,
    ) -> Option<(u32, (f32, f32))> {
        let track = self.heroes.get(player)?;
        let sample = track.sample_if(through, self.sample_at(through), |segment| {
            (segment.handle & SLOT_MASK, segment.handle >> INDEX_BITS) == identity
        })?;
        // Re-observe stationary coordinates at the selected packet. Their
        // original change tick may disclose activity while hidden.
        (sample.sample_tick >= visible_from).then_some((sample.sample_tick, sample.position))
    }

    pub(crate) fn courier_at(&self, index: usize, tick: u32) -> Option<Movement> {
        self.couriers
            .get(index)?
            .at(tick, self.sample_at(tick), None)
    }
}

struct Paths {
    life: Option<FieldPath>,
    position: PositionPaths,
}

impl Paths {
    fn read(&self, e: &Entity) -> Option<(f32, f32)> {
        if !e.active || read_integer(e, &self.life) != Some(0) {
            return None;
        }
        let (x, y) = self.position.read(e)?;
        let (x, y) = (x as f32, y as f32);
        (x.is_finite() && y.is_finite()).then_some((x, y))
    }
}

pub(super) struct MovementTracker {
    pub history: Box<MovementHistory>,
    hz: u8,
    layers: StateLayers,
    paths: Vec<Option<Box<Paths>>>,
    epoch: Option<u64>,
    packet: (u64, u64),
    last_tick: u32,
}

impl MovementTracker {
    pub fn new(hz: u8, layers: StateLayers) -> Self {
        Self {
            history: Box::default(),
            hz,
            layers,
            paths: Vec::new(),
            epoch: None,
            packet: (0, 0),
            last_tick: 0,
        }
    }

    pub fn on_schema(&mut self, schema: &SendTableSchema) {
        self.epoch = None;
        self.packet = (0, 0);
        self.paths.clear();
        self.paths.resize_with(schema.serializers().len(), || None);
        for &id in schema.roots() {
            let name = &schema.serializers()[id.index()].name;
            if name.starts_with(HERO_PREFIX) || name.starts_with("CDOTA_Unit_Courier") {
                self.paths[id.index()] = Some(Box::new(Paths {
                    life: resolve_field(schema, id, "m_lifeState"),
                    position: PositionPaths::resolve(schema, id),
                }));
            }
        }
    }

    fn due(&mut self, tick: u32) -> bool {
        // Anchor to demo tick zero. Do not round the interval, drift after
        // gaps, or invent samples for buckets without an entity packet.
        let bucket = |t: u32| u64::from(t) * u64::from(self.hz) / 30;
        let ticks = &mut self.history.ticks;
        if let Some(&last) = ticks.last()
            && bucket(last) == bucket(tick)
        {
            return last == tick;
        }
        ticks.push(tick);
        true
    }

    // A CREATE can replace even the same serial and class. End the old
    // binding before observing the final occupant at packet end.
    pub fn on_departure(&mut self, tick: u32, entity: &Entity) {
        if tick < self.last_tick {
            return;
        }
        let tracks: &mut [Track] = if entity.class_name.starts_with(HERO_PREFIX) {
            &mut self.history.heroes
        } else if entity.class_name.starts_with("CDOTA_Unit_Courier") {
            &mut self.history.couriers
        } else {
            return;
        };
        for track in tracks {
            if track
                .segments
                .last()
                .is_some_and(|s| s.handle == entity.handle())
            {
                track.close(tick);
            }
        }
    }

    // Consume the packet identity even for out-of-order ticks. Otherwise
    // a later frame without entity data can appear to carry a fresh sample.
    fn accept_packet(&mut self, tick: u32, manager: &EntityManager) -> bool {
        let reset = self.epoch != Some(manager.slot_epoch());
        let sequence = (manager.slot_epoch(), manager.packet_sequence());
        let applied = sequence.1 != 0 && sequence != self.packet;
        self.packet = sequence;
        if tick < self.last_tick {
            return false;
        }
        self.last_tick = tick;
        if reset {
            for track in self
                .history
                .heroes
                .iter_mut()
                .chain(&mut self.history.couriers)
            {
                track.close(tick);
            }
            self.epoch = Some(manager.slot_epoch());
        }
        applied
    }

    pub fn on_packet_end(
        &mut self,
        state: EntityReplayState<'_>,
        heroes: &CanonicalHeroes,
        inventories: Option<&[InventoryHistory; PLAYERS]>,
        couriers: Option<&CourierTracker>,
    ) {
        let tick = state.tick;
        let manager = state.manager;
        if !self.accept_packet(tick, manager) {
            return;
        }
        let due = self.due(tick);
        let position = |e: &Entity| self.paths.get(e.serializer?.index())?.as_ref()?.read(e);

        if self.layers.contains(StateLayers::HEROES)
            && let Some(inventories) = inventories
        {
            let handles = heroes.movement_handles(manager);
            for (pid, track) in self.history.heroes.iter_mut().enumerate() {
                let current = inventories[pid]
                    .status
                    .current_hero(manager)
                    .filter(|(e, _)| handles[pid] == Some(e.handle()));
                if let Some((e, name)) = current
                    && let Some(xy) = position(e)
                {
                    track.observe(tick, due, e.handle(), Some(name), xy);
                } else {
                    track.close(tick);
                }
            }
        }
        if self.layers.contains(StateLayers::COURIERS)
            && let Some(couriers) = couriers
        {
            let tracks = &mut self.history.couriers;
            tracks.resize_with(couriers.histories.len(), Track::default);
            for &i in &couriers.live {
                let handle = couriers.histories[i].handle;
                if let Some(xy) = manager.find_by_handle(handle).and_then(position) {
                    tracks[i].observe(tick, due, handle, None, xy);
                } else {
                    tracks[i].close(tick);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
