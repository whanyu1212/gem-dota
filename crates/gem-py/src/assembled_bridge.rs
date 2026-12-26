//! Direct PyO3 materialization bridge for `gem.parse()`.
//!
//! Runs both replay parsing and the full `gem_core::post_parse::assemble_match`
//! pipeline inside `py.detach()`, then materializes `CombatLogEntry`,
//! `HeroVisibilityEvent`, and `EntityVisibilityEvent` directly as Python
//! dataclass instances (without intermediate tuple layers or `PlayerStateSnapshot`
//! transfer) while preserving exact `CombatLogEntry` object identity across
//! `combat_log` and per-player log lists.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

use gem_core::collectors::{EntityCollectors, GoldLedger};
use gem_core::post_parse::{
    AssembledAssistLogEntry, AssembledBuybackEvent, AssembledCampStack, AssembledFight,
    AssembledGoldLedger, AssembledGoldLedgerSnapshot, AssembledMatch, AssembledMaxHeroHit,
    AssembledNeutralCreep, AssembledObjective, AssembledOpenDotaTeamfight, AssembledPlayer,
    AssembledSmokeEvent, AssembledVisionModifierEvent, AssembledVisionModifierPairingIssue,
    AssembledWardLeftEntry, MaxHeroHitTime, assemble_match_with_state,
};
use gem_core::replay::{ReplayError, parse_replay_file};
use gem_core::state::combat_log::CombatLogSource;
use gem_core::world::{StateConfig, StateIndex};
use pyo3::IntoPyObjectExt;
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyBytes, PyDict, PyFloat, PyList, PyString, PyTuple};

use crate::match_bridge::{Header, HeaderData, StringInterner, validate_enum_tuple};
use crate::replay::{collect_roster_owned, io_err_to_py};
use crate::state::clock_error;
use crate::world_bridge::NativeStateIndex;

type PlayerCombatLogLists<'py> = (
    Bound<'py, PyList>,
    Bound<'py, PyList>,
    Bound<'py, PyList>,
    Bound<'py, PyList>,
);

struct CombatEntryFieldKeys<'py> {
    dict_attr: Bound<'py, PyString>,
    tick: Bound<'py, PyString>,
    log_type: Bound<'py, PyString>,
    attacker_name: Bound<'py, PyString>,
    damage_source_name: Bound<'py, PyString>,
    target_name: Bound<'py, PyString>,
    inflictor_name: Bound<'py, PyString>,
    value: Bound<'py, PyString>,
    attacker_is_hero: Bound<'py, PyString>,
    target_is_hero: Bound<'py, PyString>,
    attacker_is_illusion: Bound<'py, PyString>,
    target_is_illusion: Bound<'py, PyString>,
    ability_level: Bound<'py, PyString>,
    gold_reason: Bound<'py, PyString>,
    xp_reason: Bound<'py, PyString>,
    value_name: Bound<'py, PyString>,
    damage_type: Bound<'py, PyString>,
    stun_duration: Bound<'py, PyString>,
    neutral_camp_type: Bound<'py, PyString>,
    neutral_camp_team: Bound<'py, PyString>,
    location_x: Bound<'py, PyString>,
    location_y: Bound<'py, PyString>,
    timestamp_s: Bound<'py, PyString>,
    game_time_s: Bound<'py, PyString>,
    will_reincarnate: Bound<'py, PyString>,
    visible_radiant: Bound<'py, PyString>,
    visible_dire: Bound<'py, PyString>,
    modifier_duration_s: Bound<'py, PyString>,
    modifier_elapsed_duration_s: Bound<'py, PyString>,
    attacker_team: Bound<'py, PyString>,
    target_team: Bound<'py, PyString>,
    source: Bound<'py, PyString>,
    aura_modifier: Bound<'py, PyString>,
    modifier_purged: Bound<'py, PyString>,
    modifier_purged_duration_s: Bound<'py, PyString>,
    rune_type: Bound<'py, PyString>,
    attacker_is_hero_present: Bound<'py, PyString>,
    target_is_hero_present: Bound<'py, PyString>,
    attacker_is_illusion_present: Bound<'py, PyString>,
    target_is_illusion_present: Bound<'py, PyString>,
    assist_players: Bound<'py, PyString>,
}

impl<'py> CombatEntryFieldKeys<'py> {
    fn new(py: Python<'py>) -> Self {
        Self {
            dict_attr: PyString::intern(py, "__dict__").clone(),
            tick: PyString::intern(py, "tick").clone(),
            log_type: PyString::intern(py, "log_type").clone(),
            attacker_name: PyString::intern(py, "attacker_name").clone(),
            damage_source_name: PyString::intern(py, "damage_source_name").clone(),
            target_name: PyString::intern(py, "target_name").clone(),
            inflictor_name: PyString::intern(py, "inflictor_name").clone(),
            value: PyString::intern(py, "value").clone(),
            attacker_is_hero: PyString::intern(py, "attacker_is_hero").clone(),
            target_is_hero: PyString::intern(py, "target_is_hero").clone(),
            attacker_is_illusion: PyString::intern(py, "attacker_is_illusion").clone(),
            target_is_illusion: PyString::intern(py, "target_is_illusion").clone(),
            ability_level: PyString::intern(py, "ability_level").clone(),
            gold_reason: PyString::intern(py, "gold_reason").clone(),
            xp_reason: PyString::intern(py, "xp_reason").clone(),
            value_name: PyString::intern(py, "value_name").clone(),
            damage_type: PyString::intern(py, "damage_type").clone(),
            stun_duration: PyString::intern(py, "stun_duration").clone(),
            neutral_camp_type: PyString::intern(py, "neutral_camp_type").clone(),
            neutral_camp_team: PyString::intern(py, "neutral_camp_team").clone(),
            location_x: PyString::intern(py, "location_x").clone(),
            location_y: PyString::intern(py, "location_y").clone(),
            timestamp_s: PyString::intern(py, "timestamp_s").clone(),
            game_time_s: PyString::intern(py, "game_time_s").clone(),
            will_reincarnate: PyString::intern(py, "will_reincarnate").clone(),
            visible_radiant: PyString::intern(py, "visible_radiant").clone(),
            visible_dire: PyString::intern(py, "visible_dire").clone(),
            modifier_duration_s: PyString::intern(py, "modifier_duration_s").clone(),
            modifier_elapsed_duration_s: PyString::intern(py, "modifier_elapsed_duration_s")
                .clone(),
            attacker_team: PyString::intern(py, "attacker_team").clone(),
            target_team: PyString::intern(py, "target_team").clone(),
            source: PyString::intern(py, "source").clone(),
            aura_modifier: PyString::intern(py, "aura_modifier").clone(),
            modifier_purged: PyString::intern(py, "modifier_purged").clone(),
            modifier_purged_duration_s: PyString::intern(py, "modifier_purged_duration_s").clone(),
            rune_type: PyString::intern(py, "rune_type").clone(),
            attacker_is_hero_present: PyString::intern(py, "attacker_is_hero_present").clone(),
            target_is_hero_present: PyString::intern(py, "target_is_hero_present").clone(),
            attacker_is_illusion_present: PyString::intern(py, "attacker_is_illusion_present")
                .clone(),
            target_is_illusion_present: PyString::intern(py, "target_is_illusion_present").clone(),
            assist_players: PyString::intern(py, "assist_players").clone(),
        }
    }

