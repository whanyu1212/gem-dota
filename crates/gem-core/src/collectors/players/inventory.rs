//! Packet-end inventory observations. See pinned Manta entity.go and Clarity
//! Entities.java for handle identity, and OpenDota Parse.java (getHeroItem)
//! for the empty sentinel, EntityNames and the two independent charge fields.

use std::sync::Arc;

use super::snapshot::{ITEM_SLOTS, NULL_HANDLE, SnapshotReader};
use crate::collectors::fields::{read_integer, resolve};
use crate::replay::EntityReplayState;
use crate::schema::FieldPath;
use crate::state::entities::Entity;
use crate::state::string_table::StringTable;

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
    pub(crate) fn observe(&mut self, tick: u32, inventory: Option<&HeroInventory>) {
        // Never backdate a live entity table if a malformed stream regresses.
        if let Some((last, _)) = self.0.last() {
            if *last > tick {
                return;
            }
            if *last == tick {
                self.0.pop();
            }
        }
        if self.0.last().and_then(|(_, value)| value.as_ref()) != inventory {
            self.0.push((tick, inventory.cloned()));
        }
    }

    pub(crate) fn at_tick(&self, tick: u32, hero: &str) -> Option<(u32, HeroInventory)> {
        let end = self.0.partition_point(|(t, _)| *t <= tick);
        let (observed_tick, value) = self.0[..end].last()?;
        let inventory = value.as_ref().filter(|v| v.hero_name.as_ref() == hero)?;
        Some((*observed_tick, inventory.clone()))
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
                let paths = self.charge_paths[idx].get_or_insert_with(|| {
                    ["m_iCurrentCharges", "m_iSecondaryCharges"]
                        .map(|field| resolve(item, schema, field))
                });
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
