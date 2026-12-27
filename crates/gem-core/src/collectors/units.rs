//! Packet-end unit observations. Full handles follow pinned Manta entity.go
//! and Clarity Entities.java. Controller and resource bindings follow OpenDota
//! Parse.java. Unit families and modifier evidence were checked on 7.41/7.42.

mod creeps;
pub use creeps::{CreepHistory, CreepIdentity, CreepKind, CreepState, UpgradeTier};
mod markers;
mod reading;
pub(super) mod team;

use std::collections::HashSet;
use std::sync::Arc;

use super::changes::{Changes, latest, record};
use super::modifiers::ModifierBatch;
use super::visibility::{CanonicalHeroes, HERO_PREFIX};
use crate::replay::EntityReplayState;
use crate::schema::SendTableSchema;
use crate::state::entities::{Entity, EntityOp};
use markers::Markers;
use reading::Paths;

/// Supported unit families, separate from the canonical hero roster.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitKind {
    Summon,
    Illusion,
    Clone,
    Projection,
    TempestDouble,
    Split,
    Converted,
}

impl UnitKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Summon => "summon",
            Self::Illusion => "illusion",
            Self::Clone => "clone",
            Self::Projection => "projection",
            Self::TempestDouble => "tempest_double",
            Self::Split => "split",
            Self::Converted => "converted",
        }
    }
}

/// A supported living unit. Owner, raw player fields and control are independent.
#[derive(Debug, Clone, PartialEq)]
pub struct UnitState {
    pub handle: u32,
    pub class_name: Arc<str>,
    pub first_seen_tick: u32,
    pub status_tick: u32,
    pub status: UnitStatus,
    pub position: Option<(f64, f64)>,
    pub position_tick: Option<u32>,
}

/// Packet-end identity, ownership and health for the current life.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitStatus {
    pub kind: UnitKind,
    pub unit_name: Option<Arc<str>>,
    pub life_start_tick: u32,
    pub summoned_flag: Option<bool>,
    pub clone_flag: Option<bool>,
    pub illusion_flag: Option<bool>,
    pub team: i64,
    pub hp: Option<i64>,
    pub max_hp: Option<i64>,
    pub owner_handle: Option<u32>,
    pub owner_player_id: Option<usize>,
    pub owner_npc_handle: Option<u32>,
    pub player_owner_id: Option<usize>,
    pub player_id: Option<usize>,
    pub control_mask: Option<u64>,
    pub replicated_hero_handle: Option<u32>,
    pub illusion_label: Option<Arc<str>>,
    pub illusion_caster_handle: Option<u32>,
    pub dominated: bool,
    pub infested: bool,
}

/// Sparse changes for a full handle. A later life can reuse the same handle.
#[derive(Debug, Clone)]
pub struct UnitHistory {
    pub(crate) handle: u32,
    pub(crate) class_name: Arc<str>,
    pub(crate) first_seen_tick: u32,
    pub(crate) statuses: Changes<UnitStatus>,
    pub(crate) positions: Changes<(f64, f64)>,
}

impl UnitHistory {
    fn close(&mut self, tick: u32) {
        record(&mut self.statuses, tick, None);
        record(&mut self.positions, tick, None);
    }

    pub(crate) fn at_tick(&self, tick: u32) -> Option<UnitState> {
        if tick < self.first_seen_tick
            || self
                .statuses
                .last()
                .is_none_or(|(t, s)| *t <= tick && s.is_none())
        {
            return None;
        }
        let (status_tick, status) = latest(&self.statuses, tick);
        let status = status?;
        let (position_tick, position) = latest(&self.positions, tick);
        Some(UnitState {
            handle: self.handle,
            class_name: self.class_name.clone(),
            first_seen_tick: self.first_seen_tick,
            status_tick,
            status,
            position,
            position_tick: position.map(|_| position_tick),
        })
    }
}

struct Slot {
    handle: u32,
    first_seen: u32,
    life_start: Option<u32>,
    history: Option<usize>,
    spawn_team: Option<i64>,
    creep: Option<usize>,
}

