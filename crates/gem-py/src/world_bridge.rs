//! PyO3 bridge exposing `gem_core::world::StateIndex` for lazy `match.at()` queries.
mod projectiles;

use gem_core::collectors::{ActiveModifier, CooldownKind, HeroTimer, InventoryItem, Teleport};
use gem_core::world::{HeroState, StateIndex, StateQueryError, WorldState};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyList, PyTuple};

use crate::match_bridge::validate_enum_tuple;

fn query_error_to_py(err: StateQueryError) -> PyErr {
    PyValueError::new_err(err.to_string())
}

fn items_to_py(py: Python<'_>, inventory: Vec<InventoryItem>) -> PyResult<Bound<'_, PyList>> {
    let items = PyList::empty(py);
    for item in inventory {
        items.append((
            item.slot,
            item.handle,
            item.name.as_deref(),
            item.charges,
            item.secondary_charges,
        ))?;
    }
    Ok(items)
}

fn modifiers_to_py(
    py: Python<'_>,
    modifiers: Option<Vec<ActiveModifier>>,
) -> PyResult<Option<Bound<'_, PyList>>> {
    let Some(modifiers) = modifiers else {
        return Ok(None);
    };
    let rows = PyList::empty(py);
    for m in modifiers {
        rows.append(PyTuple::new(
            py,
            [
                m.name.as_deref().into_pyobject(py)?.into_any(),
                m.parent_handle.into_pyobject(py)?.into_any(),
                m.index.into_pyobject(py)?.into_any(),
                m.serial_num.into_pyobject(py)?.into_any(),
                m.first_observed_tick.into_pyobject(py)?.into_any(),
                m.observed_tick.into_pyobject(py)?.into_any(),
                m.stack_count.into_pyobject(py)?.into_any(),
                m.caster_handle.into_pyobject(py)?.into_any(),
                m.caster_player_id.into_pyobject(py)?.into_any(),
                m.ability_handle.into_pyobject(py)?.into_any(),
                m.ability_name.as_deref().into_pyobject(py)?.into_any(),
                m.ability_level.into_pyobject(py)?.into_any(),
                m.creation_time_s().into_pyobject(py)?.into_any(),
                m.duration_s().into_pyobject(py)?.into_any(),
                m.aura_owner_handle.into_pyobject(py)?.into_any(),
                m.aura_within_range.into_pyobject(py)?.into_any(),
            ],
        )?)?;
    }
    Ok(Some(rows))
}

