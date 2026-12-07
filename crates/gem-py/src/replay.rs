//! Private replay inspection and timing adapter for the native core.

use std::path::PathBuf;

use gem_core::binary::{BinaryError, InnerMessage};
use gem_core::proto::{EDemoCommands, NetMessages};
use gem_core::replay::{
    Replay, ReplayError, ReplayObserver, parse_replay_file as core_parse_replay_file,
};
use gem_core::schema::{FieldValue, SendTableSchema};
use gem_core::state::{
    combat_log::CombatLogEntry,
    entities::{Entity, EntityOp},
};
use pyo3::exceptions::PyOSError;
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyTuple};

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
pub(crate) struct NativeReplay {
    replay: Replay,
    trace: Option<ReplayTrace>,
}

impl NativeReplay {
    pub(crate) fn without_trace(replay: Replay) -> Self {
        Self {
            replay,
            trace: None,
        }
    }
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
type PlayerNames<'a> = Vec<(usize, Option<&'a str>, Option<u64>)>;
type TeamNames<'a> = Vec<(i64, u32, &'a str, &'a str)>;
pub(crate) type OwnedRoster = (
    Vec<(usize, Option<String>, Option<u64>)>,
    Vec<(i64, u32, String, String)>,
);

fn field_string(value: &FieldValue) -> Option<&str> {
    match value {
        FieldValue::String(value) if !value.is_empty() => Some(value),
        _ => None,
    }
}

fn field_unsigned(value: &FieldValue) -> Option<u64> {
    match value {
        FieldValue::Unsigned(value) => Some(*value),
        FieldValue::Signed(value) => u64::try_from(*value).ok(),
        FieldValue::Bool(value) => Some(u64::from(*value)),
        _ => None,
    }
}

pub(crate) fn collect_roster_borrowed(replay: &Replay) -> (PlayerNames<'_>, TeamNames<'_>) {
    let Some(manager) = &replay.entity_manager else {
        return (Vec::new(), Vec::new());
    };
    let schema = manager.schema();
    let players = manager
        .find_by_class_name("CDOTA_PlayerResource")
        .into_iter()
        .flat_map(|resource| {
            (0..10).map(move |player_id| {
                let name = resource
                    .get(
                        schema,
                        &format!("m_vecPlayerData.{player_id:04}.m_iszPlayerName"),
                    )
                    .and_then(field_string)
                    .or_else(|| {
                        resource
                            .get(schema, &format!("m_iszPlayerNames.{player_id:04}"))
                            .and_then(field_string)
                    });
                let steam_id = resource
                    .get(
                        schema,
                        &format!("m_vecPlayerData.{player_id:04}.m_iPlayerSteamID"),
                    )
                    .and_then(field_unsigned)
                    .filter(|id| *id > 0)
                    .or_else(|| {
                        resource
                            .get(schema, &format!("m_iPlayerSteamIDs.{player_id:04}"))
                            .and_then(field_unsigned)
                    });
                (player_id, name, steam_id)
            })
        })
        .collect();
    let teams = manager
        .entities()
        .filter(|entity| entity.active && entity.class_name.as_ref() == "CDOTATeam")
        .filter_map(|entity| {
            let number = |name| entity.get(schema, name).and_then(field_unsigned);
            let string = |name| {
                entity
                    .get(schema, name)
                    .and_then(field_string)
                    .unwrap_or_default()
            };
            let team = number("m_iTeamNum")?;
            matches!(team, 2 | 3).then(|| {
                (
                    team as i64,
                    number("m_unTournamentTeamID").unwrap_or_default() as u32,
                    string("m_szTeamname"),
                    string("m_szTag"),
                )
            })
        })
        .collect();
    (players, teams)
}

pub(crate) fn collect_roster_owned(replay: &Replay) -> OwnedRoster {
    let (players, teams) = collect_roster_borrowed(replay);
    (
        players
            .into_iter()
            .map(|(id, name, steam_id)| (id, name.map(str::to_owned), steam_id))
            .collect(),
        teams
            .into_iter()
            .map(|(team, tournament_id, name, tag)| {
                (team, tournament_id, name.to_owned(), tag.to_owned())
            })
            .collect(),
    )
}

pub(crate) fn invalid_magic_bytes(error: Option<&ReplayError>) -> Option<&[u8]> {
    match error? {
        ReplayError::Binary(BinaryError::InvalidMagic { actual, .. }) => Some(actual),
        _ => None,
    }
}