#[derive(Default)]
pub(super) struct UnitTracker {
    pub(super) histories: Vec<UnitHistory>,
    paths: Vec<Option<Box<Paths>>>,
    creeps: Option<creeps::Tracker>,
    units: bool,
    slots: Vec<Option<Slot>>,
    pending: Vec<u32>,
    observed: HashSet<u32>,
    replaced: Vec<u32>,
    owners_dirty: bool,
    markers: Markers,
    epoch: Option<u64>,
    names: Option<(u64, usize, usize)>,
    bindings: Option<u64>,
    last_tick: u32,
}

impl UnitTracker {
    pub(super) fn enable(&mut self, units: bool, creeps: bool) {
        self.units |= units;
        if creeps {
            self.creeps.get_or_insert_with(creeps::Tracker::default);
        }
    }

    pub(super) fn finish_creeps(&mut self, horizon: u32) -> Option<CreepHistory> {
        self.creeps.take().map(|c| c.finish(horizon))
    }

    pub(super) fn finish_units(self) -> Option<Vec<UnitHistory>> {
        self.units.then_some(self.histories)
    }

    pub(super) fn on_schema(&mut self, schema: &SendTableSchema) {
        self.epoch = None;
        self.pending.clear();
        if let Some(c) = &mut self.creeps {
            c.pending.clear();
        }
        self.paths.clear();
        self.paths.resize_with(schema.serializers().len(), || None);
        for &id in schema.roots() {
            self.paths[id.index()] = Paths::new(schema, id, self.creeps.is_some())
                .filter(|p| self.units || p.is_creep())
                .map(Box::new);
        }
    }

    pub(super) fn on_entity(&mut self, e: &Entity, op: EntityOp) {
        if op != EntityOp::UPDATED {
            if matches!(
                e.class_name.as_ref(),
                "CDOTAPlayerController" | "CDOTA_PlayerResource"
            ) {
                self.bindings = None;
            } else if e.class_name.starts_with(HERO_PREFIX)
                || (self.creeps.as_ref().is_some_and(|c| c.uses_abilities)
                    && reading::creep_ability(&e.class_name))
            {
                self.owners_dirty = true;
            }
        }
        let slot = self.slots.get(e.index as usize).and_then(Option::as_ref);
        if op.has(EntityOp::CREATED) && slot.is_some() {
            // A new object can even reuse the previous serial.
            self.replaced.push(e.index);
            self.pending.push(e.index);
            return;
        }
        let Some(paths) = e
            .serializer
            .and_then(|s| self.paths.get(s.index())?.as_ref())
        else {
            return;
        };
        if paths.is_creep()
            && let Some(c) = &mut self.creeps
        {
            c.pending.push(e.index);
        }
        if op != EntityOp::UPDATED || paths.changed(e, slot.is_some_and(|s| s.history.is_some())) {
            self.pending.push(e.index);
        }
    }

    pub(super) fn on_displacement(&mut self) {
        // The displaced object can be an owner with no delete callback.
        self.bindings = None;
    }

    fn retire(&mut self, index: u32, tick: u32) {
        if let Some(mut old) = self.slots.get_mut(index as usize).and_then(Option::take) {
            if let Some(c) = &mut self.creeps {
                c.close(&mut old, tick);
            }
            self.observed.remove(&index);
            if let Some(id) = old.history {
                self.histories[id].close(tick);
            }
            self.markers.forget(old.handle);
        }
    }

