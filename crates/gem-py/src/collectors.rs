//! Private inspection adapter for comparing Rust collector records with Python.

use std::path::PathBuf;

use gem_core::collectors::{
    CollectedRecords, EntityCollectors, GoldLedger, LedgerSample, PlayerSnapshot,
};
use gem_core::replay::{Replay, ReplayError, parse_replay};
use pyo3::prelude::*;
use pyo3::types::PyDict;

use crate::replay::{NativeReplay, read_demo};
use crate::state::clock_error;

type DraftRow<'a> = (u32, usize, i64, &'a str, bool, i64);
type CourierRow = (u32, i64, i64, bool, Option<f64>, Option<f64>);
type RuneRow<'a> = (
    u32,
    i64,
    Option<f64>,
    Option<f64>,
    Option<u32>,
    &'a str,
    Option<i32>,
    Option<u32>,
);
type BuybackRow = (u32, u8, usize, i128, Option<i128>, Option<i128>);
type WardRow<'a> = (
    u32,
    u32,
    u32,
    u8,
    &'a str,
    Option<i64>,
    Option<(f64, f64)>,
    Option<u32>,
);
type SpawnerRow<'a> = (u32, Option<(f64, f64)>, Option<i64>, &'a [(u32, i64)]);
type CreepRow = (Option<i64>, u32, Option<u32>);
type StackRow<'a> = (u32, Option<i64>, Option<&'a str>, usize, usize);
type StackCreditRow = (u32, u8, usize, i128);
type HeroVisibilityRow<'a> = (u32, usize, &'a str, u32, u32, &'static str, &'static str);
type EntityVisibilityRow<'a> = (
    u32,
    u32,
    u32,
    &'a str,
    &'a str,
    Option<i64>,
    bool,
    &'static str,
    &'static str,
);
type LedgerValues = (Vec<i64>, Vec<Option<i64>>);
type IntervalMetrics = (i64, i64, i64, i64, i64);
type IntervalRow<'a> = (
    u32,
    i64,
    usize,
    usize,
    u8,
    usize,
    &'a str,
    IntervalMetrics,
    Option<LedgerValues>,
);
type IntervalPlayerRow = (i64, i64, i64, i64, i64, i64, f64, i64);
type IntervalAdvantage = (Vec<i64>, Vec<i128>, Vec<i128>);
type BuffRow = (usize, u8, u8, u8);
type LedgerRow = (u32, i64, usize, u8, usize, Option<LedgerValues>);
type WardEventRow<'a> = (
    u32,
    i64,
    &'a str,
    &'static str,
    i64,
    Option<f64>,
    Option<f64>,
    Option<u32>,
    Option<u32>,
    &'a str,
    Option<&'a str>,
    Option<i64>,
);

#[pyclass]
struct NativeCollectors {
    tick: u32,
    error: Option<String>,
    truncated_at_tick: Option<u32>,
    records: CollectedRecords,
}

