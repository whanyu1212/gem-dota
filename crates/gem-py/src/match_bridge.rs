//! Streaming, draining PyO3 bridge for `gem.parse()`.
//!
//! Releases the full entity world and string tables immediately after parsing,
//! interns repeated string values into cached Python strings, and drains large
//! collections in chunked positional tuples to keep peak RSS low.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

use gem_core::collectors::{
    BuybackSpend, CampStack, CombatNameUpdate, CounterRise, CourierSnapshot, DraftEvent,
    EntityCollectors, EntityVisibilityEvent, GoldLedger, HeroVisibilityEvent, IntervalPlayerStats,
    IntervalSample, IntervalSnapshot, LaneSample, LedgerSample, MatchCollectorRecords,
    NeutralCreep, ObjectiveRecords, PlayerSnapshot, Rune, ScoreboardRow, StackCredit, StartingItem,
    WardEvent,
};
use gem_core::replay::{
    ChatEvent, ChatMessage, NeutralItemFound, Replay, ReplayError, parse_replay_file,
};
use gem_core::state::combat_log::CombatLogEntry;
use pyo3::IntoPyObjectExt;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyString, PyTuple};

use crate::replay::{
    OwnedRoster, collect_roster_owned, error_kind_str, invalid_magic_bytes, io_err_to_py,
    stream_error_str,
};
use crate::state::clock_error;

type Progress = (u32, Option<u32>, Option<String>, Option<u32>);
type Terminal = (
    u64,
    i32,
    u32,
    Option<bool>,
    Option<u32>,
    Option<i64>,
    Option<i64>,
);
type ClockState = (Option<u32>, Option<f64>, i64, Vec<(i64, Option<i64>)>);
type ErrorDiag<'py> = (
    Option<&'static str>,
    Option<Bound<'py, PyBytes>>,
    Option<&'static str>,
);
type Summaries<'py> = (Option<Bound<'py, PyBytes>>, Option<Bound<'py, PyBytes>>);
pub(crate) type Header<'py> = (
    Progress,
    Terminal,
    ClockState,
    (Option<i64>, Option<i64>),
    ErrorDiag<'py>,
    Summaries<'py>,
    OwnedRoster,
);

type LedgerValues = (Vec<i64>, Vec<Option<i64>>);
type IntervalMetrics = (
    i64,
    i64,
    i64,
    i64,
    i64,
    Option<i64>,
    Option<i64>,
    Option<i64>,
);
type IntervalRow = (
    u32,
    i64,
    usize,
    usize,
    u8,
    usize,
    String,
    IntervalMetrics,
    Option<LedgerValues>,
);
type LedgerRow = (u32, i64, usize, u8, usize, Option<LedgerValues>);
type IntervalPlayerRow = (i64, i64, i64, i64, i64, i64, f64, i64);
type IntervalsPayload = (
    Vec<IntervalRow>,
    Vec<LedgerRow>,
    Vec<IntervalPlayerRow>,
    Vec<(u8, usize, usize)>,
);

