//! Packet-end hero observations. See pinned Manta entity.go and Clarity
//! Entities.java for handle identity, and OpenDota Parse.java (getHeroItem)
//! for the empty sentinel, EntityNames and the two independent charge fields.

mod cooldowns;
mod dirty;
mod modifiers;
mod status;
mod teleport;
pub use cooldowns::{Cooldown, CooldownKind};
use cooldowns::{CooldownHistory, CooldownReader};
pub use modifiers::ActiveModifier;
use modifiers::{ModifierHistory, ModifierTracker};
use status::StatusHistory;
pub use status::{HeroFacing, HeroTimer};
pub use teleport::Teleport;

use std::sync::Arc;

use dirty::DirtyHeroes;

use super::snapshot::{ABILITY_SLOTS, ITEM_SLOTS, NULL_HANDLE, SnapshotReader};
use super::{ENTITY_NAMES, PlayerIdentity};
use crate::collectors::fields::{read_integer, resolve};
use crate::collectors::visibility::{CanonicalHeroes, PLAYERS};
use crate::replay::EntityReplayState;
use crate::schema::{FieldPath, SendTableSchema};
use crate::state::entities::{Entity, EntityOp};
use crate::state::string_table::StringTable;

use crate::collectors::changes::{Changes, latest, record};

const CHARGE_FIELDS: [&str; 2] = ["m_iCurrentCharges", "m_iSecondaryCharges"];

/// One occupied m_hItems slot. The full handle includes the entity serial.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InventoryItem {
    pub slot: usize,
    pub handle: u32,
    pub name: Option<Arc<str>>,
    pub charges: Option<i64>,
    pub secondary_charges: Option<i64>,
}

/// A complete or partial inventory as observed at a packet boundary.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct HeroInventory {
    pub hero_name: Arc<str>,
    pub items: Vec<InventoryItem>,
    pub unknown_slots: Vec<usize>,
}

/// Missing observations interrupt a previous inventory. Same-tick packets
/// collapse to the final state, including when a change is undone.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct InventoryHistory {
    pub(crate) inventories: Vec<(u32, Option<HeroInventory>)>,
    pub(crate) cooldowns: CooldownHistory,
    pub(crate) status: StatusHistory,
    pub(crate) modifiers: ModifierHistory,
}

impl InventoryHistory {
    /// Returns false when the observation must be retried on a later packet.
    pub(crate) fn observe(&mut self, tick: u32, inventory: Option<&HeroInventory>) -> bool {
        // Never backdate a live entity table if a malformed stream regresses.
        if let Some((last, _)) = self.inventories.last() {
            if *last > tick {
                return false;
            }
            if *last == tick {
                self.inventories.pop();
            }
        }
        if self
            .inventories
            .last()
            .and_then(|(_, value)| value.as_ref())
            != inventory
        {
            self.inventories.push((tick, inventory.cloned()));
        }
        true
    }

    pub(crate) fn at_tick(&self, tick: u32, hero: &str) -> Option<(u32, HeroInventory)> {
        let end = self.inventories.partition_point(|(t, _)| *t <= tick);
        let (observed_tick, value) = self.inventories[..end].last()?;
        let inventory = value.as_ref().filter(|v| v.hero_name.as_ref() == hero)?;
        Some((*observed_tick, inventory.clone()))
    }
}

/// Bindings describe the previous completed packet. A move and a charge change
/// can arrive in either order, so resolve both together after all deltas.
#[derive(Default)]
pub(super) struct InventoryTracker {
    dirty: DirtyHeroes,
    pub(super) modifiers: ModifierTracker,
    reader: InventoryReader,
    cooldowns: CooldownReader,
    last_tick: u32,
}

impl InventoryTracker {
    pub(super) fn on_schema(&mut self, schema: &SendTableSchema) {
        // The histories survive a schema replacement, so their tick guard must too.
        self.dirty = DirtyHeroes::new(schema);
        self.modifiers.invalidate_all();
        self.reader = InventoryReader::default();
        self.cooldowns = CooldownReader::default();
    }

    #[inline]
    pub(super) fn on_entity(&mut self, entity: &Entity, op: EntityOp, hero: bool) {
        self.dirty.on_entity(entity, op, hero);
        if op.has(EntityOp::CREATED) || op.has(EntityOp::DELETED) {
            self.modifiers.invalidate_slot(entity.index);
        }
    }

