//! Packet-local invalidation for canonical hero inventories. Manta entity.go
//! and Clarity Entities.java both resolve a handle by index and serial.

use crate::collectors::visibility::PLAYERS;
use crate::replay::EntityReplayState;
use crate::schema::SendTableSchema;
use crate::state::entities::{Entity, EntityOp, SLOT_MASK, resolve_field};
use crate::state::string_table::StringTable;

use super::{CHARGE_FIELDS, HeroInventory};

const ALL_PLAYERS: u16 = (1 << PLAYERS) - 1;

/// Watch whole roots so writes to array elements and parent pointers both count.
struct WatchedFields {
    player_ids: [Option<i32>; 2],
    inventory: [Option<i32>; 4],
}

#[derive(Default)]
pub(super) struct DirtyHeroes {
    fields: Vec<Option<WatchedFields>>,
    pending: u16,
    // Multiple heroes may refer to the same entity. Keep unresolved handles
    // indexed too, so their eventual creation invalidates the observation.
    owners: Vec<u16>,
    bound: [Vec<usize>; PLAYERS],
    hero_version: Option<(u64, u64)>,
    names_version: Option<(u64, usize, usize)>,
}

impl DirtyHeroes {
    pub(super) fn new(schema: &SendTableSchema) -> Self {
        let mut fields = Vec::new();
        fields.resize_with(schema.serializers().len(), || None);
        for &id in schema.roots() {
            let root = |name| resolve_field(schema, id, name).map(|p| p.indices()[0]);
            fields[id.index()] = Some(WatchedFields {
                player_ids: ["m_nPlayerID", "m_iPlayerID"].map(root),
                inventory: ["m_hItems", "m_pEntity", CHARGE_FIELDS[0], CHARGE_FIELDS[1]].map(root),
            });
        }
        Self {
            fields,
            ..Self::default()
        }
    }

    #[inline]
    pub(super) fn on_entity(&mut self, entity: &Entity, op: EntityOp, hero: bool) {
        let owners = self.owners.get(entity.index as usize).copied().unwrap_or(0);
        if !hero && owners == 0 {
            return;
        }
        let fields = entity
            .serializer
            .and_then(|id| self.fields.get(id.index())?.as_ref());
        let Some((paths, fields)) = entity
            .state
            .updated_paths()
            .zip(fields)
            .filter(|_| op == EntityOp::UPDATED)
        else {
            // A new or replaced hero can change which entity wins a player ID.
            self.pending |= if hero { ALL_PLAYERS } else { owners };
            return;
        };
        for path in paths {
            let root = path.indices().first().copied();
            if hero && fields.player_ids.contains(&root) {
                self.pending = ALL_PLAYERS;
                return;
            }
            if fields.inventory.contains(&root) {
                self.pending |= owners;
            }
        }
    }

    pub(super) fn take_pending(
        &mut self,
        generation: u64,
        state: EntityReplayState<'_>,
        names: Option<&StringTable>,
    ) -> u16 {
        // Existing keys are immutable. Growth can resolve a missing name, and
        // a registry reset can reuse both the table number and entry count.
        let version = names.map(|t| (state.string_tables.epoch(), t.index(), t.entries().len()));
        let heroes = (generation, state.manager.slot_epoch());
        if self.hero_version != Some(heroes) || self.names_version != version {
            self.hero_version = Some(heroes);
            self.names_version = version;
            self.pending = ALL_PLAYERS;
        }
        std::mem::take(&mut self.pending)
    }

    pub(super) fn defer(&mut self, pid: usize) {
        self.pending |= 1 << pid;
    }

    pub(super) fn rebind(
        &mut self,
        pid: usize,
        hero: Option<&Entity>,
        inventory: Option<&HeroInventory>,
    ) {
        let bit = 1 << pid;
        let indices = &mut self.bound[pid];
        for index in indices.drain(..) {
            self.owners[index] &= !bit;
        }
        if let Some(hero) = hero {
            indices.push(hero.index as usize);
        }
        if let Some(inventory) = inventory {
            // Only invalidation uses the index. Reading still checks the serial.
            indices.extend(
                inventory
                    .items
                    .iter()
                    .map(|item| (item.handle & SLOT_MASK) as usize),
            );
        }
        for &index in indices.iter() {
            if index >= self.owners.len() {
                self.owners.resize(index + 1, 0);
            }
            self.owners[index] |= bit;
        }
    }
}