type TowerKillRow = (u32, u32, String, String, String, Option<u32>);
type BarracksKillRow = (u32, u32, String, String, String, Option<u32>);
type RoshanKillRow = (u32, String, usize, Vec<&'static str>, String, Option<u32>);
type TormentorKillRow = (u32, String, i32, usize, Option<u32>, Vec<&'static str>);
type AegisEventRow = (u32, i32, &'static str);
type ShrineKillRow = (u32, u32);
type BannerPlantRow = (u32, i64, i64, Option<f64>, Option<f64>);
type CourierDeathRow = (u32, String, String);
type ObjectivesPayload = (
    Vec<TowerKillRow>,
    Vec<BarracksKillRow>,
    Vec<RoshanKillRow>,
    Vec<TormentorKillRow>,
    Vec<AegisEventRow>,
    Vec<ShrineKillRow>,
    Vec<BannerPlantRow>,
    Vec<CourierDeathRow>,
);

type PlayerRecordsPayload<'py> = (
    Bound<'py, PyDict>,
    Vec<(u32, usize, i64)>,
    Vec<(u32, usize, i64)>,
    Vec<(u32, usize, i64)>,
    Option<[usize; 10]>,
    Vec<(usize, i64, f64, f64)>,
    Vec<(
        u32,
        i64,
        usize,
        Option<f64>,
        Option<f64>,
        Option<i64>,
        Option<i64>,
    )>,
    Vec<(u32, Option<i64>, String, String)>,
    Vec<(usize, String, usize)>,
    Vec<(usize, Option<usize>)>,
);

type CourierRow = (u32, i64, i64, bool, Option<f64>, Option<f64>);
type DraftRow = (u32, usize, i64, String, bool, i64);
type CreepRow = (Option<i64>, u32, Option<u32>);
type StackRow = (u32, Option<i64>, Option<&'static str>, usize, usize);
type StackCreditRow = (u32, u8, usize, i128);
type RuneRow = (
    u32,
    i64,
    Option<f64>,
    Option<f64>,
    Option<u32>,
    &'static str,
    Option<i32>,
    Option<u32>,
);
type BuybackRow = (u32, u8, usize, i128, Option<i128>, Option<i128>);
type WardEventRow = (
    u32,
    i64,
    String,
    &'static str,
    i64,
    Option<f64>,
    Option<f64>,
    Option<u32>,
    Option<u32>,
    String,
    Option<String>,
    Option<i64>,
);
type ChatRow = (u32, i32, String, String);
type NeutralItemRow<'py> = (u32, Bound<'py, PyBytes>);
type ChatEventRow<'py> = (u32, Option<i64>, Bound<'py, PyBytes>);
type MiscPayload<'py> = (
    Vec<CourierRow>,
    Vec<DraftRow>,
    Vec<CreepRow>,
    Vec<StackRow>,
    Vec<StackCreditRow>,
    Vec<RuneRow>,
    Vec<BuybackRow>,
    Vec<WardEventRow>,
    Vec<ChatRow>,
    Vec<NeutralItemRow<'py>>,
    Vec<ChatEventRow<'py>>,
    Vec<(usize, i64)>,
);

#[derive(Default)]
pub(crate) struct StringInterner {
    by_str: HashMap<Arc<str>, Py<PyString>>,
}

impl StringInterner {
    pub(crate) fn intern_arc(&mut self, py: Python<'_>, value: &Arc<str>) -> Py<PyString> {
        if let Some(cached) = self.by_str.get(value.as_ref()) {
            return cached.clone_ref(py);
        }
        let py_str = PyString::new(py, value.as_ref()).unbind();
        self.by_str.insert(Arc::clone(value), py_str.clone_ref(py));
        py_str
    }

    pub(crate) fn intern_str(&mut self, py: Python<'_>, value: &str) -> Py<PyString> {
        if let Some(cached) = self.by_str.get(value) {
            return cached.clone_ref(py);
        }
        let py_str = PyString::new(py, value).unbind();
        self.by_str.insert(Arc::from(value), py_str.clone_ref(py));
        py_str
    }
}

pub(crate) fn validate_enum_tuple(
    tuple: &Bound<'_, PyTuple>,
    expected_len: usize,
    label: &str,
) -> PyResult<()> {
    if tuple.len() != expected_len {
        return Err(PyValueError::new_err(format!(
            "expected {expected_len} {label} enum entries, got {}",
            tuple.len()
        )));
    }
    Ok(())
}

fn ledger_values(ledger: GoldLedger) -> LedgerValues {
    (ledger.required.to_vec(), ledger.optional.to_vec())
}

fn drain_queue<T>(queue: &mut VecDeque<T>, count: usize) -> Vec<T> {
    if queue.is_empty() || count == 0 {
        return Vec::new();
    }
    let n = count.min(queue.len());
    let chunk: Vec<T> = queue.drain(..n).collect();
    if queue.is_empty() {
        *queue = VecDeque::new();
    }
    chunk
}

pub(crate) struct HeaderData {
    progress: Progress,
    terminal: Terminal,
    clock: ClockState,
    combat_log_clock: (Option<i64>, Option<i64>),
    error_kind: Option<&'static str>,
    invalid_magic: Option<Vec<u8>>,
    stream_error: Option<&'static str>,
    match_details: Option<Vec<u8>>,
    match_metadata: Option<Vec<u8>>,
    roster: OwnedRoster,
}

