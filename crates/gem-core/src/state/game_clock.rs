//! Replay and network tick conversion, pause tracking and OpenDota's separate
//! tick-start and combat-log clocks (Parse.java).

use crate::proto::DotaGameState;
use std::fmt;

const TICKS_PER_SECOND: f64 = 30.0;

/// Failure converting an engine timestamp to whole seconds or a replay tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockError {
    Nan,
    Overflow,
}
impl fmt::Display for ClockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Nan => "cannot convert NaN clock value to integer",
            Self::Overflow => "clock value outside integer range",
        })
    }
}
impl std::error::Error for ClockError {}

fn integer(value: f64) -> Result<i64, ClockError> {
    if value.is_nan() {
        return Err(ClockError::Nan);
    }
    // The upper endpoint rounds to 2^63 when converted to double.
    if !(i64::MIN as f64..-(i64::MIN as f64)).contains(&value) {
        return Err(ClockError::Overflow);
    }
    Ok(value as i64)
}

// Python divides integer ticks by integer 30 before rounding the result to a double.
// Splitting whole seconds from the remainder avoids rounding a large numerator twice.
fn seconds_from_ticks(ticks: i128) -> f64 {
    const EXACT_INTEGER: u128 = 1 << 53;
    if ticks.unsigned_abs() <= EXACT_INTEGER {
        return ticks as f64 / TICKS_PER_SECOND;
    }
    let whole = ticks / 30;
    let remainder = ticks % 30;
    if whole.unsigned_abs() < EXACT_INTEGER {
        return whole as f64 + remainder as f64 / TICKS_PER_SECOND;
    }
    // At this magnitude adjacent floats are at least two seconds apart. Their
    // midpoint is integral, so any nonzero fraction breaks a tie in its direction.
    (whole * 2 + remainder.signum()) as f64 / 2.0
}

fn live_seconds(time: f64) -> Result<i64, ClockError> {
    integer(time + 0.5)
}
fn difference(a: i64, b: i64) -> Result<i64, ClockError> {
    a.checked_sub(b).ok_or(ClockError::Overflow)
}

/// One pause in replay ticks, with an exclusive end or an open-ended freeze.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GamePause {
    pub start_tick: i64,
    pub end_tick: Option<i64>,
}

/// Converts between replay ticks and the in-game clock once the horn is observed.
#[derive(Debug, Default)]
pub struct GameClock {
    pub game_start_tick: Option<u32>,
    pub pauses: Vec<GamePause>,
    pub game_start_time_s: Option<f64>,
    pub net_tick_offset: i64,
}

impl GameClock {
    /// Returns the number of paused ticks in the half-open interval ending at tick.
    pub fn paused_ticks_before(&self, tick: i64) -> i128 {
        self.pauses
            .iter()
            .take_while(|p| p.start_tick < tick)
            .map(|p| i128::from(p.end_tick.unwrap_or(tick).min(tick)) - i128::from(p.start_tick))
            .sum()
    }

    fn unpaused_tick(&self, tick: i64) -> i128 {
        i128::from(tick) - self.paused_ticks_before(tick)
    }

    fn engine_base(&self) -> Option<f64> {
        self.game_start_time_s
            .map(|s| s * TICKS_PER_SECOND - self.net_tick_offset as f64)
    }

    fn start_tick_base(&self) -> Option<i128> {
        self.game_start_tick
            .map(|tick| self.unpaused_tick(i64::from(tick)))
    }

    /// Returns exact seconds relative to the horn, frozen during pauses.
    pub fn game_time_at(&self, tick: i64) -> Option<f64> {
        if let Some(base) = self.engine_base() {
            return Some((self.unpaused_tick(tick) as f64 - base) / TICKS_PER_SECOND);
        }
        self.start_tick_base()
            .map(|base| seconds_from_ticks(self.unpaused_tick(tick) - base))
    }

