//! Private replay inspection adapter for native/Python parity tests.

use std::path::PathBuf;

use gem_core::binary::{BinaryError, InnerMessage, read_replay_file};
use gem_core::proto::NetMessages;
use gem_core::replay::{Replay, ReplayObserver, parse_replay as core_parse_replay};
use gem_core::schema::SendTableSchema;
use gem_core::state::entities::{Entity, EntityOp};
use pyo3::prelude::*;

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
    trace: ReplayTrace,
}

type EntityRow<'a, 'py> = (u32, u32, i32, &'a str, bool, Bound<'py, PyAny>);
type Progress = (u32, Option<u32>, Option<String>, Option<u32>);
type Trace = (u64, u64, u64, u64, u64);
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

    fn trace(&self) -> Trace {
        (
            self.trace.outer_count,
            self.trace.entity_count,
            self.trace.net_count,
            self.trace.packet_count,
            self.trace.digest,
        )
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
}

#[pyfunction]
fn parse_replay(py: Python<'_>, path: PathBuf) -> PyResult<NativeReplay> {
    py.detach(|| {
        let data = match read_replay_file(path) {
            Ok(data) => data,
            Err(BinaryError::EmptyReplay) => Vec::new(),
            Err(error) => return Err(binary_err_to_py(error)),
        };
        let mut trace = ReplayTrace::default();
        let replay = core_parse_replay(&data, &mut trace);
        Ok(NativeReplay { replay, trace })
    })
}

pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<NativeReplay>()?;
    module.add_function(wrap_pyfunction!(parse_replay, module)?)?;
    Ok(())
}