impl HeaderData {
    pub(crate) fn from_replay(replay: &mut Replay, roster: OwnedRoster) -> Self {
        let pauses = replay
            .clock
            .clock
            .pauses
            .iter()
            .map(|p| (p.start_tick, p.end_tick))
            .collect();
        let error_ref = replay.parse_error.as_ref();
        Self {
            progress: (
                replay.tick,
                replay.clock.net_tick,
                error_ref.map(ToString::to_string),
                replay.truncated_at_tick,
            ),
            terminal: (
                replay.match_identity.match_id,
                replay.match_identity.game_mode,
                replay.match_identity.league_id,
                replay.match_identity.radiant_win,
                replay.messages.post_game_tick,
                replay.clock.opendota_start_s,
                replay.clock.duration_s,
            ),
            clock: (
                replay.clock.clock.game_start_tick,
                replay.clock.clock.game_start_time_s,
                replay.clock.clock.net_tick_offset,
                pauses,
            ),
            combat_log_clock: (
                replay.clock.combat_log_start_s,
                replay.clock.combat_log_time_s,
            ),
            error_kind: error_kind_str(error_ref),
            invalid_magic: invalid_magic_bytes(error_ref).map(<[u8]>::to_vec),
            stream_error: stream_error_str(error_ref),
            match_details: replay.messages.match_details.take().map(|m| m.payload),
            match_metadata: replay.messages.match_metadata.take().map(|m| m.payload),
            roster,
        }
    }

    pub(crate) fn into_py<'py>(self, py: Python<'py>) -> Header<'py> {
        (
            self.progress,
            self.terminal,
            self.clock,
            self.combat_log_clock,
            (
                self.error_kind,
                self.invalid_magic.map(|b| PyBytes::new(py, &b)),
                self.stream_error,
            ),
            (
                self.match_details.map(|b| PyBytes::new(py, &b)),
                self.match_metadata.map(|b| PyBytes::new(py, &b)),
            ),
            self.roster,
        )
    }
}

/// Draining replay container for `gem.parse()`.
///
/// Drops `EntityManager`, `StringTables`, `GameEvents`, and raw file info before
/// returning from `parse_match`, and releases each remaining buffer as Python reads it.
#[pyclass]
pub(crate) struct NativeMatch {
    header: Option<HeaderData>,
    intern: StringInterner,
    combat_log: VecDeque<CombatLogEntry>,
    smoke_game_times: Vec<(usize, i64)>,
    chat: Vec<ChatMessage>,
    chat_events: Vec<ChatEvent>,
    neutral_items: Vec<NeutralItemFound>,
    snapshots: VecDeque<PlayerSnapshot>,
    minute_snapshots: VecDeque<PlayerSnapshot>,
    scoreboard: Vec<ScoreboardRow>,
    kill_ticks: Vec<CounterRise>,
    death_ticks: Vec<CounterRise>,
    assist_ticks: Vec<CounterRise>,
    resource_indices: Option<[usize; 10]>,
    starting_items: Vec<StartingItem>,
    lane_samples: Vec<LaneSample>,
    interval_samples: Vec<IntervalSample>,
    combat_name_updates: Vec<CombatNameUpdate>,
    intervals: Vec<IntervalSnapshot>,
    gold_final: Vec<LedgerSample>,
    interval_players: Vec<IntervalPlayerStats>,
    interval_team_slots: Vec<(u8, usize, usize)>,
    objectives: ObjectiveRecords,
    courier: Vec<CourierSnapshot>,
    draft: Vec<DraftEvent>,
    neutral_creeps: Vec<NeutralCreep>,
    camp_stacks: Vec<CampStack>,
    stack_credits: Vec<StackCredit>,
    runes: Vec<Rune>,
    buybacks: Vec<BuybackSpend>,
    ward_events: Vec<WardEvent>,
    hero_visibility: Vec<HeroVisibilityEvent>,
    entity_visibility: VecDeque<EntityVisibilityEvent>,
}