pub(crate) fn error_kind_str(error: Option<&ReplayError>) -> Option<&'static str> {
    error.map(|error| match error {
        ReplayError::Binary(BinaryError::TruncatedReplay(_)) => "truncated",
        ReplayError::Binary(BinaryError::EmptyReplay) => "empty",
        _ => "data",
    })
}

pub(crate) fn stream_error_str(error: Option<&ReplayError>) -> Option<&'static str> {
    match error? {
        ReplayError::Binary(BinaryError::CorruptSnappy(_)) => {
            Some("corrupt Snappy-compressed frame")
        }
        ReplayError::Protobuf {
            layer: "outer",
            type_id,
            ..
        } => match EDemoCommands::try_from(*type_id as i32).ok()? {
            EDemoCommands::DemPacket | EDemoCommands::DemSignonPacket => {
                Some("invalid CDemoPacket payload")
            }
            EDemoCommands::DemFullPacket => Some("invalid CDemoFullPacket payload"),
            EDemoCommands::DemClassInfo => Some("invalid CDemoClassInfo payload"),
            EDemoCommands::DemFileInfo => Some("invalid CDemoFileInfo payload"),
            _ => None,
        },
        _ => None,
    }
}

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

    fn combat_log_clock(&self) -> (Option<i64>, Option<i64>) {
        let clock = &self.replay.clock;
        (clock.combat_log_start_s, clock.combat_log_time_s)
    }

    fn smoke_game_times(&self) -> &[(usize, i64)] {
        &self.replay.messages.smoke_game_times
    }

    fn invalid_magic<'py>(&self, py: Python<'py>) -> Option<Bound<'py, PyBytes>> {
        invalid_magic_bytes(self.replay.parse_error.as_ref()).map(|bytes| PyBytes::new(py, bytes))
    }

    fn error_kind(&self) -> Option<&'static str> {
        error_kind_str(self.replay.parse_error.as_ref())
    }

    fn stream_error(&self) -> Option<&'static str> {
        stream_error_str(self.replay.parse_error.as_ref())
    }

    fn roster(&self) -> (PlayerNames<'_>, TeamNames<'_>) {
        collect_roster_borrowed(&self.replay)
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
    macro_rules! str_fields {
        ($($field:ident),+ $(,)?) => {
            $(dict.set_item(stringify!($field), entry.$field.as_ref())?;)+
        };
    }
    dict.set_item("log_type", entry.log_type.as_str())?;
    dict.set_item("source", entry.source.as_str())?;
    str_fields!(
        attacker_name,
        damage_source_name,
        target_name,
        inflictor_name,
        value_name,
    );
    fields!(
        tick,
        value,
        attacker_is_hero,
        target_is_hero,
        attacker_is_illusion,
        target_is_illusion,
        ability_level,
        gold_reason,
        xp_reason,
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
    dict.set_item("assist_players", PyTuple::new(py, &entry.assist_players)?)?;
    Ok(dict)
}

pub(crate) fn io_err_to_py(error: std::io::Error, path: PathBuf) -> PyErr {
    let code = error.raw_os_error();
    let message = error.to_string();
    if cfg!(windows) {
        // CPython translates Win32 codes supplied as winerror into errno.
        PyOSError::new_err((None::<i32>, message, path, code))
    } else {
        PyOSError::new_err((code, message, path))
    }
}

#[pyfunction]
fn parse_replay(py: Python<'_>, path: PathBuf) -> PyResult<NativeReplay> {
    py.detach(|| {
        let mut trace = ReplayTrace::default();
        let replay =
            core_parse_replay_file(&path, &mut trace).map_err(|e| io_err_to_py(e, path))?;
        Ok(NativeReplay {
            replay,
            trace: Some(trace),
        })
    })
}

#[pyfunction]
fn parse_core(py: Python<'_>, path: PathBuf) -> PyResult<NativeReplay> {
    py.detach(|| {
        let replay = core_parse_replay_file(&path, &mut ()).map_err(|e| io_err_to_py(e, path))?;
        Ok(NativeReplay::without_trace(replay))
    })
}

pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<NativeReplay>()?;
    module.add_function(wrap_pyfunction!(parse_replay, module)?)?;
    module.add_function(wrap_pyfunction!(parse_core, module)?)?;
    Ok(())
}