    /// Returns OpenDota's whole seconds, or floored seconds with a tick-only anchor.
    ///
    /// # Errors
    /// Invalid or unrepresentable engine timestamps cannot be rounded to integers.
    pub fn game_seconds_at(&self, tick: i64) -> Result<Option<i64>, ClockError> {
        if let Some(start) = self.game_start_time_s {
            let raw =
                seconds_from_ticks(self.unpaused_tick(tick) + i128::from(self.net_tick_offset));
            return difference(
                integer((raw + 0.5).floor())?,
                integer((start + 0.5).floor())?,
            )
            .map(Some);
        }
        self.game_time_at(tick)
            .map(|s| integer(s.floor()))
            .transpose()
    }

    /// Returns the earliest replay tick at or after the requested game time.
    ///
    /// # Errors
    /// Invalid or unrepresentable times cannot be converted to an integer tick.
    pub fn tick_at(&self, seconds: f64) -> Result<Option<i64>, ClockError> {
        let Some(base) = self
            .engine_base()
            .or_else(|| self.start_tick_base().map(|t| t as f64))
        else {
            return Ok(None);
        };
        let mut tick = integer((base + seconds * TICKS_PER_SECOND).ceil())?;
        for pause in &self.pauses {
            if pause.start_tick >= tick {
                break;
            }
            let Some(end) = pause.end_tick else {
                return Ok(None);
            };
            tick = i64::try_from(i128::from(tick) + i128::from(end) - i128::from(pause.start_tick))
                .map_err(|_| ClockError::Overflow)?;
        }
        Ok(Some(tick))
    }

    /// Formats a tick in signed MM:SS, or "--:--" before the horn is known.
    ///
    /// # Errors
    /// Propagates errors rounding the game clock.
    pub fn format_tick(&self, tick: i64) -> Result<String, ClockError> {
        let Some(value) = self.game_seconds_at(tick)? else {
            return Ok("--:--".to_owned());
        };
        let sign = if value < 0 { "-" } else { "" };
        let s = value.unsigned_abs();
        Ok(format!("{sign}{:02}:{:02}", s / 60, s % 60))
    }
}

/// Values read from the CDOTAGamerulesProxy at a particular point in packet processing.
#[derive(Default, Debug, Clone, Copy)]
pub struct GameRules {
    pub game_start_time: Option<f64>,
    pub game_time: Option<f64>,
    pub paused: Option<bool>,
    pub pause_start_tick: Option<i32>,
    pub total_paused_ticks: Option<i32>,
}

impl GameRules {
    fn start(&self) -> Option<f64> {
        self.game_start_time.filter(|&s| s != 0.0)
    }

    fn raw_time(&self, net_tick: u32) -> Result<i64, ClockError> {
        if let Some(time) = self.game_time {
            return live_seconds(time);
        }
        let time_tick = self
            .pause_start_tick
            .filter(|_| self.paused == Some(true))
            .map(i64::from)
            .unwrap_or(i64::from(net_tick));
        live_seconds(
            (time_tick - i64::from(self.total_paused_ticks.unwrap_or(0))) as f64 / TICKS_PER_SECOND,
        )
    }
}

/// Live clocks observed during a parse. The packet loop controls snapshot timing.
#[derive(Default, Debug)]
pub struct GameClockTracker {
    pub clock: GameClock,
    pub net_tick: Option<u32>,
    pub raw_time_s: Option<i64>,
    pub game_time_s: Option<i64>,
    pub tick_start_raw_s: Option<i64>,
    pub opendota_start_s: Option<i64>,
    pub combat_log_start_s: Option<i64>,
    pub combat_log_time_s: Option<i64>,
    pub duration_s: Option<i64>,
    rounded_start_s: Option<i64>,
    open_pause: Option<(i64, i64)>,
    unpaused_state: Option<(i64, i64)>,
}

impl GameClockTracker {
    /// Records a network tick for subsequent clock samples.
    pub fn on_net_tick(&mut self, net_tick: u32) {
        self.net_tick = Some(net_tick);
    }

    /// Returns the network tick's offset from the replay tick.
    pub fn net_tick_offset(&self, tick: u32) -> i64 {
        self.net_tick
            .map_or(0, |net| i64::from(net) - i64::from(tick))
    }