    fn build_template(
        &self,
        py: Python<'py>,
        empty_str: &Bound<'py, PyString>,
        default_source: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let d = PyDict::new(py);
        let zero = 0i32.into_pyobject(py)?;
        let zero_f = PyFloat::new(py, 0.0);
        let py_true = PyBool::new(py, true);
        let py_false = PyBool::new(py, false);
        let none = py.None();
        let empty_tuple = PyTuple::empty(py);

        // Pre-populate with the most common S2 values (~62–99.9% hit rate) so the
        // per-entry loop only overwrites fields that differ from this template.
        d.set_item(&self.tick, &zero)?;
        d.set_item(&self.log_type, &none)?;
        d.set_item(&self.attacker_name, empty_str)?;
        d.set_item(&self.damage_source_name, empty_str)?;
        d.set_item(&self.target_name, empty_str)?;
        d.set_item(&self.inflictor_name, empty_str)?;
        d.set_item(&self.value, &zero)?;
        d.set_item(&self.attacker_is_hero, py_true)?;
        d.set_item(&self.target_is_hero, py_true)?;
        d.set_item(&self.attacker_is_illusion, py_false)?;
        d.set_item(&self.target_is_illusion, py_false)?;
        d.set_item(&self.ability_level, &zero)?;
        d.set_item(&self.gold_reason, &zero)?;
        d.set_item(&self.xp_reason, &zero)?;
        d.set_item(&self.value_name, empty_str)?;
        d.set_item(&self.damage_type, empty_str)?;
        d.set_item(&self.stun_duration, &zero_f)?;
        d.set_item(&self.neutral_camp_type, &zero)?;
        d.set_item(&self.neutral_camp_team, &zero)?;
        d.set_item(&self.location_x, &none)?;
        d.set_item(&self.location_y, &none)?;
        d.set_item(&self.timestamp_s, &none)?;
        d.set_item(&self.game_time_s, &none)?;
        d.set_item(&self.will_reincarnate, py_false)?;
        d.set_item(&self.visible_radiant, py_true)?;
        d.set_item(&self.visible_dire, py_true)?;
        d.set_item(&self.modifier_duration_s, &none)?;
        d.set_item(&self.modifier_elapsed_duration_s, &none)?;
        d.set_item(&self.attacker_team, &none)?;
        d.set_item(&self.target_team, &none)?;
        d.set_item(&self.source, default_source)?;
        d.set_item(&self.aura_modifier, &none)?;
        d.set_item(&self.modifier_purged, &none)?;
        d.set_item(&self.modifier_purged_duration_s, &none)?;
        d.set_item(&self.rune_type, &none)?;
        d.set_item(&self.attacker_is_hero_present, py_true)?;
        d.set_item(&self.target_is_hero_present, py_true)?;
        d.set_item(&self.attacker_is_illusion_present, py_true)?;
        d.set_item(&self.target_is_illusion_present, py_true)?;
        d.set_item(&self.assist_players, empty_tuple)?;
        Ok(d)
    }
}

fn str_i64_dict<'py>(
    py: Python<'py>,
    intern: &mut StringInterner,
    map: HashMap<String, i64>,
) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    for (k, v) in map {
        let key = intern.intern_str(py, &k);
        d.set_item(key, v)?;
    }
    Ok(d)
}

fn nested_str_i64_dict<'py>(
    py: Python<'py>,
    intern: &mut StringInterner,
    map: HashMap<String, HashMap<String, i64>>,
) -> PyResult<Bound<'py, PyDict>> {
    let outer = PyDict::new(py);
    for (k, inner_map) in map {
        let key = intern.intern_str(py, &k);
        let inner = str_i64_dict(py, intern, inner_map)?;
        outer.set_item(key, inner)?;
    }
    Ok(outer)
}

fn lane_pos_dict<'py>(
    py: Python<'py>,
    intern: &mut StringInterner,
    map: BTreeMap<i64, BTreeMap<i64, i64>>,
) -> PyResult<Bound<'py, PyDict>> {
    let outer = PyDict::new(py);
    for (x, col) in map {
        let xk = intern.intern_str(py, &x.to_string());
        let inner = PyDict::new(py);
        for (y, count) in col {
            let yk = intern.intern_str(py, &y.to_string());
            inner.set_item(yk, count)?;
        }
        outer.set_item(xk, inner)?;
    }
    Ok(outer)
}

fn max_hero_hit_dict<'py>(
    py: Python<'py>,
    intern: &mut StringInterner,
    hit: AssembledMaxHeroHit,
) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("type", "max_hero_hit")?;
    match hit.time {
        MaxHeroHitTime::Int(t) => d.set_item("time", t)?,
        MaxHeroHitTime::Float(t) => d.set_item("time", t)?,
        MaxHeroHitTime::None => d.set_item("time", py.None())?,
    }
    d.set_item("max", true)?;
    if let Some(inflictor) = hit.inflictor {
        d.set_item("inflictor", intern.intern_str(py, &inflictor))?;
    }
    d.set_item("unit", intern.intern_str(py, &hit.unit))?;
    d.set_item("key", intern.intern_str(py, &hit.key))?;
    d.set_item("value", hit.value)?;
    Ok(d)
}

fn ward_left_dict<'py>(
    py: Python<'py>,
    intern: &mut StringInterner,
    entry: AssembledWardLeftEntry,
) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("time", entry.time)?;
    d.set_item("type", intern.intern_str(py, entry.entry_type))?;
    d.set_item("key", entry.key)?;
    d.set_item("slot", entry.slot)?;
    d.set_item("player_slot", entry.player_slot)?;
    d.set_item("x", entry.x)?;
    d.set_item("y", entry.y)?;
    d.set_item("entityleft", true)?;
    if let Some(attacker) = entry.attackername {
        d.set_item("attackername", intern.intern_str(py, &attacker))?;
    }
    Ok(d)
}

fn objective_dict<'py>(
    py: Python<'py>,
    intern: &mut StringInterner,
    obj: AssembledObjective,
) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("time", obj.time)?;
    d.set_item("type", intern.intern_str(py, obj.obj_type))?;
    if let Some(key) = obj.key {
        d.set_item("key", intern.intern_str(py, &key))?;
    }
    if let Some(unit) = obj.unit {
        d.set_item("unit", intern.intern_str(py, &unit))?;
    }
    if let Some(slot) = obj.slot {
        d.set_item("slot", slot)?;
    }
    if let Some(player_slot) = obj.player_slot {
        d.set_item("player_slot", player_slot)?;
    }
    if let Some(team) = obj.team {
        d.set_item("team", team)?;
    }
    if let Some(killer) = obj.killer {
        d.set_item("killer", killer)?;
    }
    if let Some(value) = obj.value {
        d.set_item("value", value)?;
    }
    if let Some(vps) = obj.victim_player_slot {
        d.set_item("victim_player_slot", vps)?;
    }
    Ok(d)
}

fn ledger_snapshot_tuple<'py>(
    py: Python<'py>,
    snap: AssembledGoldLedgerSnapshot,
) -> PyResult<Bound<'py, PyTuple>> {
    let GoldLedger { required, optional } = snap.ledger;
    PyTuple::new(
        py,
        [
            snap.tick.into_bound_py_any(py)?,
            snap.game_time_s.into_bound_py_any(py)?,
            required[0].into_bound_py_any(py)?,
            required[1].into_bound_py_any(py)?,
            required[2].into_bound_py_any(py)?,
            required[3].into_bound_py_any(py)?,
            required[4].into_bound_py_any(py)?,
            required[5].into_bound_py_any(py)?,
            required[6].into_bound_py_any(py)?,
            required[7].into_bound_py_any(py)?,
            required[8].into_bound_py_any(py)?,
            required[9].into_bound_py_any(py)?,
            required[10].into_bound_py_any(py)?,
            required[11].into_bound_py_any(py)?,
            required[12].into_bound_py_any(py)?,
            required[13].into_bound_py_any(py)?,
            required[14].into_bound_py_any(py)?,
            required[15].into_bound_py_any(py)?,
            required[16].into_bound_py_any(py)?,
            required[17].into_bound_py_any(py)?,
            required[18].into_bound_py_any(py)?,
            optional[0].into_bound_py_any(py)?,
            optional[1].into_bound_py_any(py)?,
            optional[2].into_bound_py_any(py)?,
            optional[3].into_bound_py_any(py)?,
        ],
    )
}