impl NativeMatch {
    fn from_parts(mut replay: Replay, records: MatchCollectorRecords, roster: OwnedRoster) -> Self {
        let header = HeaderData::from_replay(&mut replay, roster);
        Self {
            header: Some(header),
            intern: StringInterner::default(),
            combat_log: VecDeque::from(std::mem::take(&mut replay.messages.combat_log)),
            smoke_game_times: std::mem::take(&mut replay.messages.smoke_game_times),
            chat: std::mem::take(&mut replay.messages.chat),
            chat_events: std::mem::take(&mut replay.messages.chat_events),
            neutral_items: std::mem::take(&mut replay.messages.neutral_items),
            snapshots: VecDeque::from(records.players.snapshots),
            minute_snapshots: VecDeque::from(records.players.minute_snapshots),
            scoreboard: records.players.scoreboard,
            kill_ticks: records.players.kill_ticks,
            death_ticks: records.players.death_ticks,
            assist_ticks: records.players.assist_ticks,
            resource_indices: records.players.resource_indices,
            starting_items: records.players.starting_items,
            lane_samples: records.players.lane_samples,
            interval_samples: records.players.interval_samples,
            combat_name_updates: records.players.combat_name_updates,
            intervals: records.intervals,
            gold_final: records.gold_final,
            interval_players: records.interval_players.to_vec(),
            interval_team_slots: records.interval_team_slots,
            objectives: records.objectives,
            courier: records.courier,
            draft: records.draft,
            neutral_creeps: records.neutral_creeps,
            camp_stacks: records.camp_stacks,
            stack_credits: records.stack_credits,
            runes: records.runes,
            buybacks: records.buybacks,
            ward_events: records.ward_events,
            hero_visibility: records.visibility.hero_events,
            entity_visibility: VecDeque::from(records.visibility.entity_events),
        }
    }