#[pymethods]
impl NativeCollectors {
    fn ward_events(&self) -> Vec<WardEventRow<'_>> {
        self.records
            .ward_events
            .iter()
            .map(|event| {
                (
                    event.tick,
                    event.player_id,
                    event.placer.as_str(),
                    event.ward_type.as_str(),
                    event.team,
                    event.x,
                    event.y,
                    event.expires_tick,
                    event.killed_tick,
                    event.killer.as_str(),
                    event.left_attacker.as_deref(),
                    event.left_player_id,
                )
            })
            .collect()
    }

    fn interval_team_slots(&self) -> &[(u8, usize, usize)] {
        &self.records.interval_team_slots
    }

    fn combat_name_updates(&self) -> Vec<(usize, &str, usize)> {
        self.records
            .players
            .combat_name_updates
            .iter()
            .map(|update| {
                (
                    update.combat_log_index,
                    update.npc_name.as_str(),
                    update.player_id,
                )
            })
            .collect()
    }

    fn starting_item_order(&self) -> Vec<(usize, Option<usize>)> {
        self.records
            .players
            .starting_items
            .iter()
            .map(|item| (item.combat_log_index, item.target_player_id))
            .collect()
    }

    fn progress(&self) -> (u32, Option<&str>, Option<u32>) {
        (self.tick, self.error.as_deref(), self.truncated_at_tick)
    }

    fn draft(&self) -> Vec<DraftRow<'_>> {
        self.records
            .draft
            .iter()
            .map(|event| {
                (
                    event.tick,
                    event.slot_index,
                    event.hero_id,
                    event.hero_name.as_str(),
                    event.is_pick,
                    event.team,
                )
            })
            .collect()
    }

    fn courier(&self) -> Vec<CourierRow> {
        self.records
            .courier
            .iter()
            .map(|sample| {
                (
                    sample.tick,
                    sample.team,
                    sample.state,
                    sample.flying,
                    sample.x,
                    sample.y,
                )
            })
            .collect()
    }

    fn runes(&self) -> Vec<RuneRow<'_>> {
        self.records
            .runes
            .iter()
            .map(|rune| {
                (
                    rune.spawn_tick,
                    rune.rune_type,
                    rune.x,
                    rune.y,
                    rune.end_tick,
                    rune.outcome.as_str(),
                    rune.player_id,
                    rune.used_tick,
                )
            })
            .collect()
    }

    fn buybacks(&self) -> Vec<BuybackRow> {
        self.records
            .buybacks
            .iter()
            .map(|spend| {
                (
                    spend.tick,
                    spend.team,
                    spend.team_slot,
                    spend.cost,
                    spend.reliable_gold,
                    spend.unreliable_gold,
                )
            })
            .collect()
    }

    fn wards(&self) -> Vec<WardRow<'_>> {
        self.records
            .wards
            .iter()
            .map(|ward| {
                (
                    ward.tick,
                    ward.index,
                    ward.serial,
                    ward.op.bits(),
                    ward.ward_type.as_str(),
                    ward.team,
                    ward.position,
                    ward.owner_handle,
                )
            })
            .collect()
    }

    fn neutral_spawners(&self) -> Vec<SpawnerRow<'_>> {
        self.records
            .neutral_camps
            .spawners
            .iter()
            .map(|spawner| {
                (
                    spawner.index,
                    spawner.position,
                    spawner.camp_id,
                    spawner.types.as_slice(),
                )
            })
            .collect()
    }

    fn neutral_creeps(&self) -> Vec<CreepRow> {
        self.records
            .neutral_camps
            .creeps
            .iter()
            .map(|creep| (creep.camp_id, creep.spawned_tick, creep.died_tick))
            .collect()
    }

    fn camp_stacks(&self) -> Vec<StackRow<'_>> {
        self.records
            .neutral_camps
            .stacks
            .iter()
            .map(|stack| {
                (
                    stack.tick,
                    stack.camp_id,
                    stack.camp_type,
                    stack.creeps_before,
                    stack.waves_alive,
                )
            })
            .collect()
    }

    fn stack_credits(&self) -> Vec<StackCreditRow> {
        self.records
            .neutral_camps
            .credits
            .iter()
            .map(|credit| (credit.tick, credit.team, credit.team_slot, credit.camps))
            .collect()
    }

    fn objectives<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let objectives = &self.records.objectives;
        let records = PyDict::new(py);
        records.set_item(
            "tower_kills",
            objectives
                .tower_kills
                .iter()
                .map(|event| {
                    (
                        event.tick,
                        event.team,
                        event.killer.as_str(),
                        event.tower_name.as_str(),
                        event.killer_source.as_str(),
                        event.killer_team,
                    )
                })
                .collect::<Vec<_>>(),
        )?;
        records.set_item(
            "barracks_kills",
            objectives
                .barracks_kills
                .iter()
                .map(|event| {
                    (
                        event.tick,
                        event.team,
                        event.killer.as_str(),
                        event.barracks_name.as_str(),
                        event.killer_source.as_str(),
                        event.killer_team,
                    )
                })
                .collect::<Vec<_>>(),
        )?;
        records.set_item(
            "roshan_kills",
            objectives
                .roshan_kills
                .iter()
                .map(|event| {
                    (
                        event.tick,
                        event.killer.as_str(),
                        event.kill_number,
                        event.drops.as_slice(),
                        event.killer_source.as_str(),
                        event.killer_team,
                    )
                })
                .collect::<Vec<_>>(),
        )?;
        records.set_item(
            "tormentor_kills",
            objectives
                .tormentor_kills
                .iter()
                .map(|event| {
                    (
                        event.tick,
                        event.killer.as_str(),
                        event.killer_player_id,
                        event.kill_number,
                        event.killer_team,
                        event.drops.as_slice(),
                    )
                })
                .collect::<Vec<_>>(),
        )?;
        records.set_item(
            "aegis_events",
            objectives
                .aegis_events
                .iter()
                .map(|event| (event.tick, event.player_id, event.event_type))
                .collect::<Vec<_>>(),
        )?;
        records.set_item(
            "shrine_kills",
            objectives
                .shrine_kills
                .iter()
                .map(|event| (event.tick, event.team))
                .collect::<Vec<_>>(),
        )?;
        records.set_item(
            "banner_plants",
            objectives
                .banner_plants
                .iter()
                .map(|event| (event.tick, event.team, event.player_id, event.x, event.y))
                .collect::<Vec<_>>(),
        )?;
        records.set_item(
            "courier_deaths",
            objectives
                .courier_deaths
                .iter()
                .map(|event| {
                    (
                        event.tick,
                        event.killer.as_str(),
                        event.killer_source.as_str(),
                    )
                })
                .collect::<Vec<_>>(),
        )?;
        Ok(records)
    }

    fn hero_visibility(&self) -> Vec<HeroVisibilityRow<'_>> {
        self.records
            .visibility
            .hero_events
            .iter()
            .map(|event| {
                (
                    event.tick,
                    event.player_id,
                    event.hero_name.as_ref(),
                    event.entity_index,
                    event.entity_serial,
                    event.radiant_state.as_str(),
                    event.dire_state.as_str(),
                )
            })
            .collect()
    }

    fn entity_visibility(&self) -> Vec<EntityVisibilityRow<'_>> {
        self.records
            .visibility
            .entity_events
            .iter()
            .map(|event| {
                (
                    event.tick,
                    event.entity_index,
                    event.entity_serial,
                    event.class_name.as_ref(),
                    event.npc_name.as_ref(),
                    event.team,
                    event.active,
                    event.radiant_state.as_str(),
                    event.dire_state.as_str(),
                )
            })
            .collect()
    }

    #[pyo3(signature = (minute = false))]
    fn player_snapshot_len(&self, minute: bool) -> usize {
        self.player_rows(minute).len()
    }

    #[pyo3(signature = (start, count, minute = false))]
    fn player_snapshots<'py>(
        &self,
        py: Python<'py>,
        start: usize,
        count: usize,
        minute: bool,
    ) -> PyResult<Vec<Bound<'py, PyDict>>> {
        self.player_rows(minute)
            .iter()
            .skip(start)
            .take(count)
            .map(|row| player_snapshot_dict(py, row))
            .collect()
    }

    fn player_records<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let source = &self.records.players;
        let records = PyDict::new(py);
        records.set_item(
            "terminal_heroes",
            source
                .terminal_heroes
                .iter()
                .map(|row| (row.player_id, row.npc_name.as_str(), row.team))
                .collect::<Vec<_>>(),
        )?;
        let scoreboard = PyDict::new(py);
        for row in &source.scoreboard {
            scoreboard.set_item(row.player_id, (row.kills, row.deaths, row.assists))?;
        }
        records.set_item("scoreboard", scoreboard)?;
        records.set_item(
            "kill_ticks",
            source
                .kill_ticks
                .iter()
                .map(|row| (row.tick, row.player_id, row.delta))
                .collect::<Vec<_>>(),
        )?;
        records.set_item(
            "death_ticks",
            source
                .death_ticks
                .iter()
                .map(|row| (row.tick, row.player_id, row.delta))
                .collect::<Vec<_>>(),
        )?;
        records.set_item(
            "starting_items",
            source
                .starting_items
                .iter()
                .map(|row| {
                    (
                        row.tick,
                        row.game_time_s,
                        row.npc_name.as_str(),
                        row.item_name.as_str(),
                    )
                })
                .collect::<Vec<_>>(),
        )?;
        records.set_item("first_snapshot_tick", &source.first_snapshot_tick)?;
        records.set_item(
            "lane_samples",
            source
                .lane_samples
                .iter()
                .map(|row| (row.player_id, row.game_time_s, row.x, row.y, row.cell()))
                .collect::<Vec<_>>(),
        )?;
        records.set_item(
            "interval_samples",
            source
                .interval_samples
                .iter()
                .map(|row| {
                    (
                        row.tick,
                        row.game_time_s,
                        row.player_id,
                        row.x,
                        row.y,
                        row.total_earned_xp,
                        row.life_state,
                    )
                })
                .collect::<Vec<_>>(),
        )?;
        Ok(records)
    }

    fn interval_snapshots(&self) -> Vec<IntervalRow<'_>> {
        self.records
            .intervals
            .iter()
            .map(|row| {
                (
                    row.tick,
                    row.time_s,
                    row.player_id,
                    row.player_slot,
                    row.team,
                    row.team_slot,
                    row.hero_name.as_str(),
                    (row.gold, row.xp, row.lh, row.dn, row.net_worth),
                    row.ledger.map(ledger_values),
                )
            })
            .collect()
    }

    fn interval_players(&self) -> Vec<IntervalPlayerRow> {
        self.records
            .interval_players
            .iter()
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
            .collect()
    }

    fn interval_advantage(&self) -> Option<IntervalAdvantage> {
        let samples = &self.records.interval_advantage;
        (!samples.is_empty()).then(|| {
            (
                samples.iter().map(|row| row.time_s).collect(),
                samples.iter().map(|row| row.gold).collect(),
                samples.iter().map(|row| row.xp).collect(),
            )
        })
    }

    fn building_status(&self) -> (u32, u32, u32, u32) {
        let mask = &self.records.postgame.building_status;
        (
            mask.tower_status_radiant,
            mask.tower_status_dire,
            mask.barracks_status_radiant,
            mask.barracks_status_dire,
        )
    }

    fn permanent_buffs(&self) -> Vec<BuffRow> {
        self.records
            .postgame
            .permanent_buffs
            .iter()
            .enumerate()
            .filter_map(|(player_id, flags)| {
                let flags = flags.as_ref()?;
                Some((
                    player_id,
                    flags.aghanims_scepter,
                    flags.aghanims_shard,
                    flags.moonshard,
                ))
            })
            .collect()
    }

    fn gold_minutes(&self) -> Vec<LedgerRow> {
        self.records.gold_minutes.iter().map(ledger_row).collect()
    }

    fn gold_final(&self) -> Vec<LedgerRow> {
        self.records.gold_final.iter().map(ledger_row).collect()
    }
}