fn build_gold_ledger_py<'py>(
    py: Python<'py>,
    ledger: AssembledGoldLedger,
) -> PyResult<Bound<'py, PyTuple>> {
    let final_snap = match ledger.final_snapshot {
        Some(s) => ledger_snapshot_tuple(py, s)?.into_any(),
        None => py.None().into_bound(py),
    };
    let mut per_min = Vec::with_capacity(ledger.per_minute.len());
    for s in ledger.per_minute {
        per_min.push(ledger_snapshot_tuple(py, s)?);
    }
    PyTuple::new(py, [final_snap, PyList::new(py, per_min)?.into_any()])
}

fn build_fight_py<'py>(
    py: Python<'py>,
    intern: &mut StringInterner,
    f: AssembledFight,
) -> PyResult<Bound<'py, PyTuple>> {
    let mut players = Vec::with_capacity(10);
    for p in f.players {
        players.push(PyTuple::new(
            py,
            [
                p.player_id.into_bound_py_any(py)?,
                p.deaths.into_bound_py_any(py)?,
                p.buybacks.into_bound_py_any(py)?,
                p.damage_dealt.into_bound_py_any(py)?,
                p.damage_taken.into_bound_py_any(py)?,
                p.healing.into_bound_py_any(py)?,
                p.gold_delta.into_bound_py_any(py)?,
                p.xp_delta.into_bound_py_any(py)?,
                str_i64_dict(py, intern, p.ability_uses)?.into_any(),
                str_i64_dict(py, intern, p.item_uses)?.into_any(),
            ],
        )?);
    }
    PyTuple::new(
        py,
        [
            f.start_tick.into_bound_py_any(py)?,
            f.end_tick.into_bound_py_any(py)?,
            f.last_death_tick.into_bound_py_any(py)?,
            f.deaths.into_bound_py_any(py)?,
            f.first_death_tick.into_bound_py_any(py)?,
            f.radiant_kills.into_bound_py_any(py)?,
            f.dire_kills.into_bound_py_any(py)?,
            intern.intern_str(py, f.winner).into_bound_py_any(py)?,
            f.centroid_x.into_bound_py_any(py)?,
            f.centroid_y.into_bound_py_any(py)?,
            f.centroid_n.into_bound_py_any(py)?,
            PyList::new(py, players)?.into_any(),
        ],
    )
}

fn build_opendota_teamfight_py<'py>(
    py: Python<'py>,
    intern: &mut StringInterner,
    tf: AssembledOpenDotaTeamfight,
) -> PyResult<Bound<'py, PyTuple>> {
    let mut players = Vec::with_capacity(10);
    for p in tf.players {
        players.push(PyTuple::new(
            py,
            [
                nested_str_i64_dict(py, intern, p.deaths_pos)?.into_any(),
                str_i64_dict(py, intern, p.ability_uses)?.into_any(),
                PyDict::new(py).into_any(),
                str_i64_dict(py, intern, p.item_uses)?.into_any(),
                str_i64_dict(py, intern, p.killed)?.into_any(),
                p.deaths.into_bound_py_any(py)?,
                p.buybacks.into_bound_py_any(py)?,
                p.damage.into_bound_py_any(py)?,
                p.healing.into_bound_py_any(py)?,
                p.gold_delta.into_bound_py_any(py)?,
                p.xp_delta.into_bound_py_any(py)?,
                p.xp_start.into_bound_py_any(py)?,
                p.xp_end.into_bound_py_any(py)?,
            ],
        )?);
    }
    PyTuple::new(
        py,
        [
            tf.start.into_bound_py_any(py)?,
            tf.end.into_bound_py_any(py)?,
            tf.last_death.into_bound_py_any(py)?,
            tf.deaths.into_bound_py_any(py)?,
            PyList::new(py, players)?.into_any(),
        ],
    )
}

fn build_smoke_event_py<'py>(
    py: Python<'py>,
    intern: &mut StringInterner,
    ev: AssembledSmokeEvent,
) -> PyResult<Bound<'py, PyTuple>> {
    let smoked: Vec<Py<PyString>> = ev.smoked.iter().map(|s| intern.intern_str(py, s)).collect();
    let mut participants = Vec::with_capacity(ev.participants.len());
    for p in ev.participants {
        participants.push(PyTuple::new(
            py,
            [
                intern.intern_str(py, &p.hero_name).into_bound_py_any(py)?,
                p.player_id.into_bound_py_any(py)?,
                p.applied_tick.into_bound_py_any(py)?,
                p.removed_tick.into_bound_py_any(py)?,
                p.modifier_duration_s.into_bound_py_any(py)?,
                p.modifier_elapsed_duration_s.into_bound_py_any(py)?,
                p.applied_x.into_bound_py_any(py)?,
                p.applied_y.into_bound_py_any(py)?,
                p.removed_x.into_bound_py_any(py)?,
                p.removed_y.into_bound_py_any(py)?,
                p.applied_game_time_s.into_bound_py_any(py)?,
                p.removed_game_time_s.into_bound_py_any(py)?,
            ],
        )?);
    }
    PyTuple::new(
        py,
        [
            ev.tick.into_bound_py_any(py)?,
            intern.intern_str(py, &ev.activator).into_bound_py_any(py)?,
            ev.team.into_bound_py_any(py)?,
            PyList::new(py, smoked)?.into_any(),
            ev.x.into_bound_py_any(py)?,
            ev.y.into_bound_py_any(py)?,
            ev.activation_x.into_bound_py_any(py)?,
            ev.activation_y.into_bound_py_any(py)?,
            PyList::new(py, participants)?.into_any(),
            ev.activation_game_time_s.into_bound_py_any(py)?,
        ],
    )
}