fn teleport_to_py(py: Python<'_>, tp: Teleport) -> PyResult<Bound<'_, PyTuple>> {
    PyTuple::new(
        py,
        [
            tp.parent_handle.into_pyobject(py)?.into_any(),
            tp.index.into_pyobject(py)?.into_any(),
            tp.serial_num.into_pyobject(py)?.into_any(),
            tp.first_observed_tick.into_pyobject(py)?.into_any(),
            tp.observed_tick.into_pyobject(py)?.into_any(),
            tp.ability_handle.into_pyobject(py)?.into_any(),
            tp.ability_name.as_deref().into_pyobject(py)?.into_any(),
            tp.creation_time_s.into_pyobject(py)?.into_any(),
            tp.channel_time_s.into_pyobject(py)?.into_any(),
            tp.reported_start.into_pyobject(py)?.into_any(),
            tp.planned_destination.into_pyobject(py)?.into_any(),
            tp.target_handle.into_pyobject(py)?.into_any(),
            tp.elapsed_s.into_pyobject(py)?.into_any(),
            tp.remaining_s.into_pyobject(py)?.into_any(),
        ],
    )
}

fn movement_row(m: gem_core::collectors::Movement) -> (u32, (f32, f32), u32, u32) {
    (m.handle, m.position, m.sample_tick, m.position_tick)
}

fn hero_state_to_py<'py>(
    py: Python<'py>,
    h: HeroState,
    vis_arr: &[&Bound<'py, PyAny>; 3],
) -> PyResult<Bound<'py, PyTuple>> {
    let timer = |t: HeroTimer| (t.deadline_s, t.remaining_s, t.observed_tick);
    let abilities = PyList::empty(py);
    for (name, level) in h.ability_levels {
        abilities.append((name.as_ref(), level))?;
    }
    let cooldowns = PyList::empty(py);
    for cd in h.cooldowns {
        let kind = match cd.kind {
            CooldownKind::Ability => "ability",
            CooldownKind::Item => "item",
        };
        cooldowns.append((
            kind,
            cd.slot,
            cd.handle,
            cd.name.as_deref(),
            cd.remaining_s,
            cd.length_s,
            cd.observed_tick,
        ))?;
    }
    let inventory = if let Some((tick, inventory)) = h.inventory {
        let items = items_to_py(py, inventory.items)?;
        Some((tick, items, inventory.unknown_slots))
    } else {
        None
    };
    PyTuple::new(
        py,
        [
            h.player_id.into_pyobject(py)?.into_any(),
            h.hero_name.as_ref().into_pyobject(py)?.into_any(),
            h.team.into_pyobject(py)?.into_any(),
            h.level.into_pyobject(py)?.into_any(),
            h.xp.into_pyobject(py)?.into_any(),
            h.gold.into_pyobject(py)?.into_any(),
            h.net_worth.into_pyobject(py)?.into_any(),
            h.total_earned_gold.into_pyobject(py)?.into_any(),
            h.total_earned_xp.into_pyobject(py)?.into_any(),
            h.last_hits.into_pyobject(py)?.into_any(),
            h.denies.into_pyobject(py)?.into_any(),
            h.hp.into_pyobject(py)?.into_any(),
            h.max_hp.into_pyobject(py)?.into_any(),
            h.mana.into_pyobject(py)?.into_any(),
            h.max_mana.into_pyobject(py)?.into_any(),
            h.position.into_pyobject(py)?.into_any(),
            h.life_state.into_pyobject(py)?.into_any(),
            h.alive.into_pyobject(py)?.to_owned().into_any(),
            vis_arr[h.radiant_visibility.as_index()].clone(),
            vis_arr[h.dire_visibility.as_index()].clone(),
            abilities.into_any(),
            h.sample_tick.into_pyobject(py)?.into_any(),
            h.sample_age_ticks.into_pyobject(py)?.into_any(),
            inventory.into_pyobject(py)?.into_any(),
            cooldowns.into_any(),
            h.facing
                .map(|f| (f.yaw_degrees, f.observed_tick))
                .into_pyobject(py)?
                .into_any(),
            h.respawn.map(timer).into_pyobject(py)?.into_any(),
            h.buyback_cooldown.map(timer).into_pyobject(py)?.into_any(),
            modifiers_to_py(py, h.active_modifiers)?
                .into_pyobject(py)?
                .into_any(),
            h.teleport
                .map(|tp| teleport_to_py(py, tp))
                .transpose()?
                .into_pyobject(py)?
                .into_any(),
            h.movement.map(movement_row).into_pyobject(py)?.into_any(),
        ],
    )
}

