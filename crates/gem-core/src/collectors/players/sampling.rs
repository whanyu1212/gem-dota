//! Dense and minute sampling share one eligibility check per replay tick.

use crate::replay::EntityReplayState;

const DENSE_TICKS: u32 = 30;
const MINUTE_TICKS: u32 = 1800;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(super) enum SampleKind {
    Dense,
    Minute,
}

#[derive(Default)]
pub(super) struct Sampling {
    game_start: Option<u32>,
    last_check: Option<u32>,
    last_dense: Option<u32>,
    last_minute: Option<i64>,
    ended: bool,
}

impl Sampling {
    #[inline]
    pub(super) fn started(&self) -> bool {
        self.game_start.is_some()
    }

    /// The horn can arrive after another entity already triggered this tick's check.
    #[inline]
    pub(super) fn observe_start(&mut self, state: EntityReplayState<'_>) -> bool {
        if self.game_start.is_some() {
            return false;
        }
        let Some(start) = state.clock.clock.game_start_tick else {
            return false;
        };
        self.game_start = Some(start);
        self.last_dense = Some(start);
        let game_time = state.clock.game_time_s;
        if game_time.is_none() {
            self.last_check = None;
        }
        game_time == Some(0)
            && self.last_check == Some(start)
            && self.sample_minute(start, game_time)
    }

    pub(super) fn on_change(&mut self, state: EntityReplayState<'_>) -> Option<SampleKind> {
        let tick = state.tick;
        if self.last_check == Some(tick) {
            return None;
        }
        self.last_check = Some(tick);
        if self.ended {
            return None;
        }
        let minute = self.sample_minute(tick, state.clock.game_time_s);
        let dense = self
            .last_dense
            .is_none_or(|last| tick.saturating_sub(last) >= DENSE_TICKS);
        if dense {
            self.last_dense = Some(tick);
        }
        if minute {
            Some(SampleKind::Minute)
        } else {
            dense.then_some(SampleKind::Dense)
        }
    }

    fn sample_minute(&mut self, tick: u32, game_time: Option<i64>) -> bool {
        let Some(start) = self.game_start else {
            return false;
        };
        let minute = match game_time {
            Some(seconds) if seconds >= 0 && seconds % 60 == 0 => seconds / 60,
            Some(_) => return false,
            None => match tick.checked_sub(start) {
                Some(elapsed) => i64::from(elapsed / MINUTE_TICKS),
                None => return false,
            },
        };
        if self.last_minute.is_some_and(|previous| minute <= previous) {
            return false;
        }
        self.last_minute = Some(minute);
        true
    }

    pub(super) fn end(&mut self) {
        self.ended = true;
    }

    pub(super) fn ended(&self) -> bool {
        self.ended
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{replay::Replay, schema::SendTableSchema, state::entities::EntityManager};

    #[test]
    fn samples_minute_after_horn() {
        let mut sampling = Sampling::default();
        let mut replay = Replay::default();
        replay.entity_manager = Some(EntityManager::new(SendTableSchema::default()));
        replay.tick = 120;

        assert_eq!(
            sampling.on_change(replay.entity_state().unwrap()),
            Some(SampleKind::Dense)
        );
        replay.clock.clock.game_start_tick = Some(120);
        replay.clock.game_time_s = Some(0);
        assert!(sampling.observe_start(replay.entity_state().unwrap()));
        assert_eq!(sampling.on_change(replay.entity_state().unwrap()), None);
        assert!(!sampling.observe_start(replay.entity_state().unwrap()));

        replay.tick = 1920;
        replay.clock.game_time_s = Some(60);
        assert_eq!(
            sampling.on_change(replay.entity_state().unwrap()),
            Some(SampleKind::Minute)
        );
        replay.tick = 1921;
        assert_eq!(sampling.on_change(replay.entity_state().unwrap()), None);
        replay.tick = 1950;
        replay.clock.game_time_s = Some(61);
        assert_eq!(
            sampling.on_change(replay.entity_state().unwrap()),
            Some(SampleKind::Dense)
        );
        sampling.end();
        replay.tick = 1980;
        assert_eq!(sampling.on_change(replay.entity_state().unwrap()), None);
    }
}
