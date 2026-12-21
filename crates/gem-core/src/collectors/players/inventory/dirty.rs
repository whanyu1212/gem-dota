//! Packet-local invalidation for canonical hero inventories. Manta entity.go
//! and Clarity Entities.java both resolve a handle by index and serial.

use crate::collectors::visibility::PLAYERS;
use crate::replay::EntityReplayState;
use crate::schema::SendTableSchema;
use crate::state::entities::{Entity, EntityOp, SLOT_MASK, resolve_field};
use crate::state::string_table::StringTable;

use super::{ABILITY_SLOTS, CHARGE_FIELDS, HeroInventory, cooldowns::COOLDOWN_FIELDS};

const ALL_PLAYERS: u16 = (1 << PLAYERS) - 1;

/// Watch whole roots so writes to array elements and parent pointers both count.
struct WatchedFields {
    player_ids: [Option<i32>; 2],
    bindings: [Option<i32>; 7],
    cooldowns: [Option<i32>; 2],
}

#[derive(Default)]
pub(super) struct DirtyHeroes {
    fields: Vec<Option<WatchedFields>>,
    pending: u16,
    pub(super) cooldowns: Vec<(usize, usize)>,
    // Multiple heroes may refer to the same entity. Keep unresolved handles
    // indexed too, so their eventual creation invalidates the observation.
    owners: Vec<Bindings>,
    bound: [Vec<usize>; PLAYERS],
    hero_version: Option<(u64, u64)>,
    names_version: Option<(u64, usize, usize)>,
}

#[derive(Default)]
struct Bindings {
    players: u16,
    // (player, combined slot) for cooldown-only deltas.
    slots: Vec<(usize, usize)>,
}

impl DirtyHeroes {
    pub(super) fn new(schema: &SendTableSchema) -> Self {
        let mut fields = Vec::new();
        fields.resize_with(schema.serializers().len(), || None);
        for &id in schema.roots() {
            let root = |name| resolve_field(schema, id, name).map(|p| p.indices()[0]);
            fields[id.index()] = Some(WatchedFields {
                player_ids: ["m_nPlayerID", "m_iPlayerID"].map(root),
                bindings: [
                    "m_hItems",
                    "m_pEntity",
                    CHARGE_FIELDS[0],
                    CHARGE_FIELDS[1],
                    "m_hAbilities",
                    "m_vecAbilities",
                    "m_iLevel",
                ]
                .map(root),
                cooldowns: COOLDOWN_FIELDS.map(root),
            });
        }
        Self {
            fields,
            ..Self::default()
        }
    }

    #[inline]
    pub(super) fn on_entity(&mut self, entity: &Entity, op: EntityOp, hero: bool) {
        let bindings = self.owners.get(entity.index as usize);
        let owners = bindings.map_or(0, |b| b.players);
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
        let mut cooldown_changed = false;
        for path in paths {
            let root = path.indices().first().copied();
            if hero && fields.player_ids.contains(&root) {
                self.pending = ALL_PLAYERS;
                return;
            }
            if fields.bindings.contains(&root) {
                self.pending |= owners;
            } else if fields.cooldowns.contains(&root) {
                cooldown_changed = true;
            }
        }
        if cooldown_changed && let Some(bindings) = bindings {
            self.cooldowns.extend_from_slice(&bindings.slots);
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
        abilities: &[Option<u32>],
    ) {
        let bit = 1 << pid;
        let indices = &mut self.bound[pid];
        for index in indices.drain(..) {
            let owners = &mut self.owners[index];
            owners.players &= !bit;
            owners.slots.retain(|&(player, _)| player != pid);
        }
        // Only invalidation uses the index. Reads always check the full handle.
        let mut bind = |index: usize, slot: Option<usize>| {
            indices.push(index);
            if index >= self.owners.len() {
                self.owners.resize_with(index + 1, Bindings::default);
            }
            let owners = &mut self.owners[index];
            owners.players |= bit;
            if let Some(slot) = slot {
                owners.slots.push((pid, slot));
            }
        };
        if let Some(hero) = hero {
            bind(hero.index as usize, None);
        }
        if let Some(inventory) = inventory {
            for item in &inventory.items {
                bind(
                    (item.handle & SLOT_MASK) as usize,
                    Some(ABILITY_SLOTS + item.slot),
                );
            }
        }
        for (slot, handle) in abilities.iter().enumerate() {
            if let Some(handle) = handle {
                bind((handle & SLOT_MASK) as usize, Some(slot));
            }
        }
    }
}
