//! Packet-local invalidation for canonical hero observations. Manta entity.go
//! and Clarity Entities.java both resolve a handle by index and serial.

use super::super::identity::{EntityRef, PlayerIdentity};
use crate::collectors::gold_ledger::team_slot_field;
use crate::collectors::visibility::{HERO_PREFIX, PLAYERS};
use crate::replay::EntityReplayState;
use crate::schema::{FieldPath, SendTableSchema};
use crate::state::entities::{Entity, EntityOp, SLOT_MASK, resolve_field};
use crate::state::string_table::StringTable;

use super::{ABILITY_SLOTS, CHARGE_FIELDS, HeroInventory, cooldowns::COOLDOWN_FIELDS};

const ALL_PLAYERS: u16 = (1 << PLAYERS) - 1;

/// Watch whole roots so writes to array elements and parent pointers both count.
struct WatchedFields {
    player_ids: [Option<i32>; 2],
    bindings: [Option<i32>; 8],
    hero: Option<Box<[Option<FieldPath>; 3]>>,
    buyback: Option<Box<[Option<FieldPath>; 5]>>,
    cooldowns: [Option<i32>; 2],
}

#[derive(Default)]
pub(super) struct DirtyHeroes {
    fields: Vec<Option<WatchedFields>>,
    pending: u16,
    pub(super) status: u16,
    teams: [Option<EntityRef>; 3],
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
                    "m_iTeamNum",
                ]
                .map(root),
                cooldowns: COOLDOWN_FIELDS.map(root),
                hero: schema.serializers()[id.index()]
                    .name
                    .starts_with(HERO_PREFIX)
                    .then(|| {
                        Box::new(
                            [
                                "CBodyComponent.m_angRotation",
                                "m_flRespawnTime",
                                "m_lifeState",
                            ]
                            .map(|name| resolve_field(schema, id, name)),
                        )
                    }),
                buyback: root("m_vecDataTeam").map(|_| {
                    Box::new(std::array::from_fn(|slot| {
                        resolve_field(
                            schema,
                            id,
                            &team_slot_field(slot, "m_flBuybackCooldownTime"),
                        )
                    }))
                }),
            });
        }
        Self {
            fields,
            ..Self::default()
        }
    }

    pub(super) fn hero_paths(&self, hero: &Entity) -> Option<&[Option<FieldPath>; 3]> {
        self.fields
            .get(hero.serializer?.index())?
            .as_ref()?
            .hero
            .as_deref()
    }

    pub(super) fn buyback_path(&self, team: &Entity, slot: usize) -> Option<&FieldPath> {
        self.fields
            .get(team.serializer?.index())?
            .as_ref()?
            .buyback
            .as_ref()?
            .get(slot)?
            .as_ref()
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
        if let Some(rows) = &fields.buyback {
            if paths.iter().any(|path| {
                let indices = path.indices();
                let slot = indices.get(1).copied().unwrap_or(0) as usize;
                rows.get(slot)
                    .and_then(Option::as_ref)
                    .is_some_and(|p| p.indices().starts_with(indices))
            }) {
                self.status |= owners;
            }
            return;
        }
        let mut cooldown_changed = false;
        for path in paths {
            let root = path.indices().first().copied();
            if hero && fields.player_ids.contains(&root) {
                self.pending = ALL_PLAYERS;
                return;
            }
            if hero
                && fields.hero.as_ref().is_some_and(|watched| {
                    watched
                        .iter()
                        .flatten()
                        .any(|p| p.indices().starts_with(path.indices()))
                })
            {
                self.status |= owners;
            } else if fields.bindings.contains(&root) {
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
        identity: &PlayerIdentity,
    ) -> u16 {
        // Existing keys are immutable. Growth can resolve a missing name, and
        // a registry reset can reuse both the table number and entry count.
        let version = names.map(|t| (state.string_tables.epoch(), t.index(), t.entries().len()));
        let heroes = (generation, state.manager.slot_epoch());
        let teams = identity.team_sources();
        if self.hero_version != Some(heroes) || self.names_version != version || teams != self.teams
        {
            self.teams = teams;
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
        team: Option<&Entity>,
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
        if let Some(team) = team {
            bind(team.index as usize, None);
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