    /// Refreshes live time and pause transitions from a game-rules update.
    ///
    /// # Errors
    /// Invalid timestamps cannot be rounded to integer seconds.
    pub fn update(&mut self, rules: GameRules, tick: u32) -> Result<(), ClockError> {
        if let Some(paused) = rules.paused {
            self.track_pause(
                paused,
                rules.pause_start_tick,
                rules.total_paused_ticks,
                tick,
            );
        }
        if let Some(start) = rules.start() {
            self.rounded_start_s = Some(live_seconds(start)?);
            self.clock.game_start_time_s = Some(start);
        }
        let raw = rules.raw_time(self.net_tick.unwrap_or(tick))?;
        self.raw_time_s = Some(raw);
        if let Some(start) = self.rounded_start_s {
            self.game_time_s = Some(difference(raw, start)?);
        }
        Ok(())
    }

    /// Refreshes the clock and reports the first observed nonzero game start.
    ///
    /// # Errors
    /// Propagates errors from updating the clock.
    pub fn observe_game_start(&mut self, rules: GameRules, tick: u32) -> Result<bool, ClockError> {
        self.update(rules, tick)?;
        if self.clock.game_start_tick.is_some() || rules.start().is_none() {
            return Ok(false);
        }
        self.clock.game_start_tick = Some(tick);
        self.clock.net_tick_offset = self.net_tick_offset(tick);
        Ok(true)
    }

    /// Samples OpenDota's raw chat clock using the previous outer tick's state.
    ///
    /// # Errors
    /// Invalid engine timestamps cannot be rounded to integer seconds.
    pub fn snapshot_tick_start(&mut self, rules: Option<GameRules>) -> Result<(), ClockError> {
        let (Some(rules), Some(tick)) = (rules, self.net_tick) else {
            self.tick_start_raw_s = None;
            return Ok(());
        };
        if self.opendota_start_s.is_none() {
            self.opendota_start_s = rules.start().map(live_seconds).transpose()?;
        }
        self.tick_start_raw_s = Some(rules.raw_time(tick)?);
        Ok(())
    }

    /// Records a pause transition. A nearby unpaused sample anchors the odd-tick case.
    pub fn track_pause(
        &mut self,
        paused: bool,
        pause_start: Option<i32>,
        total: Option<i32>,
        tick: u32,
    ) {
        let offset = self.net_tick_offset(tick);
        let tick = i64::from(tick);
        let total = total.map(i64::from);
        if !paused {
            self.unpaused_state = total.map(|t| (tick, t));
            if let Some((start, before)) = self.open_pause.take() {
                let duration = total.unwrap_or(0) - before;
                let end = if duration > 0 { start + duration } else { tick };
                if end > start {
                    self.clock.pauses.push(GamePause {
                        start_tick: start,
                        end_tick: Some(end),
                    });
                }
            }
        } else if self.open_pause.is_none() {
            let reported = pause_start
                .filter(|&t| t != 0)
                .map(|t| i64::from(t) - offset);
            let start = reported.unwrap_or(tick);
            let baseline = self
                .unpaused_state
                .filter(|&(previous, old)| {
                    reported.is_some()
                        && (-2..=2).contains(&(start - previous))
                        && previous <= tick
                        && total.is_some_and(|t| (0..=tick - start + 1).contains(&(t - old)))
                })
                .map(|(_, old)| old)
                .or(total)
                .unwrap_or(0);
            self.open_pause = Some((start, baseline));
        }
    }

