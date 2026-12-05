//! Private replay inspection and timing adapter for the native core.

use std::path::PathBuf;

use gem_core::binary::{BinaryError, InnerMessage, read_replay_file};
use gem_core::proto::NetMessages;
use gem_core::replay::{Replay, ReplayObserver, parse_replay as core_parse_replay};
use gem_core::schema::SendTableSchema;
use gem_core::state::{
    combat_log::CombatLogEntry,
    entities::{Entity, EntityOp},
};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict};

use crate::binary_err_to_py;
use crate::schema::snapshot;

struct ReplayTrace {
    outer_count: u64,
    entity_count: u64,
    net_count: u64,
    packet_count: u64,
    digest: u64,
}

impl Default for ReplayTrace {
    fn default() -> Self {
        Self {
            outer_count: 0,
            entity_count: 0,
            net_count: 0,
            packet_count: 0,
            digest: 0xcbf2_9ce4_8422_2325,
        }
    }
}

impl ReplayTrace {
    fn add(&mut self, words: &[u64]) {
        for word in words {
            self.digest = (self.digest ^ word).wrapping_mul(0x100_0000_01b3);
        }
    }
}

const NET_TICK: u32 = NetMessages::NetTick as u32;

impl ReplayObserver for ReplayTrace {
    fn on_outer_message(&mut self, tick: u32, type_id: u32) {
        self.outer_count += 1;
        self.add(&[1, u64::from(tick), u64::from(type_id)]);
    }

    fn on_entity(&mut self, tick: u32, _schema: &SendTableSchema, entity: &Entity, op: EntityOp) {
        self.entity_count += 1;
        self.add(&[
            2,
            u64::from(tick),
            u64::from(entity.index),
            u64::from(entity.serial),
            entity.class_id as u64,
            u64::from(entity.active),
            u64::from(op.bits()),
        ]);
    }

    fn wants_inner_message(&self, type_id: u32) -> bool {
        type_id == NET_TICK
    }

    fn on_inner_message(&mut self, replay: &Replay, _message: &InnerMessage) {
        self.net_count += 1;
        self.add(&[
            3,
            u64::from(replay.tick),
            u64::from(replay.clock.net_tick.unwrap_or_default()),
        ]);
    }

    fn on_packet_end(&mut self, replay: &Replay) {
        self.packet_count += 1;
        self.add(&[4, u64::from(replay.tick)]);
    }
}

#[pyclass]
struct NativeReplay {
    replay: Replay,
    trace: Option<ReplayTrace>,
}

type EntityRow<'a, 'py> = (u32, u32, i32, &'a str, bool, Bound<'py, PyAny>);
type Progress = (u32, Option<u32>, Option<String>, Option<u32>);
type Trace = (u64, u64, u64, u64, u64);
type Terminal = (
    u64,
    i32,
    u32,
    Option<bool>,
    Option<u32>,
    Option<i64>,
    Option<i64>,
);
type WireEvent<'py> = (u32, Bound<'py, PyBytes>);
type TimedWireEvent<'py> = (u32, Option<i64>, Bound<'py, PyBytes>);
type ClockState = (
    Option<u32>,
    Option<f64>,
    i64,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Vec<(i64, Option<i64>)>,
);

#[pymethods]
impl NativeReplay {
    fn progress(&self) -> Progress {
        (
            self.replay.tick,
            self.replay.clock.net_tick,
            self.replay.parse_error.as_ref().map(ToString::to_string),
            self.replay.truncated_at_tick,
        )
    }

    fn trace(&self) -> Option<Trace> {
        self.trace.as_ref().map(|trace| {
            (
                trace.outer_count,
                trace.entity_count,
                trace.net_count,
                trace.packet_count,
                trace.digest,
            )
        })
    }

    fn entities<'a, 'py>(&'a self, py: Python<'py>) -> PyResult<Vec<EntityRow<'a, 'py>>> {
        let Some(manager) = &self.replay.entity_manager else {
            return Ok(Vec::new());
        };
        manager
            .entities()
            .map(|entity| {
                Ok((
                    entity.index,
                    entity.serial,
                    entity.class_id,
                    entity.class_name.as_ref(),
                    entity.active,
                    snapshot(py, &entity.state)?,
                ))
            })
            .collect()
    }

    fn clock(&self) -> ClockState {
        let tracker = &self.replay.clock;
        let clock = &tracker.clock;
        (
            clock.game_start_tick,
            clock.game_start_time_s,
            clock.net_tick_offset,
            tracker.raw_time_s,
            tracker.game_time_s,
            tracker.tick_start_raw_s,
            clock
                .pauses
                .iter()
                .map(|pause| (pause.start_tick, pause.end_tick))
                .collect(),
        )
    }

    fn game_build(&self) -> i32 {
        self.replay.game_build
    }