    fn snapshot_tuple<'py>(
        &mut self,
        py: Python<'py>,
        row: PlayerSnapshot,
    ) -> PyResult<Bound<'py, PyTuple>> {
        let npc_name = self.intern.intern_arc(py, &row.npc_name);
        let ability_levels = PyDict::new(py);
        for (ability, level) in &row.ability_levels {
            let key = self.intern.intern_arc(py, ability);
            ability_levels.set_item(key, *level)?;
        }
        let inventory = PyDict::new(py);
        for (slot, name) in &row.items {
            let val = self.intern.intern_arc(py, name);
            inventory.set_item(*slot, val)?;
        }
        PyTuple::new(
            py,
            [
                row.tick.into_bound_py_any(py)?,
                row.player_id.into_bound_py_any(py)?,
                npc_name.into_bound_py_any(py)?,
                row.team.into_bound_py_any(py)?,
                row.level.into_bound_py_any(py)?,
                row.xp.into_bound_py_any(py)?,
                row.gold.into_bound_py_any(py)?,
                row.net_worth.into_bound_py_any(py)?,
                row.lh.into_bound_py_any(py)?,
                row.dn.into_bound_py_any(py)?,
                row.hp.into_bound_py_any(py)?,
                row.max_hp.into_bound_py_any(py)?,
                row.mana.into_bound_py_any(py)?,
                row.max_mana.into_bound_py_any(py)?,
                row.x.into_bound_py_any(py)?,
                row.y.into_bound_py_any(py)?,
                row.total_earned_gold.into_bound_py_any(py)?,
                row.total_earned_xp.into_bound_py_any(py)?,
                row.game_time_s.into_bound_py_any(py)?,
                row.life_state.into_bound_py_any(py)?,
                ability_levels.into_any(),
                row.total_hero_damage.into_bound_py_any(py)?,
                row.total_hero_healing.into_bound_py_any(py)?,
                row.total_deaths.into_bound_py_any(py)?,
                row.total_stuns.into_bound_py_any(py)?,
                inventory.into_any(),
            ],
        )
    }

    fn combat_tuple<'py>(
        &mut self,
        py: Python<'py>,
        entry: CombatLogEntry,
        log_types: &Bound<'py, PyTuple>,
        sources: &Bound<'py, PyTuple>,
    ) -> PyResult<Bound<'py, PyTuple>> {
        let log_type = log_types.get_item(entry.log_type.as_index())?;
        let source = sources.get_item(entry.source.as_index())?;
        let attacker_name = self.intern.intern_arc(py, &entry.attacker_name);
        let damage_source_name = self.intern.intern_arc(py, &entry.damage_source_name);
        let target_name = self.intern.intern_arc(py, &entry.target_name);
        let inflictor_name = self.intern.intern_arc(py, &entry.inflictor_name);
        let value_name = self.intern.intern_arc(py, &entry.value_name);
        let damage_type = self.intern.intern_str(py, entry.damage_type);

        let assist_players = if entry.assist_players.is_empty() {
            PyTuple::empty(py)
        } else {
            PyTuple::new(py, &entry.assist_players)?
        };

        PyTuple::new(
            py,
            [
                entry.tick.into_bound_py_any(py)?,
                log_type,
                attacker_name.into_bound_py_any(py)?,
                damage_source_name.into_bound_py_any(py)?,
                target_name.into_bound_py_any(py)?,
                inflictor_name.into_bound_py_any(py)?,
                entry.value.into_bound_py_any(py)?,
                entry.attacker_is_hero.into_bound_py_any(py)?,
                entry.target_is_hero.into_bound_py_any(py)?,
                entry.attacker_is_illusion.into_bound_py_any(py)?,
                entry.target_is_illusion.into_bound_py_any(py)?,
                entry.ability_level.into_bound_py_any(py)?,
                entry.gold_reason.into_bound_py_any(py)?,
                entry.xp_reason.into_bound_py_any(py)?,
                value_name.into_bound_py_any(py)?,
                damage_type.into_bound_py_any(py)?,
                entry.stun_duration.into_bound_py_any(py)?,
                entry.neutral_camp_type.into_bound_py_any(py)?,
                entry.neutral_camp_team.into_bound_py_any(py)?,
                entry.location_x.into_bound_py_any(py)?,
                entry.location_y.into_bound_py_any(py)?,
                entry.timestamp_s.into_bound_py_any(py)?,
                entry.game_time_s.into_bound_py_any(py)?,
                entry.will_reincarnate.into_bound_py_any(py)?,
                entry.visible_radiant.into_bound_py_any(py)?,
                entry.visible_dire.into_bound_py_any(py)?,
                entry.modifier_duration_s.into_bound_py_any(py)?,
                entry.modifier_elapsed_duration_s.into_bound_py_any(py)?,
                entry.attacker_team.into_bound_py_any(py)?,
                entry.target_team.into_bound_py_any(py)?,
                source,
                entry.aura_modifier.into_bound_py_any(py)?,
                entry.modifier_purged.into_bound_py_any(py)?,
                entry.modifier_purged_duration_s.into_bound_py_any(py)?,
                entry.rune_type.into_bound_py_any(py)?,
                entry.attacker_is_hero_present.into_bound_py_any(py)?,
                entry.target_is_hero_present.into_bound_py_any(py)?,
                entry.attacker_is_illusion_present.into_bound_py_any(py)?,
                entry.target_is_illusion_present.into_bound_py_any(py)?,
                assist_players.into_any(),
            ],
        )
    }
}

