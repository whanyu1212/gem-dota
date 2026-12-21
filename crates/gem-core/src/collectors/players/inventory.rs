//! Packet-end inventory observations. See pinned Manta entity.go and Clarity
//! Entities.java for handle identity, and OpenDota Parse.java (getHeroItem)
//! for the empty sentinel, EntityNames and the two independent charge fields.

mod dirty;

use std::sync::Arc;

use dirty::DirtyHeroes;

use super::snapshot::{ITEM_SLOTS, NULL_HANDLE, SnapshotReader};
use super::{ENTITY_NAMES, PlayerIdentity};
use crate::collectors::fields::{read_integer, resolve};
use crate::collectors::visibility::{CanonicalHeroes, PLAYERS};
use crate::replay::EntityReplayState;
use crate::schema::{FieldPath, SendTableSchema};
use crate::state::entities::{Entity, EntityOp};
use crate::state::string_table::StringTable;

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
pub struct InventoryHistory(Vec<(u32, Option<HeroInventory>)>);

impl InventoryHistory {
    /// Returns false when the observation must be retried on a later packet.
    pub(crate) fn observe(&mut self, tick: u32, inventory: Option<&HeroInventory>) -> bool {
        // Never backdate a live entity table if a malformed stream regresses.
        if let Some((last, _)) = self.0.last() {
            if *last > tick {
                return false;
            }
            if *last == tick {
                self.0.pop();
            }
        }
        if self.0.last().and_then(|(_, value)| value.as_ref()) != inventory {
            self.0.push((tick, inventory.cloned()));
        }
        true
    }

    pub(crate) fn at_tick(&self, tick: u32, hero: &str) -> Option<(u32, HeroInventory)> {
        let end = self.0.partition_point(|(t, _)| *t <= tick);
        let (observed_tick, value) = self.0[..end].last()?;
        let inventory = value.as_ref().filter(|v| v.hero_name.as_ref() == hero)?;
        Some((*observed_tick, inventory.clone()))
    }
}

/// Bindings describe the previous completed packet. A move and a charge change
/// can arrive in either order, so resolve both together after all deltas.
#[derive(Default)]
pub(super) struct InventoryTracker {
    dirty: DirtyHeroes,
    reader: InventoryReader,
}

impl InventoryTracker {
    pub(super) fn new(schema: &SendTableSchema) -> Self {
        Self {
            dirty: DirtyHeroes::new(schema),
            ..Self::default()
        }
    }

    #[inline]
    pub(super) fn on_entity(&mut self, entity: &Entity, op: EntityOp, hero: bool) {
        self.dirty.on_entity(entity, op, hero);
    }

    pub(super) fn on_packet_end(
        &mut self,
        state: EntityReplayState<'_>,
        canonical: &CanonicalHeroes,
        identity: &PlayerIdentity,
        snapshots: &mut SnapshotReader,
        histories: &mut [InventoryHistory; PLAYERS],
    ) {
        let names = state.string_tables.by_name(ENTITY_NAMES);
        let pending = self
            .dirty
            .take_pending(canonical.generation(), state, names);
        if pending == 0 {
            return;
        }
        let heroes = identity.canonical_selection(state.manager, canonical);
        for (pid, history) in histories.iter_mut().enumerate() {
            if pending & (1 << pid) == 0 {
                continue;
            }
            let hero = heroes.slots[pid];
            let inventory = hero.and_then(|h| self.reader.read(snapshots, state, names, h));
            if history.observe(state.tick, inventory) {
                self.dirty.rebind(pid, hero, inventory);
            } else {
                self.dirty.defer(pid);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct InventoryReader {
    charge_paths: Vec<Option<[Option<FieldPath>; 2]>>,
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
        inventory.items.clear();
        inventory.unknown_slots.clear();
        for (slot, handle) in handles.into_iter().enumerate() {
            let Some(handle) = handle else {
                inventory.unknown_slots.push(slot);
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
            inventory.items.push(InventoryItem {
                slot,
                handle,
                name,
                charges,
                secondary_charges,
            });
        }
        if inventory.unknown_slots.len() == ITEM_SLOTS {
            return None;
        }
        inventory.hero_name = reader.snapshot_name(schema, names, hero);
        Some(inventory)
    }
}

#[cfg(test)]
mod tests;