    pub(super) fn on_packet_end(
        &mut self,
        state: EntityReplayState<'_>,
        canonical: &CanonicalHeroes,
        identity: &PlayerIdentity,
        snapshots: &mut SnapshotReader,
        histories: &mut [InventoryHistory; PLAYERS],
        batch: &crate::collectors::modifiers::ModifierBatch,
    ) {
        let names = state.string_tables.by_name(ENTITY_NAMES);
        let pending = self
            .dirty
            .take_pending(canonical.generation(), state, names, identity);
        let mut changed = std::mem::take(&mut self.dirty.status) & !pending;
        // A regressing packet must not backdate even a cooldown-only change.
        if state.tick < self.last_tick {
            self.dirty.cooldowns.clear();
            self.modifiers.invalidate_all();
            for pid in 0..PLAYERS {
                self.dirty.defer(pid);
            }
            return;
        }
        self.last_tick = state.tick;
        // A binding refresh below already includes all values on the new handles.
        for (pid, slot) in self.dirty.cooldowns.drain(..) {
            if pending & (1 << pid) == 0 {
                histories[pid]
                    .cooldowns
                    .update(state, slot, &mut self.cooldowns);
            }
        }
        // Rotation updates are frequent. Resolve just the changed bindings, without
        // selecting heroes again or refreshing their items and learned abilities.
        while changed != 0 {
            let pid = changed.trailing_zeros() as usize;
            changed &= changed - 1;
            histories[pid].status.update(state, &self.dirty);
        }
        let heroes = (pending != 0).then(|| identity.canonical_selection(state.manager, canonical));
        for (pid, history) in histories.iter_mut().enumerate() {
            if pending & (1 << pid) == 0 {
                continue;
            }
            let hero = heroes.as_ref().and_then(|h| h.slots[pid]);
            let inventory = hero.and_then(|h| self.reader.read(snapshots, state, names, h));
            if history.observe(state.tick, inventory) {
                let abilities = hero.map_or([None; ABILITY_SLOTS], |h| {
                    snapshots.ability_handles(state.manager.schema(), h)
                });
                let hero_name =
                    hero.map(|h| snapshots.snapshot_name(state.manager.schema(), names, h));
                self.modifiers.bind(pid, hero.zip(hero_name.clone()));
                let team = hero.and_then(|h| snapshots.team(state.manager.schema(), h));
                let row = identity.live_team_row(state.manager, canonical, pid, team);
                history
                    .status
                    .bind(state, &self.dirty, hero.zip(hero_name.clone()), row);
                history.cooldowns.refresh(
                    state,
                    &mut self.cooldowns,
                    snapshots,
                    hero_name,
                    inventory,
                    &abilities,
                );
                self.dirty
                    .rebind(pid, hero, row.map(|(data, _)| data), inventory, &abilities);
            } else {
                self.dirty.defer(pid);
            }
        }
        self.modifiers
            .finish_packet(state, snapshots, histories, batch);
    }
}

#[derive(Default)]
pub(super) struct InventoryReader {
    items: ItemReader,
    // Reuse the buffers across players and packets. Only changes enter the log.
    scratch: HeroInventory,
}

impl InventoryReader {
    pub(super) fn read(
        &mut self,
        reader: &mut SnapshotReader,
        state: EntityReplayState<'_>,
        names: Option<&StringTable>,
        hero: &Entity,
    ) -> Option<&HeroInventory> {
        let schema = state.manager.schema();
        let handles = reader.item_handles(schema, hero);
        let inventory = &mut self.scratch;
        self.items.read(
            reader,
            state,
            names,
            handles.into_iter(),
            &mut inventory.items,
            &mut inventory.unknown_slots,
        );
        if inventory.unknown_slots.len() == ITEM_SLOTS {
            return None;
        }
        inventory.hero_name = reader.snapshot_name(schema, names, hero);
        Some(inventory)
    }
}

/// Resolve only the handles actually present on this unit, including
/// unresolved occupants whose entity or name may arrive on a later packet.
#[derive(Default)]
pub(in crate::collectors) struct ItemReader {
    charge_paths: Vec<Option<[Option<FieldPath>; 2]>>,
}

impl ItemReader {
    pub(in crate::collectors) fn read(
        &mut self,
        reader: &mut SnapshotReader,
        state: EntityReplayState<'_>,
        names: Option<&StringTable>,
        handles: impl Iterator<Item = Option<u32>>,
        items: &mut Vec<InventoryItem>,
        unknown_slots: &mut Vec<usize>,
    ) {
        let schema = state.manager.schema();
        items.clear();
        unknown_slots.clear();
        for (slot, handle) in handles.enumerate() {
            let Some(handle) = handle else {
                unknown_slots.push(slot);
                continue;
            };
            if handle == NULL_HANDLE {
                continue;
            }
            let item = state.manager.find_by_handle(handle);
            let name = item
                .and_then(|item| reader.entity_name(schema, names, item))
                .filter(|name| !name.is_empty());
            let [charges, secondary_charges] = if let Some(item) = item
                && let Some(id) = item.serializer
            {
                let idx = id.index();
                if idx >= self.charge_paths.len() {
                    self.charge_paths.resize_with(idx + 1, || None);
                }
                let paths = self.charge_paths[idx]
                    .get_or_insert_with(|| CHARGE_FIELDS.map(|field| resolve(item, schema, field)));
                paths.each_ref().map(|path| read_integer(item, path))
            } else {
                [None, None]
            };
            items.push(InventoryItem {
                slot,
                handle,
                name,
                charges,
                secondary_charges,
            });
        }
    }
}

#[cfg(test)]
mod tests;