    pub(super) fn on_packet_end(
        &mut self,
        state: EntityReplayState<'_>,
        heroes: &CanonicalHeroes,
        batch: &ModifierBatch,
    ) {
        let tick = state.tick;
        if tick < self.last_tick {
            if let Some(c) = &mut self.creeps {
                c.pending.clear();
            }
            self.markers.clear(&mut self.pending);
            self.pending.sort_unstable();
            self.pending.dedup();
            return;
        }
        self.last_tick = tick;
        let epoch = state.manager.slot_epoch();
        if self.epoch != Some(epoch) {
            for i in self.observed.drain() {
                let Some(s) = self.slots[i as usize].as_mut() else {
                    continue;
                };
                if let Some(c) = &mut self.creeps {
                    c.close(s, tick);
                }
                if let Some(id) = s.history {
                    self.histories[id].close(tick);
                }
            }
            self.slots.clear();
            self.markers = Markers::default();
            self.epoch = Some(epoch);
        }
        while let Some(index) = self.replaced.pop() {
            self.retire(index, tick);
        }
        self.markers.apply(state, batch, &mut self.pending);
        let names = state
            .string_tables
            .by_name("UnitNames")
            .map(|t| (state.string_tables.epoch(), t.index(), t.entries().len()));
        if self.names != names || self.bindings != Some(heroes.generation()) {
            // A new assignment can also release a previously excluded copy.
            self.bindings = Some(heroes.generation());
            self.names = names;
            self.pending.extend(
                self.slots
                    .iter()
                    .enumerate()
                    .filter_map(|(i, s)| s.as_ref().map(|_| i as u32)),
            );
        }
        if self.owners_dirty {
            self.owners_dirty = false;
            self.pending.extend(&self.observed);
        }
        let mut pending = std::mem::take(&mut self.pending);
        pending.sort_unstable();
        pending.dedup();
        for index in pending.drain(..) {
            self.refresh(state, heroes, index);
        }
        self.pending = pending;
        if let Some(c) = &mut self.creeps {
            c.sample(state, &self.slots, &self.paths);
        }
    }

    fn refresh(&mut self, state: EntityReplayState<'_>, heroes: &CanonicalHeroes, index: u32) {
        let tick = state.tick;
        let Some(e) = state.manager.find(index) else {
            self.retire(index, tick);
            return;
        };
        let i = index as usize;
        if self
            .slots
            .get(i)
            .and_then(Option::as_ref)
            .is_some_and(|s| s.handle != e.handle())
        {
            self.retire(index, tick);
        }
        let Some(paths) = e
            .serializer
            .and_then(|s| self.paths.get(s.index())?.as_ref())
        else {
            return;
        };
        if self.slots.len() <= i {
            self.slots.resize_with(i + 1, || None);
        }
        let slot = &mut self.slots[i];
        let s = slot.get_or_insert_with(|| Slot {
            handle: e.handle(),
            first_seen: tick,
            life_start: None,
            history: None,
            creep: None,
            spawn_team: None,
        });
        if !e.active || !paths.alive(e) {
            // Dormancy ends visibility, but only a nonliving observation
            // resets the life shared by converted units and creeps.
            if e.active {
                s.life_start = None;
                s.spawn_team = None;
            }
            if let Some(c) = &mut self.creeps {
                c.close(s, tick);
            }
            if let Some(id) = s.history {
                self.histories[id].close(tick);
            }
            return;
        }
        let start = *s.life_start.get_or_insert(tick);
        let evidence = self.markers.for_parent(s.handle, start);
        if paths.is_creep()
            && let Some(c) = &mut self.creeps
        {
            if let Some(identity) = paths.creep_identity(state, heroes, e, &evidence) {
                if s.creep.is_none() {
                    self.observed.insert(index);
                }
                c.observe(s, tick, e, start, identity);
            } else {
                c.close(s, tick);
            }
        }
        if !self.units {
            return;
        }
        let Some(status) = paths.read(state, heroes, e, start, evidence) else {
            if let Some(id) = s.history {
                self.histories[id].close(tick);
            }
            return;
        };
        let id = *s.history.get_or_insert_with(|| {
            self.observed.insert(index);
            self.histories.push(UnitHistory {
                handle: s.handle,
                class_name: e.class_name.clone(),
                first_seen_tick: s.first_seen,
                statuses: Vec::new(),
                positions: Vec::new(),
            });
            self.histories.len() - 1
        });
        let h = &mut self.histories[id];
        record(&mut h.statuses, tick, Some(status));
        record(&mut h.positions, tick, paths.position.read(e));
    }
}

#[cfg(test)]
mod tests;
