//! Private inspection adapter for comparing Rust collector records with Python.

use std::path::PathBuf;

use gem_core::collectors::{CollectedRecords, EntityCollectors, LedgerSample};
use gem_core::replay::parse_replay;
use pyo3::prelude::*;

use crate::replay::read_demo;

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
type LedgerValues = (Vec<i64>, Vec<Option<i64>>);
type LedgerRow = (u32, i64, usize, u8, usize, Option<LedgerValues>);

#[pyclass]
struct NativeCollectors {
    tick: u32,
    error: Option<String>,
    truncated_at_tick: Option<u32>,
    records: CollectedRecords,
}

#[pymethods]
impl NativeCollectors {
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

    fn gold_minutes(&self) -> Vec<LedgerRow> {
        self.records.gold_minutes.iter().map(ledger_row).collect()
    }

    fn gold_final(&self) -> Vec<LedgerRow> {
        self.records.gold_final.iter().map(ledger_row).collect()
    }
}

fn ledger_row(sample: &LedgerSample) -> LedgerRow {
    (
        sample.tick,
        sample.time_s,
        sample.player_id,
        sample.team,
        sample.team_slot,
        sample
            .ledger
            .map(|ledger| (ledger.required.to_vec(), ledger.optional.to_vec())),
    )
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
        let data = read_demo(path)?;
        let mut collectors = EntityCollectors::new(hero_catalog, courier_interval);
        if let Some(centres) = camp_centres {
            collectors = collectors.with_neutral_camps(centres);
        }
        let replay = parse_replay(&data, &mut collectors);
        let records = collectors.finish(&replay);
        Ok(NativeCollectors {
            tick: replay.tick,
            error: replay.parse_error.as_ref().map(ToString::to_string),
            truncated_at_tick: replay.truncated_at_tick,
            records,
        })
    })
}

pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<NativeCollectors>()?;
    module.add_function(wrap_pyfunction!(parse_collectors, module)?)?;
    Ok(())
}