impl NativeCollectors {
    fn player_rows(&self, minute: bool) -> &[PlayerSnapshot] {
        if minute {
            &self.records.players.minute_snapshots
        } else {
            &self.records.players.snapshots
        }
    }
}

fn player_snapshot_dict<'py>(
    py: Python<'py>,
    row: &PlayerSnapshot,
) -> PyResult<Bound<'py, PyDict>> {
    let item = PyDict::new(py);
    item.set_item("tick", row.tick)?;
    item.set_item("player_id", row.player_id)?;
    item.set_item("npc_name", row.npc_name.as_str())?;
    item.set_item("team", row.team)?;
    item.set_item("level", row.level)?;
    item.set_item("xp", row.xp)?;
    item.set_item("gold", row.gold)?;
    item.set_item("net_worth", row.net_worth)?;
    item.set_item("lh", row.lh)?;
    item.set_item("dn", row.dn)?;
    item.set_item("hp", row.hp)?;
    item.set_item("max_hp", row.max_hp)?;
    item.set_item("mana", row.mana)?;
    item.set_item("max_mana", row.max_mana)?;
    item.set_item("x", row.x)?;
    item.set_item("y", row.y)?;
    item.set_item("total_earned_gold", row.total_earned_gold)?;
    item.set_item("total_earned_xp", row.total_earned_xp)?;
    item.set_item("game_time_s", row.game_time_s)?;
    item.set_item("life_state", row.life_state)?;
    let ability_levels = PyDict::new(py);
    for (ability, level) in &row.ability_levels {
        ability_levels.set_item(ability.as_str(), *level)?;
    }
    item.set_item("ability_levels", ability_levels)?;
    item.set_item("total_hero_damage", row.total_hero_damage)?;
    item.set_item("total_hero_healing", row.total_hero_healing)?;
    item.set_item("total_deaths", row.total_deaths)?;
    item.set_item("total_stuns", row.total_stuns)?;
    let inventory = PyDict::new(py);
    for (slot, name) in &row.items {
        inventory.set_item(*slot, name.as_str())?;
    }
    item.set_item("items", inventory)?;
    Ok(item)
}