#[allow(clippy::too_many_arguments)]
fn build_vision_modifier_py<'py>(
    py: Python<'py>,
    intern: &mut StringInterner,
    ev: AssembledVisionModifierEvent,
    sources: &[Bound<'py, PyAny>; 4],
    semantics: &[Bound<'py, PyAny>; 4],
    lifecycles: &[Bound<'py, PyAny>; 4],
    close_evidences: &[Bound<'py, PyAny>; 4],
    pairing_statuses: &[Bound<'py, PyAny>; 4],
    team_sources: &[Bound<'py, PyAny>; 3],
) -> PyResult<Bound<'py, PyTuple>> {
    let gaps: Vec<Py<PyString>> = ev
        .evidence_gaps
        .iter()
        .map(|g| intern.intern_str(py, g))
        .collect();
    let remove_source = match ev.remove_source {
        Some(s) => sources[s.as_index()].clone(),
        None => py.None().into_bound(py),
    };
    PyTuple::new(
        py,
        [
            ev.tick.into_bound_py_any(py)?,
            ev.end_tick.into_bound_py_any(py)?,
            intern
                .intern_str(py, &ev.modifier_name)
                .into_bound_py_any(py)?,
            intern
                .intern_str(py, &ev.target_name)
                .into_bound_py_any(py)?,
            intern
                .intern_str(py, &ev.caster_name)
                .into_bound_py_any(py)?,
            ev.caster_team.into_bound_py_any(py)?,
            semantics[ev.semantic.as_index()].clone(),
            lifecycles[ev.lifecycle_status.as_index()].clone(),
            close_evidences[ev.close_evidence.as_index()].clone(),
            pairing_statuses[ev.pairing_status.as_index()].clone(),
            ev.target_is_hero.into_bound_py_any(py)?,
            ev.caster_is_hero.into_bound_py_any(py)?,
            ev.caster_is_illusion.into_bound_py_any(py)?,
            ev.target_is_illusion.into_bound_py_any(py)?,
            ev.caster_is_hero_present.into_bound_py_any(py)?,
            ev.target_is_hero_present.into_bound_py_any(py)?,
            ev.caster_is_illusion_present.into_bound_py_any(py)?,
            ev.target_is_illusion_present.into_bound_py_any(py)?,
            ev.target_team.into_bound_py_any(py)?,
            team_sources[ev.caster_team_source.as_index()].clone(),
            team_sources[ev.target_team_source.as_index()].clone(),
            ev.add_attacker_team.into_bound_py_any(py)?,
            ev.add_target_team.into_bound_py_any(py)?,
            ev.remove_attacker_team.into_bound_py_any(py)?,
            ev.remove_target_team.into_bound_py_any(py)?,
            sources[ev.add_source.as_index()].clone(),
            remove_source,
            ev.add_game_time_s.into_bound_py_any(py)?,
            ev.remove_game_time_s.into_bound_py_any(py)?,
            ev.add_modifier_duration_s.into_bound_py_any(py)?,
            ev.remove_modifier_duration_s.into_bound_py_any(py)?,
            ev.add_modifier_elapsed_duration_s.into_bound_py_any(py)?,
            ev.remove_modifier_elapsed_duration_s
                .into_bound_py_any(py)?,
            ev.add_aura_modifier.into_bound_py_any(py)?,
            ev.remove_aura_modifier.into_bound_py_any(py)?,
            ev.remove_modifier_purged.into_bound_py_any(py)?,
            ev.remove_modifier_purged_duration_s.into_bound_py_any(py)?,
            intern
                .intern_str(py, &ev.remove_caster_name)
                .into_bound_py_any(py)?,
            ev.remove_caster_is_hero.into_bound_py_any(py)?,
            ev.remove_target_is_hero.into_bound_py_any(py)?,
            ev.remove_caster_is_illusion.into_bound_py_any(py)?,
            ev.remove_target_is_illusion.into_bound_py_any(py)?,
            PyList::new(py, gaps)?.into_any(),
        ],
    )
}

fn build_vision_issue_py<'py>(
    py: Python<'py>,
    intern: &mut StringInterner,
    issue: AssembledVisionModifierPairingIssue,
    sources: &[Bound<'py, PyAny>; 4],
) -> PyResult<Bound<'py, PyTuple>> {
    PyTuple::new(
        py,
        [
            issue.tick.into_bound_py_any(py)?,
            intern.intern_str(py, issue.reason).into_bound_py_any(py)?,
            intern
                .intern_str(py, &issue.modifier_name)
                .into_bound_py_any(py)?,
            intern
                .intern_str(py, &issue.caster_name)
                .into_bound_py_any(py)?,
            intern
                .intern_str(py, &issue.target_name)
                .into_bound_py_any(py)?,
            sources[issue.source.as_index()].clone(),
            PyList::new(py, issue.candidate_add_ticks)?.into_any(),
            issue.game_time_s.into_bound_py_any(py)?,
            issue.modifier_duration_s.into_bound_py_any(py)?,
            issue.modifier_elapsed_duration_s.into_bound_py_any(py)?,
            issue.attacker_team.into_bound_py_any(py)?,
            issue.target_team.into_bound_py_any(py)?,
            issue.caster_is_hero.into_bound_py_any(py)?,
            issue.target_is_hero.into_bound_py_any(py)?,
            issue.caster_is_illusion.into_bound_py_any(py)?,
            issue.target_is_illusion.into_bound_py_any(py)?,
            issue.aura_modifier.into_bound_py_any(py)?,
            issue.modifier_purged.into_bound_py_any(py)?,
            issue.modifier_purged_duration_s.into_bound_py_any(py)?,
        ],
    )
}

fn build_player_dict<'py>(
    py: Python<'py>,
    intern: &mut StringInterner,
    pp: AssembledPlayer,
) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("player_id", pp.player_id)?;
    d.set_item("hero_name", intern.intern_str(py, &pp.hero_name))?;
    d.set_item("team", pp.team)?;
    d.set_item("times", PyList::new(py, pp.times)?)?;
    d.set_item("gold_t", PyList::new(py, pp.gold_t)?)?;
    d.set_item(
        "total_earned_gold_t",
        PyList::new(py, pp.total_earned_gold_t)?,
    )?;
    d.set_item("net_worth_t", PyList::new(py, pp.net_worth_t)?)?;
    d.set_item("lh_t", PyList::new(py, pp.lh_t)?)?;
    d.set_item("dn_t", PyList::new(py, pp.dn_t)?)?;
    d.set_item("xp_t", PyList::new(py, pp.xp_t)?)?;
    d.set_item("total_earned_xp_t", PyList::new(py, pp.total_earned_xp_t)?)?;
    d.set_item("hp_t", PyList::new(py, pp.hp_t)?)?;
    d.set_item("max_hp_t", PyList::new(py, pp.max_hp_t)?)?;
    d.set_item("mana_t", PyList::new(py, pp.mana_t)?)?;
    d.set_item("max_mana_t", PyList::new(py, pp.max_mana_t)?)?;
    d.set_item("times_min", PyList::new(py, pp.times_min)?)?;
    d.set_item("game_times_min", PyList::new(py, pp.game_times_min)?)?;
    d.set_item("gold_t_min", PyList::new(py, pp.gold_t_min)?)?;
    d.set_item(
        "total_earned_gold_t_min",
        PyList::new(py, pp.total_earned_gold_t_min)?,
    )?;
    d.set_item(
        "total_earned_xp_t_min",
        PyList::new(py, pp.total_earned_xp_t_min)?,
    )?;
    d.set_item("net_worth_t_min", PyList::new(py, pp.net_worth_t_min)?)?;
    d.set_item("lh_t_min", PyList::new(py, pp.lh_t_min)?)?;
    d.set_item("dn_t_min", PyList::new(py, pp.dn_t_min)?)?;
    d.set_item("xp_t_min", PyList::new(py, pp.xp_t_min)?)?;
    d.set_item(
        "tower_damage_t_min",
        PyList::new(py, pp.tower_damage_t_min)?,
    )?;
    d.set_item(
        "camps_stacked_t_min",
        PyList::new(py, pp.camps_stacked_t_min)?,
    )?;
    d.set_item(
        "total_hero_damage_t_min",
        PyList::new(py, pp.total_hero_damage_t_min)?,
    )?;
    d.set_item(
        "total_hero_healing_t_min",
        PyList::new(py, pp.total_hero_healing_t_min)?,
    )?;
    d.set_item(
        "total_deaths_t_min",
        PyList::new(py, pp.total_deaths_t_min)?,
    )?;
    d.set_item("total_stuns_t_min", PyList::new(py, pp.total_stuns_t_min)?)?;
    d.set_item("position_log", PyList::new(py, pp.position_log)?)?;

    let mut ability_snaps = Vec::with_capacity(pp.ability_snapshots.len());
    for (tick, levels) in pp.ability_snapshots {
        let lvl_dict = PyDict::new(py);
        for (name, lvl) in levels {
            let key = intern.intern_arc(py, &name);
            lvl_dict.set_item(key, lvl)?;
        }
        ability_snaps.push((tick, lvl_dict));
    }
    d.set_item("_ability_snapshots", PyList::new(py, ability_snaps)?)?;

    let final_items = PyDict::new(py);
    for (slot, name) in pp.final_items {
        let val = intern.intern_arc(py, &name);
        final_items.set_item(slot, val)?;
    }
    d.set_item("final_items", final_items)?;
    d.set_item("level", pp.level)?;

    d.set_item("obs_log_indices", PyList::new(py, pp.obs_log_indices)?)?;
    d.set_item("sen_log_indices", PyList::new(py, pp.sen_log_indices)?)?;
    let mut obs_left = Vec::with_capacity(pp.obs_left_log.len());
    for entry in pp.obs_left_log {
        obs_left.push(ward_left_dict(py, intern, entry)?);
    }
    d.set_item("obs_left_log", PyList::new(py, obs_left)?)?;
    let mut sen_left = Vec::with_capacity(pp.sen_left_log.len());
    for entry in pp.sen_left_log {
        sen_left.push(ward_left_dict(py, intern, entry)?);
    }
    d.set_item("sen_left_log", PyList::new(py, sen_left)?)?;
    d.set_item("obs", nested_str_i64_dict(py, intern, pp.obs)?)?;
    d.set_item("sen", nested_str_i64_dict(py, intern, pp.sen)?)?;

    d.set_item("damage", str_i64_dict(py, intern, pp.damage)?)?;
    d.set_item("damage_taken", str_i64_dict(py, intern, pp.damage_taken)?)?;
    d.set_item(
        "damage_by_type",
        str_i64_dict(py, intern, pp.damage_by_type)?,
    )?;
    d.set_item(
        "damage_taken_by_type",
        str_i64_dict(py, intern, pp.damage_taken_by_type)?,
    )?;
    d.set_item(
        "damage_inflictor",
        str_i64_dict(py, intern, pp.damage_inflictor)?,
    )?;
    d.set_item(
        "damage_inflictor_received",
        str_i64_dict(py, intern, pp.damage_inflictor_received)?,
    )?;
    d.set_item(
        "damage_targets",
        nested_str_i64_dict(py, intern, pp.damage_targets)?,
    )?;
    d.set_item(
        "ability_targets",
        nested_str_i64_dict(py, intern, pp.ability_targets)?,
    )?;
    d.set_item("hero_hits", str_i64_dict(py, intern, pp.hero_hits)?)?;
    match pp.max_hero_hit {
        Some(hit) => d.set_item("max_hero_hit", max_hero_hit_dict(py, intern, hit)?)?,
        None => d.set_item("max_hero_hit", py.None())?,
    }
    d.set_item("healing", str_i64_dict(py, intern, pp.healing)?)?;
    d.set_item("ability_uses", str_i64_dict(py, intern, pp.ability_uses)?)?;
    d.set_item("item_uses", str_i64_dict(py, intern, pp.item_uses)?)?;
    d.set_item("gold_reasons", str_i64_dict(py, intern, pp.gold_reasons)?)?;
    d.set_item("xp_reasons", str_i64_dict(py, intern, pp.xp_reasons)?)?;
    d.set_item("multi_kills", str_i64_dict(py, intern, pp.multi_kills)?)?;
    d.set_item("kill_streaks", str_i64_dict(py, intern, pp.kill_streaks)?)?;
    d.set_item("killed_by", str_i64_dict(py, intern, pp.killed_by)?)?;

    type BuybackEventRow = (u32, usize, i128, i64, bool, Option<i128>, Option<i128>);
    let buybacks: Vec<BuybackEventRow> = pp
        .buybacks
        .into_iter()
        .map(|b: AssembledBuybackEvent| {
            (
                b.tick,
                b.player_slot,
                b.cost,
                b.net_worth,
                b.cost_exact,
                b.reliable_gold,
                b.unreliable_gold,
            )
        })
        .collect();
    d.set_item("buybacks", PyList::new(py, buybacks)?)?;

    let mut assists = Vec::with_capacity(pp.assists_log.len());
    for a in pp.assists_log {
        let AssembledAssistLogEntry {
            tick,
            victim,
            game_time_s,
            ambiguous,
        } = a;
        assists.push((tick, intern.intern_str(py, &victim), game_time_s, ambiguous));
    }
    d.set_item("assists_log", PyList::new(py, assists)?)?;

    d.set_item("lane_pos", lane_pos_dict(py, intern, pp.lane_pos)?)?;
    d.set_item("stuns_dealt", pp.stuns_dealt)?;
    d.set_item("kills", pp.kills)?;
    d.set_item("deaths", pp.deaths)?;
    d.set_item("assists", pp.assists)?;
    d.set_item("lane", pp.lane)?;
    d.set_item("lane_role", pp.lane_role)?;
    d.set_item("is_roaming", pp.is_roaming)?;
    d.set_item("lane_last_hits", pp.lane_last_hits)?;
    d.set_item("lane_denies", pp.lane_denies)?;
    d.set_item("lane_total_gold", pp.lane_total_gold)?;
    d.set_item("lane_total_xp", pp.lane_total_xp)?;
    d.set_item("lane_efficiency_pct", pp.lane_efficiency_pct)?;
    d.set_item("lane_gold_adv", pp.lane_gold_adv)?;
    d.set_item("lane_xp_adv", pp.lane_xp_adv)?;
    d.set_item("net_worth", pp.net_worth)?;
    d.set_item("gold", pp.gold)?;
    d.set_item("gold_spent", pp.gold_spent)?;
    match pp.gold_ledger {
        Some(ledger) => d.set_item("gold_ledger", build_gold_ledger_py(py, ledger)?)?,
        None => d.set_item("gold_ledger", py.None())?,
    }
    d.set_item("last_hits", pp.last_hits)?;
    d.set_item("denies", pp.denies)?;
    d.set_item("camps_stacked", pp.camps_stacked)?;
    d.set_item("creeps_stacked", pp.creeps_stacked)?;
    d.set_item("obs_placed", pp.obs_placed)?;
    d.set_item("sen_placed", pp.sen_placed)?;
    d.set_item("rune_pickups", pp.rune_pickups)?;
    d.set_item("tower_kills", pp.tower_kills)?;
    d.set_item("buyback_count", pp.buyback_count)?;
    d.set_item("is_radiant", pp.is_radiant)?;
    d.set_item("win", pp.win)?;
    d.set_item("hero_damage", pp.hero_damage)?;
    d.set_item("tower_damage", pp.tower_damage)?;
    d.set_item("hero_healing", pp.hero_healing)?;
    d.set_item("killed", str_i64_dict(py, intern, pp.killed)?)?;
    d.set_item("ancient_kills", pp.kill_categories.ancient_kills)?;
    d.set_item("neutral_kills", pp.kill_categories.neutral_kills)?;
    d.set_item("lane_kills", pp.kill_categories.lane_kills)?;
    d.set_item("courier_kills", pp.kill_categories.courier_kills)?;
    d.set_item("observer_kills", pp.kill_categories.observer_kills)?;
    d.set_item("sentry_kills", pp.kill_categories.sentry_kills)?;
    d.set_item("roshan_kills", pp.kill_categories.roshan_kills)?;
    d.set_item("life_state_dead", pp.life_state_dead)?;
    d.set_item("firstblood_claimed", pp.firstblood_claimed)?;
    d.set_item(
        "raw_teamfight_participation",
        pp.raw_teamfight_participation,
    )?;
    d.set_item("purchase", str_i64_dict(py, intern, pp.purchase)?)?;
    d.set_item("purchase_time", str_i64_dict(py, intern, pp.purchase_time)?)?;
    d.set_item(
        "first_purchase_time",
        str_i64_dict(py, intern, pp.first_purchase_time)?,
    )?;
    d.set_item("purchase_tpscroll", pp.purchase_tpscroll)?;
    d.set_item("purchase_ward_observer", pp.purchase_ward_observer)?;
    d.set_item("purchase_ward_sentry", pp.purchase_ward_sentry)?;
    d.set_item("observer_uses", pp.observer_uses)?;
    d.set_item("sentry_uses", pp.sentry_uses)?;
    d.set_item("observers_placed", pp.observers_placed)?;
    Ok(d)
}

fn tuple_to_array<'py, const N: usize>(
    tuple: &Bound<'py, PyTuple>,
    label: &str,
) -> PyResult<[Bound<'py, PyAny>; N]> {
    validate_enum_tuple(tuple, N, label)?;
    let mut items = Vec::with_capacity(N);
    for i in 0..N {
        items.push(tuple.get_item(i)?);
    }
    Ok(items
        .try_into()
        .unwrap_or_else(|_| unreachable!("validated length {N}")))
}