fn world_state_to_py<'py>(
    py: Python<'py>,
    state: WorldState,
    vis_states: &Bound<'py, PyTuple>,
) -> PyResult<Bound<'py, PyTuple>> {
    validate_enum_tuple(vis_states, 3, "VisibilityState")?;
    let vis_unknown = vis_states.get_item(0)?;
    let vis_hidden = vis_states.get_item(1)?;
    let vis_visible = vis_states.get_item(2)?;
    let vis_arr = [&vis_unknown, &vis_hidden, &vis_visible];

    let heroes = PyList::empty(py);
    for h in state.heroes {
        heroes.append(hero_state_to_py(py, h, &vis_arr)?)?;
    }

    let wards = PyList::empty(py);
    for w in state.wards {
        let item = (
            w.placed_tick,
            w.ward_type.as_str(),
            w.team,
            w.player_id,
            w.placer.as_ref(),
            w.position,
            w.age_ticks,
        );
        wards.append(item)?;
    }

    let runes = PyList::empty(py);
    for r in state.runes {
        let item = (r.spawn_tick, r.rune_type, r.position, r.age_ticks);
        runes.append(item)?;
    }

    let couriers = PyList::empty(py);
    for c in state.couriers {
        let inventory = if let Some((tick, inventory)) = c.inventory {
            Some((
                tick,
                items_to_py(py, inventory.items)?,
                inventory.unknown_slots,
            ))
        } else {
            None
        };
        let status = c
            .status
            .map(|(tick, v)| (tick, v.owner_player_id, v.hp, v.max_hp, v.life_state));
        let item = (
            c.team,
            c.state,
            c.flying,
            c.position,
            c.sample_tick,
            c.sample_age_ticks,
            c.handle,
            status,
            inventory,
            c.movement.map(movement_row),
        );
        couriers.append(item)?;
    }

    let units = PyList::empty(py);
    for u in state.units {
        let s = u.status;
        let identity = (
            u.handle,
            u.class_name.as_ref(),
            s.kind.as_str(),
            s.unit_name.as_deref(),
            u.first_seen_tick,
            s.life_start_tick,
            s.summoned_flag,
            s.clone_flag,
            s.illusion_flag,
        );
        let ownership = (
            s.team,
            s.owner_handle,
            s.owner_player_id,
            s.owner_npc_handle,
            s.player_owner_id,
            s.player_id,
            s.control_mask,
            s.dominated,
            s.infested,
        );
        let copy = (
            s.replicated_hero_handle,
            s.illusion_label.as_deref(),
            s.illusion_caster_handle,
        );
        let vitals = (s.hp, s.max_hp, u.status_tick, u.position, u.position_tick);
        units.append((identity, ownership, copy, vitals))?;
    }
    let creeps = PyList::empty(py);
    for c in state.creeps {
        let s = c.identity;
        let identity = (
            c.handle,
            c.class_name.as_ref(),
            c.first_seen_tick,
            c.life_start_tick,
            s.kind.map(|k| k.as_str()),
            s.unit_name.as_deref(),
            s.upgrade_tier.map(|k| k.as_str()),
            c.spawn_team,
            s.team,
        );
        let vitals = (
            c.hp,
            c.max_hp,
            c.status_tick,
            c.position,
            c.position_tick,
            s.parent_handle,
        );
        let ownership = (
            s.owner_handle,
            s.owner_player_id,
            s.control_mask,
            s.dominated,
            s.infested,
        );
        creeps.append((identity, vitals, ownership))?;
    }
    let buildings = PyList::empty(py);
    for b in state.buildings {
        let identity = (
            b.handle,
            b.name.as_deref(),
            b.kind.as_str(),
            b.lane,
            b.tier,
            b.tier4_side,
            b.barracks_type,
        );
        let status = (
            b.team,
            b.health,
            b.max_health,
            b.life_state,
            b.position,
            b.first_observed_tick,
            b.observed_tick,
            b.age_ticks,
            b.destroyed(),
            b.destroyed_tick,
        );
        let protection = (
            b.glyph_active,
            b.glyph_applied_tick,
            b.backdoor_ability,
            b.backdoor_active,
            b.backdoor_applied_tick,
            b.protection_observed_tick,
        );
        buildings.append((identity, status, protection))?;
    }
    let glyphs = PyList::empty(py);
    for g in state.glyphs {
        glyphs.append((
            g.team,
            g.last_use_tick,
            g.charges,
            g.cooldown_end_s,
            g.active_end_s,
            g.observed_tick,
        ))?;
    }

    let layers = state.layers.names();
    PyTuple::new(
        py,
        [
            state.tick.into_pyobject(py)?.into_any(),
            state.game_time_s.into_pyobject(py)?.into_any(),
            state.game_time_str.into_pyobject(py)?.into_any(),
            layers.into_pyobject(py)?.into_any(),
            heroes.into_any(),
            wards.into_any(),
            runes.into_any(),
            couriers.into_any(),
            buildings.into_any(),
            glyphs.into_any(),
            units.into_any(),
            creeps.into_any(),
            state
                .projectiles
                .map(|p| projectiles::materialize(py, p))
                .transpose()?
                .into_pyobject(py)?,
        ],
    )
}

/// Rust-owned point-in-time world-state index backing `ParsedMatch.at()`.
type VitalsRow = (
    Option<(u32, i64)>,
    Option<(u32, i64)>,
    Option<(u32, f64)>,
    Option<(u32, f64)>,
);