    fn terminal_metadata(&self) -> Terminal {
        let identity = &self.replay.match_identity;
        (
            identity.match_id,
            identity.game_mode,
            identity.league_id,
            identity.radiant_win,
            self.replay.messages.post_game_tick,
            self.replay.clock.opendota_start_s,
            self.replay.clock.duration_s,
        )
    }

    fn combat_log_len(&self) -> usize {
        self.replay.messages.combat_log.len()
    }

    fn combat_log<'py>(
        &self,
        py: Python<'py>,
        start: usize,
        count: usize,
    ) -> PyResult<Vec<Bound<'py, PyDict>>> {
        self.replay
            .messages
            .combat_log
            .iter()
            .skip(start)
            .take(count)
            .map(|entry| combat_dict(py, entry))
            .collect()
    }

    fn chat(&self) -> Vec<(u32, i32, &str, &str)> {
        self.replay
            .messages
            .chat
            .iter()
            .map(|msg| {
                (
                    msg.tick,
                    msg.player_slot,
                    msg.channel.as_str(),
                    msg.text.as_str(),
                )
            })
            .collect()
    }

    fn chat_events<'py>(&self, py: Python<'py>) -> Vec<TimedWireEvent<'py>> {
        self.replay
            .messages
            .chat_events
            .iter()
            .map(|event| {
                (
                    event.tick,
                    event.tick_start_raw_s,
                    PyBytes::new(py, &event.message.payload),
                )
            })
            .collect()
    }

    fn neutral_items<'py>(&self, py: Python<'py>) -> Vec<WireEvent<'py>> {
        self.replay
            .messages
            .neutral_items
            .iter()
            .map(|event| (event.tick, PyBytes::new(py, &event.message.payload)))
            .collect()
    }

    fn embedded_summaries<'py>(
        &self,
        py: Python<'py>,
    ) -> (Option<Bound<'py, PyBytes>>, Option<Bound<'py, PyBytes>>) {
        let messages = &self.replay.messages;
        (
            messages
                .match_details
                .as_ref()
                .map(|msg| PyBytes::new(py, &msg.payload)),
            messages
                .match_metadata
                .as_ref()
                .map(|msg| PyBytes::new(py, &msg.payload)),
        )
    }
}

fn combat_dict<'py>(py: Python<'py>, entry: &CombatLogEntry) -> PyResult<Bound<'py, PyDict>> {
    let dict = PyDict::new(py);
    macro_rules! fields {
        ($($field:ident),+ $(,)?) => {
            $(dict.set_item(stringify!($field), &entry.$field)?;)+
        };
    }
    dict.set_item("log_type", entry.log_type.as_str())?;
    dict.set_item("source", entry.source.as_str())?;
    fields!(
        tick,
        attacker_name,
        damage_source_name,
        target_name,
        inflictor_name,
        value,
        attacker_is_hero,
        target_is_hero,
        attacker_is_illusion,
        target_is_illusion,
        ability_level,
        gold_reason,
        xp_reason,
        value_name,
        damage_type,
        stun_duration,
        neutral_camp_type,
        neutral_camp_team,
        location_x,
        location_y,
        timestamp_s,
        game_time_s,
        will_reincarnate,
        visible_radiant,
        visible_dire,
        modifier_duration_s,
        modifier_elapsed_duration_s,
        attacker_team,
        target_team,
        aura_modifier,
        modifier_purged,
        modifier_purged_duration_s,
        rune_type,
        attacker_is_hero_present,
        target_is_hero_present,
        attacker_is_illusion_present,
        target_is_illusion_present,
    );
    Ok(dict)
}

pub(crate) fn read_demo(path: PathBuf) -> PyResult<Vec<u8>> {
    match read_replay_file(path) {
        Ok(data) => Ok(data),
        Err(BinaryError::EmptyReplay) => Ok(Vec::new()),
        Err(error) => Err(binary_err_to_py(error)),
    }
}

#[pyfunction]
fn parse_replay(py: Python<'_>, path: PathBuf) -> PyResult<NativeReplay> {
    py.detach(|| {
        let data = read_demo(path)?;
        let mut trace = ReplayTrace::default();
        let replay = core_parse_replay(&data, &mut trace);
        Ok(NativeReplay {
            replay,
            trace: Some(trace),
        })
    })
}

#[pyfunction]
fn parse_core(py: Python<'_>, path: PathBuf) -> PyResult<NativeReplay> {
    py.detach(|| {
        let data = read_demo(path)?;
        let replay = core_parse_replay(&data, &mut ());
        Ok(NativeReplay {
            replay,
            trace: None,
        })
    })
}

pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<NativeReplay>()?;
    module.add_function(wrap_pyfunction!(parse_replay, module)?)?;
    module.add_function(wrap_pyfunction!(parse_core, module)?)?;
    Ok(())
}