/// Draining assembled-match container produced by `parse_assembled_match`.
#[pyclass]
pub(crate) struct NativeAssembledMatch {
    header: Option<HeaderData>,
    assembled: Option<AssembledMatch>,
    state_index: Option<StateIndex>,
    intern: StringInterner,
}

impl NativeAssembledMatch {
    fn assembled_mut(&mut self) -> PyResult<&mut AssembledMatch> {
        self.assembled
            .as_mut()
            .ok_or_else(|| PyRuntimeError::new_err("native assembled match already drained"))
    }
}

#[pymethods]
impl NativeAssembledMatch {
    fn take_header<'py>(&mut self, py: Python<'py>) -> Option<Header<'py>> {
        self.header.take().map(|h| h.into_py(py))
    }

    fn take_state_index(&mut self) -> Option<NativeStateIndex> {
        self.state_index.take().map(NativeStateIndex::new)
    }

    /// Materialize all `CombatLogEntry` objects directly via `object.__new__`
    /// and `dict.copy()` (no intermediate 40-tuples or Python `__init__` calls),
    /// and populate per-player log lists referencing the exact same objects.
    fn take_combat_log<'py>(
        &mut self,
        py: Python<'py>,
        entry_cls: &Bound<'py, PyAny>,
        log_types: &Bound<'py, PyTuple>,
        sources: &Bound<'py, PyTuple>,
    ) -> PyResult<(Bound<'py, PyList>, Vec<PlayerCombatLogLists<'py>>)> {
        let log_type_arr: [Bound<'py, PyAny>; 16] = tuple_to_array(log_types, "CombatLogType")?;
        let source_arr: [Bound<'py, PyAny>; 4] = tuple_to_array(sources, "CombatLogSource")?;

        let (raw_entries, player_indices) = {
            let assembled = self.assembled_mut()?;
            let entries = std::mem::take(&mut assembled.combat_log);
            type PlayerIndexQuad = (Vec<usize>, Vec<usize>, Vec<usize>, Vec<usize>);
            let idx: [PlayerIndexQuad; 10] = std::array::from_fn(|i| {
                let pp = &mut assembled.players[i];
                (
                    std::mem::take(&mut pp.kills_log_indices),
                    std::mem::take(&mut pp.purchase_log_indices),
                    std::mem::take(&mut pp.runes_log_indices),
                    std::mem::take(&mut pp.buyback_log_indices),
                )
            });
            (entries, idx)
        };

        let object_new = py
            .import("builtins")?
            .getattr("object")?
            .getattr("__new__")?;
        let keys = CombatEntryFieldKeys::new(py);
        let empty_str = self.intern.intern_str(py, "").into_bound(py);
        let template = keys.build_template(
            py,
            &empty_str,
            &source_arr[CombatLogSource::S2Direct.as_index()],
        )?;
        let py_true = PyBool::new(py, true);
        let py_false = PyBool::new(py, false);
        let py_none = py.None();
        let zero_f32_bits = 0.0_f32.to_bits();

        let mut last_tick: Option<(u32, Bound<'py, PyAny>)> = None;
        let mut last_gt: Option<(i64, Bound<'py, PyAny>)> = None;

        let mut constructed: Vec<Bound<'py, PyAny>> = Vec::with_capacity(raw_entries.len());

        for entry in raw_entries {
            let obj = object_new.call1((entry_cls,))?;
            let d = template.copy()?;

            let tick_obj = match &last_tick {
                Some((prev, cached)) if *prev == entry.tick => cached.clone(),
                _ => {
                    let obj = entry.tick.into_bound_py_any(py)?;
                    last_tick = Some((entry.tick, obj.clone()));
                    obj
                }
            };
            d.set_item(&keys.tick, tick_obj)?;
            d.set_item(&keys.log_type, &log_type_arr[entry.log_type.as_index()])?;

            if !entry.attacker_name.is_empty() {
                d.set_item(
                    &keys.attacker_name,
                    self.intern.intern_arc(py, &entry.attacker_name),
                )?;
            }
            if !entry.damage_source_name.is_empty() {
                d.set_item(
                    &keys.damage_source_name,
                    self.intern.intern_arc(py, &entry.damage_source_name),
                )?;
            }
            if !entry.target_name.is_empty() {
                d.set_item(
                    &keys.target_name,
                    self.intern.intern_arc(py, &entry.target_name),
                )?;
            }
            if !entry.inflictor_name.is_empty() {
                d.set_item(
                    &keys.inflictor_name,
                    self.intern.intern_arc(py, &entry.inflictor_name),
                )?;
            }
            if entry.value != 0 {
                d.set_item(&keys.value, entry.value)?;
            }
            if !entry.attacker_is_hero {
                d.set_item(&keys.attacker_is_hero, py_false)?;
            }
            if !entry.target_is_hero {
                d.set_item(&keys.target_is_hero, py_false)?;
            }
            if entry.attacker_is_illusion {
                d.set_item(&keys.attacker_is_illusion, py_true)?;
            }
            if entry.target_is_illusion {
                d.set_item(&keys.target_is_illusion, py_true)?;
            }
            if entry.ability_level != 0 {
                d.set_item(&keys.ability_level, entry.ability_level)?;
            }
            if entry.gold_reason != 0 {
                d.set_item(&keys.gold_reason, entry.gold_reason)?;
            }
            if entry.xp_reason != 0 {
                d.set_item(&keys.xp_reason, entry.xp_reason)?;
            }
            if !entry.value_name.is_empty() {
                d.set_item(
                    &keys.value_name,
                    self.intern.intern_arc(py, &entry.value_name),
                )?;
            }
            if !entry.damage_type.is_empty() {
                d.set_item(
                    &keys.damage_type,
                    self.intern.intern_str(py, entry.damage_type),
                )?;
            }
            if entry.stun_duration.to_bits() != zero_f32_bits {
                d.set_item(&keys.stun_duration, entry.stun_duration)?;
            }
            if entry.neutral_camp_type != 0 {
                d.set_item(&keys.neutral_camp_type, entry.neutral_camp_type)?;
            }
            if entry.neutral_camp_team != 0 {
                d.set_item(&keys.neutral_camp_team, entry.neutral_camp_team)?;
            }
            if let Some(v) = entry.location_x {
                d.set_item(&keys.location_x, v)?;
            }
            if let Some(v) = entry.location_y {
                d.set_item(&keys.location_y, v)?;
            }
            if let Some(v) = entry.timestamp_s {
                d.set_item(&keys.timestamp_s, v)?;
            }
            if let Some(v) = entry.game_time_s {
                let gt_obj = match &last_gt {
                    Some((prev, cached)) if *prev == v => cached.clone(),
                    _ => {
                        let obj = v.into_bound_py_any(py)?;
                        last_gt = Some((v, obj.clone()));
                        obj
                    }
                };
                d.set_item(&keys.game_time_s, gt_obj)?;
            }
            if entry.will_reincarnate {
                d.set_item(&keys.will_reincarnate, py_true)?;
            }
            match entry.visible_radiant {
                Some(true) => {}
                Some(false) => d.set_item(&keys.visible_radiant, py_false)?,
                None => d.set_item(&keys.visible_radiant, &py_none)?,
            }
            match entry.visible_dire {
                Some(true) => {}
                Some(false) => d.set_item(&keys.visible_dire, py_false)?,
                None => d.set_item(&keys.visible_dire, &py_none)?,
            }
            if let Some(v) = entry.modifier_duration_s {
                d.set_item(&keys.modifier_duration_s, v)?;
            }
            if let Some(v) = entry.modifier_elapsed_duration_s {
                d.set_item(&keys.modifier_elapsed_duration_s, v)?;
            }
            if let Some(v) = entry.attacker_team {
                d.set_item(&keys.attacker_team, v)?;
            }
            if let Some(v) = entry.target_team {
                d.set_item(&keys.target_team, v)?;
            }
            if entry.source != CombatLogSource::S2Direct {
                d.set_item(&keys.source, &source_arr[entry.source.as_index()])?;
            }
            if let Some(v) = entry.aura_modifier {
                d.set_item(&keys.aura_modifier, if v { py_true } else { py_false })?;
            }
            if let Some(v) = entry.modifier_purged {
                d.set_item(&keys.modifier_purged, if v { py_true } else { py_false })?;
            }
            if let Some(v) = entry.modifier_purged_duration_s {
                d.set_item(&keys.modifier_purged_duration_s, v)?;
            }
            if let Some(v) = entry.rune_type {
                d.set_item(&keys.rune_type, v)?;
            }
            if !entry.attacker_is_hero_present {
                d.set_item(&keys.attacker_is_hero_present, py_false)?;
            }
            if !entry.target_is_hero_present {
                d.set_item(&keys.target_is_hero_present, py_false)?;
            }
            if !entry.attacker_is_illusion_present {
                d.set_item(&keys.attacker_is_illusion_present, py_false)?;
            }
            if !entry.target_is_illusion_present {
                d.set_item(&keys.target_is_illusion_present, py_false)?;
            }
            if !entry.assist_players.is_empty() {
                d.set_item(
                    &keys.assist_players,
                    PyTuple::new(py, &entry.assist_players)?,
                )?;
            }

            obj.setattr(&keys.dict_attr, d)?;
            constructed.push(obj);
        }

        let mut player_lists: Vec<PlayerCombatLogLists<'py>> = Vec::with_capacity(10);
        for (kills, purchases, runes, buybacks) in player_indices {
            let map_indices = |indices: Vec<usize>| -> PyResult<Bound<'py, PyList>> {
                let items: Vec<&Bound<'py, PyAny>> =
                    indices.into_iter().map(|i| &constructed[i]).collect();
                PyList::new(py, items)
            };
            player_lists.push((
                map_indices(kills)?,
                map_indices(purchases)?,
                map_indices(runes)?,
                map_indices(buybacks)?,
            ));
        }

        let all_list = PyList::new(py, constructed)?;
        Ok((all_list, player_lists))
    }

    /// Materialize `HeroVisibilityEvent` and `EntityVisibilityEvent` directly.
    fn take_visibility<'py>(
        &mut self,
        py: Python<'py>,
        hero_cls: &Bound<'py, PyAny>,
        entity_cls: &Bound<'py, PyAny>,
        vis_states: &Bound<'py, PyTuple>,
    ) -> PyResult<(Bound<'py, PyList>, Bound<'py, PyList>)> {
        let states: [Bound<'py, PyAny>; 3] = tuple_to_array(vis_states, "VisibilityState")?;
        let (hero_raw, entity_raw) = {
            let assembled = self.assembled_mut()?;
            (
                std::mem::take(&mut assembled.hero_visibility_events),
                std::mem::take(&mut assembled.entity_visibility_events),
            )
        };

        let mut hero_events = Vec::with_capacity(hero_raw.len());
        for ev in hero_raw {
            let hero_name = self.intern.intern_arc(py, &ev.hero_name);
            let obj = hero_cls.call1((
                ev.tick,
                ev.player_id,
                hero_name,
                ev.entity_index,
                ev.entity_serial,
                &states[ev.radiant_state.as_index()],
                &states[ev.dire_state.as_index()],
            ))?;
            hero_events.push(obj);
        }

        let mut entity_events = Vec::with_capacity(entity_raw.len());
        for ev in entity_raw {
            let class_name = self.intern.intern_arc(py, &ev.class_name);
            let npc_name = self.intern.intern_arc(py, &ev.npc_name);
            let obj = entity_cls.call1((
                ev.tick,
                ev.entity_index,
                ev.entity_serial,
                class_name,
                npc_name,
                ev.team,
                ev.active,
                &states[ev.radiant_state.as_index()],
                &states[ev.dire_state.as_index()],
            ))?;
            entity_events.push(obj);
        }

        Ok((
            PyList::new(py, hero_events)?,
            PyList::new(py, entity_events)?,
        ))
    }

    /// Drain the assembled match body (10 players + match-level tables/scalars)
    /// and release the Rust `AssembledMatch`.
    #[allow(clippy::too_many_arguments)]
    fn take_body<'py>(
        &mut self,
        py: Python<'py>,
        sources: &Bound<'py, PyTuple>,
        vision_semantics: &Bound<'py, PyTuple>,
        vision_lifecycles: &Bound<'py, PyTuple>,
        vision_close_evidences: &Bound<'py, PyTuple>,
        vision_pairing_statuses: &Bound<'py, PyTuple>,
        vision_team_sources: &Bound<'py, PyTuple>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let source_arr: [Bound<'py, PyAny>; 4] = tuple_to_array(sources, "CombatLogSource")?;
        let semantics: [Bound<'py, PyAny>; 4] =
            tuple_to_array(vision_semantics, "VisionModifierSemantic")?;
        let lifecycles: [Bound<'py, PyAny>; 4] =
            tuple_to_array(vision_lifecycles, "VisionModifierLifecycleStatus")?;
        let close_evidences: [Bound<'py, PyAny>; 4] =
            tuple_to_array(vision_close_evidences, "VisionModifierCloseEvidence")?;
        let pairing_statuses: [Bound<'py, PyAny>; 4] =
            tuple_to_array(vision_pairing_statuses, "VisionModifierPairingStatus")?;
        let team_sources: [Bound<'py, PyAny>; 3] =
            tuple_to_array(vision_team_sources, "VisionModifierTeamSource")?;

        let assembled = self
            .assembled
            .take()
            .ok_or_else(|| PyRuntimeError::new_err("native assembled match already drained"))?;

        let out = PyDict::new(py);
        out.set_item("radiant_win", assembled.radiant_win)?;
        out.set_item("first_blood_time", assembled.first_blood_time)?;
        out.set_item("radiant_score", assembled.radiant_score)?;
        out.set_item("dire_score", assembled.dire_score)?;
        out.set_item("tower_status_radiant", assembled.tower_status_radiant)?;
        out.set_item("tower_status_dire", assembled.tower_status_dire)?;
        out.set_item("barracks_status_radiant", assembled.barracks_status_radiant)?;
        out.set_item("barracks_status_dire", assembled.barracks_status_dire)?;
        out.set_item("game_times_min", PyList::new(py, assembled.game_times_min)?)?;
        out.set_item(
            "radiant_gold_adv",
            PyList::new(py, assembled.radiant_gold_adv)?,
        )?;
        out.set_item("radiant_xp_adv", PyList::new(py, assembled.radiant_xp_adv)?)?;

        let mut players_py = Vec::with_capacity(10);
        for pp in assembled.players {
            players_py.push(build_player_dict(py, &mut self.intern, pp)?);
        }
        out.set_item("players", PyList::new(py, players_py)?)?;

        let mut objectives_py = Vec::with_capacity(assembled.objectives.len());
        for obj in assembled.objectives {
            objectives_py.push(objective_dict(py, &mut self.intern, obj)?);
        }
        out.set_item("objectives", PyList::new(py, objectives_py)?)?;

        let obj_raw = assembled.objectives_raw;
        out.set_item(
            "towers",
            obj_raw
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
                .collect::<Vec<_>>(),
        )?;
        out.set_item(
            "barracks",
            obj_raw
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
                .collect::<Vec<_>>(),
        )?;
        out.set_item(
            "roshans",
            obj_raw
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
                .collect::<Vec<_>>(),
        )?;
        out.set_item(
            "tormentors",
            obj_raw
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
                .collect::<Vec<_>>(),
        )?;
        out.set_item(
            "aegis_events",
            obj_raw
                .aegis_events
                .into_iter()
                .map(|e| (e.tick, e.player_id, e.event_type))
                .collect::<Vec<_>>(),
        )?;
        out.set_item(
            "shrines",
            obj_raw
                .shrine_kills
                .into_iter()
                .map(|e| (e.tick, e.team))
                .collect::<Vec<_>>(),
        )?;
        out.set_item(
            "banner_plants",
            obj_raw
                .banner_plants
                .into_iter()
                .map(|e| (e.tick, e.team, e.player_id, e.x, e.y))
                .collect::<Vec<_>>(),
        )?;
        out.set_item(
            "courier_deaths",
            obj_raw
                .courier_deaths
                .into_iter()
                .map(|e| (e.tick, e.killer, e.killer_source))
                .collect::<Vec<_>>(),
        )?;

        out.set_item(
            "wards",
            assembled
                .wards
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
                .collect::<Vec<_>>(),
        )?;
        out.set_item(
            "runes",
            assembled
                .runes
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
                .collect::<Vec<_>>(),
        )?;
        out.set_item(
            "chat",
            assembled
                .chat
                .into_iter()
                .map(|m| (m.tick, m.player_slot, m.channel, m.text))
                .collect::<Vec<_>>(),
        )?;
        out.set_item(
            "courier_snapshots",
            assembled
                .courier_snapshots
                .into_iter()
                .map(|s| (s.tick, s.team, s.state, s.flying, s.x, s.y))
                .collect::<Vec<_>>(),
        )?;
        out.set_item(
            "draft",
            assembled
                .draft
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
                .collect::<Vec<_>>(),
        )?;
        out.set_item(
            "neutral_items",
            assembled
                .neutral_items
                .into_iter()
                .map(|e| (e.tick, PyBytes::new(py, &e.message.payload)))
                .collect::<Vec<_>>(),
        )?;
        out.set_item(
            "neutral_creeps",
            assembled
                .neutral_creeps
                .into_iter()
                .map(|c: AssembledNeutralCreep| {
                    (
                        c.camp_id,
                        c.spawned_tick,
                        c.died_tick,
                        c.killer_name,
                        c.killer_player_id,
                    )
                })
                .collect::<Vec<_>>(),
        )?;
        out.set_item(
            "camp_stacks",
            assembled
                .camp_stacks
                .into_iter()
                .map(|s: AssembledCampStack| {
                    (
                        s.tick,
                        s.camp_id,
                        s.camp_type,
                        s.creeps_before,
                        s.waves_alive,
                        s.player_id,
                        s.player_exact,
                    )
                })
                .collect::<Vec<_>>(),
        )?;

        let mut smoke_py = Vec::with_capacity(assembled.smoke_events.len());
        for ev in assembled.smoke_events {
            smoke_py.push(build_smoke_event_py(py, &mut self.intern, ev)?);
        }
        out.set_item("smoke_events", PyList::new(py, smoke_py)?)?;

        let mut vision_py = Vec::with_capacity(assembled.vision_modifiers.len());
        for ev in assembled.vision_modifiers {
            vision_py.push(build_vision_modifier_py(
                py,
                &mut self.intern,
                ev,
                &source_arr,
                &semantics,
                &lifecycles,
                &close_evidences,
                &pairing_statuses,
                &team_sources,
            )?);
        }
        out.set_item("vision_modifiers", PyList::new(py, vision_py)?)?;

        let mut issues_py = Vec::with_capacity(assembled.vision_modifier_pairing_issues.len());
        for issue in assembled.vision_modifier_pairing_issues {
            issues_py.push(build_vision_issue_py(
                py,
                &mut self.intern,
                issue,
                &source_arr,
            )?);
        }
        out.set_item(
            "vision_modifier_pairing_issues",
            PyList::new(py, issues_py)?,
        )?;

        let mut fights_py = Vec::with_capacity(assembled.fights.len());
        for f in assembled.fights {
            fights_py.push(build_fight_py(py, &mut self.intern, f)?);
        }
        out.set_item("fights", PyList::new(py, fights_py)?)?;

        let mut tf_py = Vec::with_capacity(assembled.opendota_teamfights.len());
        for tf in assembled.opendota_teamfights {
            tf_py.push(build_opendota_teamfight_py(py, &mut self.intern, tf)?);
        }
        out.set_item("opendota_teamfights", PyList::new(py, tf_py)?)?;
        self.intern = StringInterner::default();

        Ok(out)
    }
}

/// Parses and runs the full post-parse assembly pipeline in Rust inside `py.detach()`.
#[pyfunction]
#[pyo3(signature = (path, hero_catalog, camp_centres, ancients, state_layers = None, movement_hz = None, estimate_tracking = false, capture_vitals = false))]
#[allow(clippy::too_many_arguments)] // Preserve the positional Python extension API.
fn parse_assembled_match(
    py: Python<'_>,
    path: PathBuf,
    hero_catalog: Vec<(i32, String)>,
    camp_centres: Vec<(i64, f64, f64)>,
    ancients: Vec<String>,
    state_layers: Option<Vec<String>>,
    movement_hz: Option<u8>,
    estimate_tracking: bool,
    capture_vitals: bool,
) -> PyResult<NativeAssembledMatch> {
    let mut state_config = match state_layers {
        Some(names) => Some(
            StateConfig::try_from_layer_names(names)
                .map_err(|err| PyValueError::new_err(err.to_string()))?,
        ),
        None => None,
    };
    if capture_vitals {
        let config =
            state_config.ok_or_else(|| PyValueError::new_err("capture_vitals requires heroes"))?;
        state_config = Some(
            config
                .with_vitals()
                .map_err(|err| PyValueError::new_err(err.to_string()))?,
        );
    }
    if estimate_tracking {
        let config = state_config
            .ok_or_else(|| PyValueError::new_err("estimate_tracking requires projectiles"))?;
        state_config = Some(
            config
                .with_tracking_estimates()
                .map_err(|err| PyValueError::new_err(err.to_string()))?,
        );
    }
    if let Some(hz) = movement_hz {
        let config = state_config
            .ok_or_else(|| PyValueError::new_err("movement_hz requires state layers"))?;
        state_config = Some(
            config
                .with_movement(hz)
                .map_err(|err| PyValueError::new_err(err.to_string()))?,
        );
    }
    py.detach(|| {
        let mut collectors =
            EntityCollectors::new(hero_catalog, 150).with_neutral_camps(camp_centres.clone());
        if let Some(config) = state_config {
            collectors = collectors.with_state(config);
        }
        let mut replay =
            parse_replay_file(&path, &mut collectors).map_err(|err| io_err_to_py(err, path))?;
        if let Some(ReplayError::Clock(error)) = replay.parse_error {
            return Err(clock_error(error));
        }
        let records = collectors.finish_for_match(&replay);
        let roster = collect_roster_owned(&replay);
        let header = HeaderData::from_replay(&mut replay, roster);
        let ancients_set: HashSet<String> = ancients.into_iter().collect();
        let mut assembled = assemble_match_with_state(
            &mut replay,
            records,
            &camp_centres,
            &ancients_set,
            state_config,
        );
        let state_index = assembled.state_index.take();
        Ok(NativeAssembledMatch {
            header: Some(header),
            assembled: Some(assembled),
            state_index,
            intern: StringInterner::default(),
        })
    })
}

pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<NativeAssembledMatch>()?;
    module.add_function(wrap_pyfunction!(parse_assembled_match, module)?)?;
    Ok(())
}