#[pyclass(frozen, name = "StateIndex")]
pub(crate) struct NativeStateIndex {
    inner: StateIndex,
}

impl NativeStateIndex {
    pub(crate) const fn new(inner: StateIndex) -> Self {
        Self { inner }
    }
}

type ExportConfig = (
    Option<u8>,
    bool,
    Option<u32>,
    Option<u32>,
    Option<u32>,
    Option<u32>,
    Option<f64>,
    i64,
);

#[pymethods]
impl NativeStateIndex {
    #[getter]
    fn layers(&self) -> Vec<&'static str> {
        self.inner.layers().names()
    }

    #[getter]
    fn capture_vitals(&self) -> bool {
        self.inner.config().capture_vitals()
    }

    fn visible_summons(&self, team: u8, tick: u32) -> Vec<(u8, u32)> {
        self.inner.visible_summons(team, tick)
    }

    fn enemy_vitals(&self, team: u8, player: usize, tick: u32) -> Option<VitalsRow> {
        let v = self.inner.enemy_vitals(team, player, tick)?;
        Some((v.hp, v.max_hp, v.mana, v.max_mana))
    }

    #[getter]
    fn export_config(&self) -> ExportConfig {
        let cfg = self.inner.config();
        let (anchor, creeps, shots) = self.inner.export_bounds();
        let clock = self.inner.clock();
        (
            cfg.movement_hz(),
            cfg.estimate_tracking(),
            anchor,
            creeps,
            shots,
            clock.game_start_tick,
            clock.game_start_time_s,
            clock.net_tick_offset,
        )
    }

    fn export_page<'py>(
        &self,
        py: Python<'py>,
        table: &str,
        offset: usize,
        layers: Vec<String>,
        estimates: bool,
    ) -> PyResult<(usize, bool, Bound<'py, PyList>)> {
        let config = gem_core::world::StateConfig::try_from_layer_names(layers)
            .map_err(|e| PyValueError::new_err(e.to_string()))?;
        let page = py
            .detach(|| {
                self.inner
                    .export_page(table, offset, config.layers, estimates)
            })
            .ok_or_else(|| PyValueError::new_err(format!("Unavailable state table: {table}")))?;
        let full = page.is_full();
        let columns = PyList::empty(py);
        for col in page.columns {
            columns.append((
                col.name,
                col.data_type,
                col.validity,
                col.offsets,
                col.values,
            ))?;
        }
        Ok((page.rows, full, columns))
    }

    fn hero_observation(
        &self,
        player: usize,
        identity: (u32, u32),
        visible_from: u32,
        through: u32,
    ) -> Option<(u32, (f32, f32))> {
        self.inner
            .hero_observation(player, identity, visible_from, through)
    }

    fn resolve_seconds(&self, game_time_s: f64) -> PyResult<u32> {
        self.inner
            .resolve_seconds(game_time_s)
            .map_err(query_error_to_py)
    }

    fn resolve_timestamp(&self, timestamp: &str) -> PyResult<u32> {
        self.inner
            .resolve_timestamp(timestamp)
            .map_err(query_error_to_py)
    }

    fn at_tick<'py>(
        &self,
        py: Python<'py>,
        tick: u32,
        vis_states: &Bound<'py, PyTuple>,
    ) -> PyResult<Bound<'py, PyTuple>> {
        let state = self.inner.at_tick(tick);
        world_state_to_py(py, state, vis_states)
    }

    fn at_seconds<'py>(
        &self,
        py: Python<'py>,
        game_time_s: f64,
        vis_states: &Bound<'py, PyTuple>,
    ) -> PyResult<Bound<'py, PyTuple>> {
        let state = self
            .inner
            .at_seconds(game_time_s)
            .map_err(query_error_to_py)?;
        world_state_to_py(py, state, vis_states)
    }

    fn at_timestamp<'py>(
        &self,
        py: Python<'py>,
        timestamp: &str,
        vis_states: &Bound<'py, PyTuple>,
    ) -> PyResult<Bound<'py, PyTuple>> {
        let state = self
            .inner
            .at_timestamp(timestamp)
            .map_err(query_error_to_py)?;
        world_state_to_py(py, state, vis_states)
    }
}

pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<NativeStateIndex>()?;
    Ok(())
}