    /// Updates the combat-log clock and latches game start and duration markers.
    ///
    /// # Errors
    /// Invalid combat-log timestamps cannot be rounded to integer seconds.
    pub fn combat_log_time(
        &mut self,
        timestamp: Option<f64>,
        state: Option<i32>,
    ) -> Result<Option<i64>, ClockError> {
        let Some(time) = timestamp else {
            return Ok(None);
        };
        let raw = live_seconds(time)?;
        if self.combat_log_start_s.is_none()
            && state == Some(DotaGameState::DotaGamerulesStateGameInProgress as i32)
        {
            self.combat_log_start_s = Some(raw);
            self.opendota_start_s.get_or_insert(raw);
        }
        let Some(start) = self.combat_log_start_s else {
            return Ok(None);
        };
        let elapsed = difference(raw, start)?;
        self.combat_log_time_s = Some(elapsed);
        if state == Some(DotaGameState::DotaGamerulesStatePostGame as i32) {
            self.duration_s.get_or_insert(elapsed);
        }
        Ok(Some(elapsed))
    }

    /// Keeps a pause that was still open at the end of the replay.
    pub fn finish(&mut self) {
        if let Some((start_tick, _)) = self.open_pause.take() {
            self.clock.pauses.push(GamePause {
                start_tick,
                end_tick: None,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tick_only_clock_inverts_pauses() {
        let clock = GameClock {
            game_start_tick: Some(1000),
            pauses: vec![
                GamePause {
                    start_tick: 100,
                    end_tick: Some(400),
                },
                GamePause {
                    start_tick: 1300,
                    end_tick: Some(1600),
                },
                GamePause {
                    start_tick: 1900,
                    end_tick: None,
                },
            ],
            ..Default::default()
        };
        assert_eq!(clock.game_time_at(1000), Some(0.0));
        assert_eq!(clock.game_seconds_at(999), Ok(Some(-1)));
        assert_eq!(clock.format_tick(999).unwrap(), "-00:01");
        assert_eq!(clock.tick_at(10.0), Ok(Some(1300)));
        assert_eq!(clock.tick_at(11.0), Ok(Some(1630)));
        assert_eq!(clock.game_time_at(2000), Some(20.0));
        assert_eq!(clock.tick_at(21.0), Ok(None));
    }

    #[test]
    fn preserves_large_tick_differences() {
        let clock = GameClock {
            game_start_tick: Some(1),
            ..Default::default()
        };
        for (tick, seconds) in [
            (9_007_199_254_741_019, 300_239_975_158_033.94_f64),
            (9_007_199_254_740_994, 300_239_975_158_033.1_f64),
            (270_215_977_642_229_792, 9_007_199_254_740_994.0_f64),
            (-270_215_977_642_229_790, -9_007_199_254_740_994.0_f64),
            (i64::MAX, 307_445_734_561_825_856.0_f64),
        ] {
            assert_eq!(clock.game_time_at(tick), Some(seconds));
            assert_eq!(
                clock.game_seconds_at(tick),
                Ok(Some(seconds.floor() as i64))
            );
        }
    }

    #[test]
    fn negative_pause_start_never_overflows() {
        let clock = GameClock {
            game_start_tick: Some(0),
            pauses: vec![GamePause {
                start_tick: -1,
                end_tick: None,
            }],
            ..Default::default()
        };
        assert_eq!(clock.game_time_at(i64::MAX), Some(0.0));
    }

    #[test]
    fn rejects_stale_pause_baselines() {
        for (unpaused_tick, unpaused_total, pause_start, first_total, expected_end) in [
            (200, Some(10), Some(201), 11, 251), // adjacent sample includes the odd tick
            (100, Some(0), Some(201), 11, 250),  // gap makes previous sample stale
            (200, None, Some(201), 11, 250),     // missing total clears the sample
            (200, Some(10), None, 11, 251),      // missing start uses observation tick
            (200, Some(1), Some(201), 11, 250),  // implausible growth
        ] {
            let mut tracker = GameClockTracker::default();
            tracker.track_pause(false, None, Some(10), 199);
            tracker.track_pause(false, None, unpaused_total, unpaused_tick);
            tracker.track_pause(true, pause_start, Some(first_total), 202);
            tracker.track_pause(false, None, Some(60), 252);
            assert_eq!(
                tracker.clock.pauses,
                vec![GamePause {
                    start_tick: i64::from(pause_start.unwrap_or(202)),
                    end_tick: Some(expected_end)
                }]
            );
        }
    }
}