#[pymethods]
impl NativeMatch {
    fn take_header<'py>(&mut self, py: Python<'py>) -> Option<Header<'py>> {
        self.header.take().map(|h| h.into_py(py))
    }

    fn take_player_records<'py>(&mut self, py: Python<'py>) -> PyResult<PlayerRecordsPayload<'py>> {
        let scoreboard = PyDict::new(py);
        for row in std::mem::take(&mut self.scoreboard) {
            scoreboard.set_item(row.player_id, (row.kills, row.deaths, row.assists))?;
        }
        let kill_ticks = std::mem::take(&mut self.kill_ticks)
            .into_iter()
            .map(|r| (r.tick, r.player_id, r.delta))
            .collect();
        let death_ticks = std::mem::take(&mut self.death_ticks)
            .into_iter()
            .map(|r| (r.tick, r.player_id, r.delta))
            .collect();
        let assist_ticks = std::mem::take(&mut self.assist_ticks)
            .into_iter()
            .map(|r| (r.tick, r.player_id, r.delta))
            .collect();
        let resource_indices = self.resource_indices.take();
        let lane_samples = std::mem::take(&mut self.lane_samples)
            .into_iter()
            .map(|r| (r.player_id, r.game_time_s, r.x, r.y))
            .collect();
        let interval_samples = std::mem::take(&mut self.interval_samples)
            .into_iter()
            .map(|r| {
                (
                    r.tick,
                    r.game_time_s,
                    r.player_id,
                    r.x,
                    r.y,
                    r.total_earned_xp,
                    r.life_state,
                )
            })
            .collect();
        let raw_items = std::mem::take(&mut self.starting_items);
        let mut starting_items = Vec::with_capacity(raw_items.len());
        let mut starting_item_order = Vec::with_capacity(raw_items.len());
        for item in raw_items {
            starting_item_order.push((item.combat_log_index, item.target_player_id));
            starting_items.push((item.tick, item.game_time_s, item.npc_name, item.item_name));
        }
        let combat_name_updates = std::mem::take(&mut self.combat_name_updates)
            .into_iter()
            .map(|u| (u.combat_log_index, u.npc_name, u.player_id))
            .collect();
        Ok((
            scoreboard,
            kill_ticks,
            death_ticks,
            assist_ticks,
            resource_indices,
            lane_samples,
            interval_samples,
            starting_items,
            combat_name_updates,
            starting_item_order,
        ))
    }

    fn take_intervals(&mut self) -> IntervalsPayload {
        let intervals = std::mem::take(&mut self.intervals)
            .into_iter()
            .map(|row| {
                (
                    row.tick,
                    row.time_s,
                    row.player_id,
                    row.player_slot,
                    row.team,
                    row.team_slot,
                    row.hero_name,
                    (
                        row.gold,
                        row.xp,
                        row.lh,
                        row.dn,
                        row.net_worth,
                        row.camps_stacked,
                        row.tower_damage,
                        row.hero_damage,
                    ),
                    row.ledger.map(ledger_values),
                )
            })
            .collect();
        let gold_final = std::mem::take(&mut self.gold_final)
            .into_iter()
            .map(|sample| {
                (
                    sample.tick,
                    sample.time_s,
                    sample.player_id,
                    sample.team,
                    sample.team_slot,
                    sample.ledger.map(ledger_values),
                )
            })
            .collect();
        let interval_players = std::mem::take(&mut self.interval_players)
            .into_iter()
            .map(|row| {
                (
                    row.camps_stacked,
                    row.creeps_stacked,
                    row.obs_placed,
                    row.sen_placed,
                    row.rune_pickups,
                    row.tower_kills,
                    row.teamfight_participation,
                    row.firstblood_claimed,
                )
            })
            .collect();
        let team_slots = std::mem::take(&mut self.interval_team_slots);
        (intervals, gold_final, interval_players, team_slots)
    }

    fn take_objectives(&mut self) -> ObjectivesPayload {
        let objectives = std::mem::take(&mut self.objectives);
        (
            objectives
                .tower_kills
                .into_iter()
                .map(|e| {
                    (
                        e.tick,
                        e.team,
                        e.killer,
                        e.tower_name,
                        e.killer_source,
                        e.killer_team,
                    )
                })
                .collect(),
            objectives
                .barracks_kills
                .into_iter()
                .map(|e| {
                    (
                        e.tick,
                        e.team,
                        e.killer,
                        e.barracks_name,
                        e.killer_source,
                        e.killer_team,
                    )
                })
                .collect(),
            objectives
                .roshan_kills
                .into_iter()
                .map(|e| {
                    (
                        e.tick,
                        e.killer,
                        e.kill_number,
                        e.drops,
                        e.killer_source,
                        e.killer_team,
                    )
                })
                .collect(),
            objectives
                .tormentor_kills
                .into_iter()
                .map(|e| {
                    (
                        e.tick,
                        e.killer,
                        e.killer_player_id,
                        e.kill_number,
                        e.killer_team,
                        e.drops,
                    )
                })
                .collect(),
            objectives
                .aegis_events
                .into_iter()
                .map(|e| (e.tick, e.player_id, e.event_type))
                .collect(),
            objectives
                .shrine_kills
                .into_iter()
                .map(|e| (e.tick, e.team))
                .collect(),
            objectives
                .banner_plants
                .into_iter()
                .map(|e| (e.tick, e.team, e.player_id, e.x, e.y))
                .collect(),
            objectives
                .courier_deaths
                .into_iter()
                .map(|e| (e.tick, e.killer, e.killer_source))
                .collect(),
        )
    }

    fn take_misc<'py>(&mut self, py: Python<'py>) -> MiscPayload<'py> {
        let courier = std::mem::take(&mut self.courier)
            .into_iter()
            .map(|s| (s.tick, s.team, s.state, s.flying, s.x, s.y))
            .collect();
        let draft = std::mem::take(&mut self.draft)
            .into_iter()
            .map(|e| {
                (
                    e.tick,
                    e.slot_index,
                    e.hero_id,
                    e.hero_name,
                    e.is_pick,
                    e.team,
                )
            })
            .collect();
        let neutral_creeps = std::mem::take(&mut self.neutral_creeps)
            .into_iter()
            .map(|c| (c.camp_id, c.spawned_tick, c.died_tick))
            .collect();
        let camp_stacks = std::mem::take(&mut self.camp_stacks)
            .into_iter()
            .map(|s| {
                (
                    s.tick,
                    s.camp_id,
                    s.camp_type,
                    s.creeps_before,
                    s.waves_alive,
                )
            })
            .collect();
        let stack_credits = std::mem::take(&mut self.stack_credits)
            .into_iter()
            .map(|c| (c.tick, c.team, c.team_slot, c.camps))
            .collect();
        let runes = std::mem::take(&mut self.runes)
            .into_iter()
            .map(|r| {
                (
                    r.spawn_tick,
                    r.rune_type,
                    r.x,
                    r.y,
                    r.end_tick,
                    r.outcome.as_str(),
                    r.player_id,
                    r.used_tick,
                )
            })
            .collect();
        let buybacks = std::mem::take(&mut self.buybacks)
            .into_iter()
            .map(|b| {
                (
                    b.tick,
                    b.team,
                    b.team_slot,
                    b.cost,
                    b.reliable_gold,
                    b.unreliable_gold,
                )
            })
            .collect();
        let ward_events = std::mem::take(&mut self.ward_events)
            .into_iter()
            .map(|e| {
                (
                    e.tick,
                    e.player_id,
                    e.placer,
                    e.ward_type.as_str(),
                    e.team,
                    e.x,
                    e.y,
                    e.expires_tick,
                    e.killed_tick,
                    e.killer,
                    e.left_attacker,
                    e.left_player_id,
                )
            })
            .collect();
        let chat = std::mem::take(&mut self.chat)
            .into_iter()
            .map(|m| (m.tick, m.player_slot, m.channel, m.text))
            .collect();
        let neutral_items = std::mem::take(&mut self.neutral_items)
            .into_iter()
            .map(|e| (e.tick, PyBytes::new(py, &e.message.payload)))
            .collect();
        let chat_events = std::mem::take(&mut self.chat_events)
            .into_iter()
            .map(|e| {
                (
                    e.tick,
                    e.tick_start_raw_s,
                    PyBytes::new(py, &e.message.payload),
                )
            })
            .collect();
        let smoke_game_times = std::mem::take(&mut self.smoke_game_times);
        (
            courier,
            draft,
            neutral_creeps,
            camp_stacks,
            stack_credits,
            runes,
            buybacks,
            ward_events,
            chat,
            neutral_items,
            chat_events,
            smoke_game_times,
        )
    }

    #[pyo3(signature = (count, minute = false))]
    fn take_player_snapshots_chunk<'py>(
        &mut self,
        py: Python<'py>,
        count: usize,
        minute: bool,
    ) -> PyResult<Vec<Bound<'py, PyTuple>>> {
        let rows = if minute {
            drain_queue(&mut self.minute_snapshots, count)
        } else {
            drain_queue(&mut self.snapshots, count)
        };
        rows.into_iter()
            .map(|row| self.snapshot_tuple(py, row))
            .collect()
    }

    fn take_combat_log_chunk<'py>(
        &mut self,
        py: Python<'py>,
        count: usize,
        log_types: &Bound<'py, PyTuple>,
        sources: &Bound<'py, PyTuple>,
    ) -> PyResult<Vec<Bound<'py, PyTuple>>> {
        validate_enum_tuple(log_types, 16, "CombatLogType")?;
        validate_enum_tuple(sources, 4, "CombatLogSource")?;
        let rows = drain_queue(&mut self.combat_log, count);
        rows.into_iter()
            .map(|entry| self.combat_tuple(py, entry, log_types, sources))
            .collect()
    }

    fn take_hero_visibility<'py>(
        &mut self,
        py: Python<'py>,
        vis_states: &Bound<'py, PyTuple>,
    ) -> PyResult<Vec<Bound<'py, PyTuple>>> {
        validate_enum_tuple(vis_states, 3, "VisibilityState")?;
        let events = std::mem::take(&mut self.hero_visibility);
        events
            .into_iter()
            .map(|event| {
                let hero_name = self.intern.intern_arc(py, &event.hero_name);
                let radiant = vis_states.get_item(event.radiant_state.as_index())?;
                let dire = vis_states.get_item(event.dire_state.as_index())?;
                PyTuple::new(
                    py,
                    [
                        event.tick.into_bound_py_any(py)?,
                        event.player_id.into_bound_py_any(py)?,
                        hero_name.into_bound_py_any(py)?,
                        event.entity_index.into_bound_py_any(py)?,
                        event.entity_serial.into_bound_py_any(py)?,
                        radiant,
                        dire,
                    ],
                )
            })
            .collect()
    }

    fn take_entity_visibility_chunk<'py>(
        &mut self,
        py: Python<'py>,
        count: usize,
        vis_states: &Bound<'py, PyTuple>,
    ) -> PyResult<Vec<Bound<'py, PyTuple>>> {
        validate_enum_tuple(vis_states, 3, "VisibilityState")?;
        let events = drain_queue(&mut self.entity_visibility, count);
        events
            .into_iter()
            .map(|event| {
                let class_name = self.intern.intern_arc(py, &event.class_name);
                let npc_name = self.intern.intern_arc(py, &event.npc_name);
                let radiant = vis_states.get_item(event.radiant_state.as_index())?;
                let dire = vis_states.get_item(event.dire_state.as_index())?;
                PyTuple::new(
                    py,
                    [
                        event.tick.into_bound_py_any(py)?,
                        event.entity_index.into_bound_py_any(py)?,
                        event.entity_serial.into_bound_py_any(py)?,
                        class_name.into_bound_py_any(py)?,
                        npc_name.into_bound_py_any(py)?,
                        event.team.into_bound_py_any(py)?,
                        event.active.into_bound_py_any(py)?,
                        radiant,
                        dire,
                    ],
                )
            })
            .collect()
    }
}

/// Parses once by streaming the replay file and frees entity/schema state before returning.
#[pyfunction]
fn parse_match(
    py: Python<'_>,
    path: PathBuf,
    hero_catalog: Vec<(i32, String)>,
    camp_centres: Vec<(i64, f64, f64)>,
) -> PyResult<NativeMatch> {
    py.detach(|| {
        let mut collectors =
            EntityCollectors::new(hero_catalog, 150).with_neutral_camps(camp_centres);
        let replay =
            parse_replay_file(&path, &mut collectors).map_err(|err| io_err_to_py(err, path))?;
        if let Some(ReplayError::Clock(error)) = replay.parse_error {
            return Err(clock_error(error));
        }
        let records = collectors.finish_for_match(&replay);
        let roster = collect_roster_owned(&replay);
        Ok(NativeMatch::from_parts(replay, records, roster))
    })
}

pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<NativeMatch>()?;
    module.add_function(wrap_pyfunction!(parse_match, module)?)?;
    Ok(())
}
