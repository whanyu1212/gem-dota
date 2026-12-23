//! Building effects from live ActiveModifiers writes (pinned Manta modifier.go
//! and Clarity Modifiers.java). A table row can be reassigned without removal.

use std::collections::{HashMap, HashSet};

use super::{BuildingHistory, EntityReplayState, record};
use crate::collectors::modifiers::{Identity, ModifierBatch, modifier_name, valid_entry};
use crate::proto::{CdotaModifierBuffTableEntry as Buff, DotaModifierEntryType};
use crate::state::entities::SLOT_MASK;

#[derive(Debug, Default, Copy, Clone, PartialEq, Eq)]
pub(super) struct Effects {
    pub glyph: Option<u32>,
    pub backdoor: Option<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Effect {
    Glyph,
    Backdoor,
    Unknown,
}

struct Instance {
    identity: Identity,
    effect: Effect,
    start: u32,
}

#[derive(Default)]
pub(super) struct ProtectionTracker {
    table: Option<(u64, usize)>,
    names: Option<usize>,
    observed: HashSet<u32>,
    rows: HashMap<i64, Instance>,
    invalid: HashSet<i64>,
    dirty: HashSet<u32>,
}

impl ProtectionTracker {
    pub fn invalidate(&mut self) {
        self.dirty.extend(self.observed.drain());
        self.rows.clear();
        self.invalid.clear();
    }

    pub fn forget(&mut self, handle: u32) {
        self.observed.remove(&handle);
        self.rows.retain(|_, row| row.identity.0 != handle);
        self.dirty.insert(handle);
    }

    pub fn finish(
        &mut self,
        state: EntityReplayState<'_>,
        batch: &ModifierBatch,
        live: &HashMap<u32, usize>,
        histories: &mut [BuildingHistory],
    ) {
        let names = state
            .string_tables
            .by_name("ModifierNames")
            .map(|t| t.index());
        if batch.table != self.table || names != self.names {
            self.invalidate();
            self.table = batch.table;
            self.names = names;
        }
        let valid = self.invalid.is_empty();
        for (row, buff) in &batch.writes {
            self.write(state, live, histories, *row, buff.as_ref());
        }
        if valid != self.invalid.is_empty() {
            self.dirty.extend(&self.observed);
        }
        let mut dirty = std::mem::take(&mut self.dirty);
        for handle in dirty.drain() {
            if let Some(i) = building(live, histories, handle) {
                record(&mut histories[i].effects, state.tick, self.effects(handle));
            }
        }
        self.dirty = dirty;
    }

    fn write(
        &mut self,
        state: EntityReplayState<'_>,
        live: &HashMap<u32, usize>,
        histories: &[BuildingHistory],
        row: i64,
        buff: Option<&Buff>,
    ) {
        let previous = self.rows.remove(&row);
        if let Some(old) = &previous {
            self.dirty.insert(old.identity.0);
        }
        let Some((buff, identity, kind)) = buff.and_then(valid_entry) else {
            // An unreadable replacement could belong to any building.
            self.invalid.insert(row);
            return;
        };
        self.invalid.remove(&row);
        let parent = identity.0;
        if kind == DotaModifierEntryType::Removed || building(live, histories, parent).is_none() {
            return;
        }
        if self.observed.insert(parent) {
            self.dirty.insert(parent);
        }
        let effect = match modifier_name(state.string_tables, buff).map(|s| s.as_ref()) {
            Some("modifier_fountain_glyph") => Effect::Glyph,
            Some("modifier_backdoor_protection_active") => Effect::Backdoor,
            Some(_) => return,
            None => Effect::Unknown,
        };
        let start = previous
            .filter(|p| p.identity == identity && p.effect == effect)
            .map_or(state.tick, |p| p.start);
        self.rows.insert(
            row,
            Instance {
                identity,
                effect,
                start,
            },
        );
        self.dirty.insert(parent);
    }

    fn effects(&self, handle: u32) -> Option<Effects> {
        if !self.observed.contains(&handle) || !self.invalid.is_empty() {
            return None;
        }
        let mut result = Effects::default();
        for instance in self.rows.values().filter(|r| r.identity.0 == handle) {
            let start = match instance.effect {
                Effect::Glyph => &mut result.glyph,
                Effect::Backdoor => &mut result.backdoor,
                Effect::Unknown => return None,
            };
            // Multiple matching recipients still prove membership. Use the
            // earliest application among the instances that remain active.
            *start = Some(start.unwrap_or(instance.start).min(instance.start));
        }
        Some(result)
    }
}

fn building(
    live: &HashMap<u32, usize>,
    histories: &[BuildingHistory],
    handle: u32,
) -> Option<usize> {
    let i = *live.get(&(handle & SLOT_MASK))?;
    let b = &histories[i];
    (b.handle == handle && b.changes.last()?.1.is_some()).then_some(i)
}