fn ledger_row(sample: &LedgerSample) -> LedgerRow {
    (
        sample.tick,
        sample.time_s,
        sample.player_id,
        sample.team,
        sample.team_slot,
        sample.ledger.map(ledger_values),
    )
}

fn ledger_values(ledger: GoldLedger) -> LedgerValues {
    (ledger.required.to_vec(), ledger.optional.to_vec())
}

#[pyfunction]
#[pyo3(signature = (path, hero_catalog, courier_interval = 150, camp_centres = None))]
fn parse_collectors(
    py: Python<'_>,
    path: PathBuf,
    hero_catalog: Vec<(i32, String)>,
    courier_interval: u32,
    camp_centres: Option<Vec<(i64, f64, f64)>>,
) -> PyResult<NativeCollectors> {
    py.detach(|| {
        let (_, collectors) = collect_replay(path, hero_catalog, courier_interval, camp_centres)?;
        Ok(collectors)
    })
}

/// Parses once and returns the replay state and collector records for assembly.
#[pyfunction]
fn parse_match(
    py: Python<'_>,
    path: PathBuf,
    hero_catalog: Vec<(i32, String)>,
    camp_centres: Vec<(i64, f64, f64)>,
) -> PyResult<(NativeReplay, NativeCollectors)> {
    py.detach(|| {
        let (replay, collectors) = collect_replay(path, hero_catalog, 150, Some(camp_centres))?;
        if let Some(ReplayError::Clock(error)) = replay.parse_error {
            return Err(clock_error(error));
        }
        Ok((NativeReplay::without_trace(replay), collectors))
    })
}

fn collect_replay(
    path: PathBuf,
    hero_catalog: Vec<(i32, String)>,
    courier_interval: u32,
    camp_centres: Option<Vec<(i64, f64, f64)>>,
) -> PyResult<(Replay, NativeCollectors)> {
    let data = read_demo(path)?;
    let mut collectors = EntityCollectors::new(hero_catalog, courier_interval);
    if let Some(centres) = camp_centres {
        collectors = collectors.with_neutral_camps(centres);
    }
    let replay = parse_replay(&data, &mut collectors);
    let records = collectors.finish(&replay);
    let collectors = NativeCollectors {
        tick: replay.tick,
        error: replay.parse_error.as_ref().map(ToString::to_string),
        truncated_at_tick: replay.truncated_at_tick,
        records,
    };
    Ok((replay, collectors))
}

pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<NativeCollectors>()?;
    module.add_function(wrap_pyfunction!(parse_collectors, module)?)?;
    module.add_function(wrap_pyfunction!(parse_match, module)?)?;
    Ok(())
}
