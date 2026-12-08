//! Canonical hero handles only. The PlayerResource row scan follows OpenDota's Parse.java.

use std::collections::HashMap;

use super::{Entity, EntityManager, EntityOp, FieldPath, Identity, SendTableSchema};
use crate::collectors::fields::{as_unsigned32, read_integer};
use crate::schema::SerializerId;
use crate::state::entities::resolve_field;

pub(in crate::collectors) const PLAYERS: usize = 10;
pub(in crate::collectors) const HERO_PREFIX: &str = "CDOTA_Unit_Hero_";
const RESOURCE_ROWS: usize = 30;
const NULL_HANDLE: u32 = 0xff_ffff;

#[derive(Default)]
struct ResourceRow {
    team: Option<FieldPath>,
    team_slot: Option<FieldPath>,
    hero: Option<FieldPath>,
}

#[derive(Default)]
struct ControllerBinding {
    live_identity: Option<Identity>,
    assigned_hero: Option<u32>,
}

#[derive(Default)]
struct ControllerPaths {
    serializer: Option<SerializerId>,
    assigned_hero: Option<FieldPath>,
    player_id: [Option<FieldPath>; 2],
}

impl ControllerPaths {
    fn resolve(schema: &SendTableSchema, serializer: Option<SerializerId>) -> Self {
        let field = |name: &str| resolve_field(schema, serializer?, name);
        Self {
            serializer,
            assigned_hero: field("m_hAssignedHero"),
            player_id: [field("m_nPlayerID"), field("m_iPlayerID")],
        }
    }

    fn watches_update(&self, entity: &Entity) -> bool {
        let Some(updated) = entity.state.updated_paths() else {
            return true;
        };
        updated.iter().any(|path| {
            self.assigned_hero.as_ref() == Some(path)
                || self.player_id[0].as_ref() == Some(path)
                || self.player_id[1].as_ref() == Some(path)
        })
    }
}

#[derive(Default)]
pub(in crate::collectors) struct CanonicalHeroes {
    controllers: HashMap<usize, ControllerBinding>,
    controller_slots: HashMap<Identity, Option<usize>>,
    controller_paths: ControllerPaths,
    resource_handles: [Option<u32>; RESOURCE_ROWS],
    resource_indices: Option<[usize; PLAYERS]>,
    team_slots: [Option<usize>; PLAYERS],
    rows: [ResourceRow; RESOURCE_ROWS],
}

impl CanonicalHeroes {
    pub fn on_schema(&mut self, schema: &SendTableSchema) {
        let serializer = schema.serializer_id("CDOTA_PlayerResource");
        let field = |name: String| resolve_field(schema, serializer?, &name);
        self.rows = std::array::from_fn(|row| ResourceRow {
            team: field(format!("m_vecPlayerData.{row:04}.m_iPlayerTeam")),
            team_slot: field(format!("m_vecPlayerTeamData.{row:04}.m_iTeamSlot")),
            hero: field(format!("m_vecPlayerTeamData.{row:04}.m_hSelectedHero")),
        });
        let controller = schema.serializer_id("CDOTAPlayerController");
        self.controller_paths = ControllerPaths::resolve(schema, controller);
        self.controller_slots.clear();
    }

    pub fn observe_resource(&mut self, entity: &Entity, op: EntityOp) {
        if op.has(EntityOp::DELETED) {
            self.resource_handles.fill(None);
            return;
        }
        let valid = self.rows.iter().enumerate().filter_map(|(index, row)| {
            let team_slot = usize::try_from(read_integer(entity, &row.team_slot)?).ok()?;
            matches!(read_integer(entity, &row.team), Some(2 | 3)).then_some((index, team_slot))
        });
        let mut indices = [RESOURCE_ROWS; PLAYERS];
        for (pid, (index, slot)) in valid.take(PLAYERS).enumerate() {
            indices[pid] = index;
            self.team_slots[pid] = Some(slot);
        }
        // Partial scans refresh team slots but retain the last complete resource remap.
        if indices[PLAYERS - 1] != RESOURCE_ROWS {
            self.resource_indices = Some(indices);
        }
        self.resource_handles = std::array::from_fn(|index| {
            entity
                .state
                .get(self.rows[index].hero.as_ref()?)
                .and_then(as_unsigned32)
                .filter(|&value| value != NULL_HANDLE)
        });
    }

    /// Observe one player controller update and return `(player_slot, binding_changed)`.
    pub fn observe_controller(
        &mut self,
        schema: &SendTableSchema,
        entity: &Entity,
        op: EntityOp,
    ) -> (Option<usize>, bool) {
        if entity.serializer != self.controller_paths.serializer {
            self.controller_paths = ControllerPaths::resolve(schema, entity.serializer);
        }
        let identity = (entity.index, entity.serial);
        if op == EntityOp::UPDATED && !self.controller_paths.watches_update(entity) {
            if let Some(&cached_slot) = self.controller_slots.get(&identity) {
                let owns_slot = cached_slot.is_none_or(|s| {
                    self.controllers
                        .get(&s)
                        .is_some_and(|b| b.live_identity == Some(identity))
                });
                if owns_slot {
                    return (cached_slot, false);
                }
            }
        }
        let handle = self
            .controller_paths
            .assigned_hero
            .as_ref()
            .and_then(|path| entity.state.get(path))
            .and_then(as_unsigned32)
            .filter(|&h| h != NULL_HANDLE);
        let mut changed = false;
        // Multiple logical slots can temporarily reference the same controller as
        // its player ID changes. All such references observe its current handle.
        for binding in self.controllers.values_mut() {
            if binding.live_identity != Some(identity) {
                continue;
            }
            if op.has(EntityOp::CREATED) {
                // A create allocates a new entity even when both wire IDs are
                // reused. Existing slots retain the old object's final handle.
                binding.live_identity = None;
                changed = true;
            } else if binding.assigned_hero != handle {
                binding.assigned_hero = handle;
                changed = true;
            }
        }
        let slot = self
            .controller_paths
            .player_id
            .iter()
            .filter_map(|path| read_integer(entity, path))
            .find(|id| *id >= 0)
            .and_then(|id| usize::try_from(id).ok());
        if op.has(EntityOp::DELETED) {
            self.controller_slots.remove(&identity);
            if let Some(slot) = slot {
                changed |= self.controllers.remove(&slot).is_some();
            }
        } else {
            self.controller_slots.insert(identity, slot);
            if let Some(slot) = slot {
                let prev = self.controllers.insert(
                    slot,
                    ControllerBinding {
                        live_identity: Some(identity),
                        assigned_hero: handle,
                    },
                );
                if prev
                    .is_none_or(|b| b.live_identity != Some(identity) || b.assigned_hero != handle)
                {
                    changed = true;
                }
            }
        }
        (slot, changed)
    }

    pub fn resource_indices(&self) -> Option<[usize; PLAYERS]> {
        self.resource_indices
    }

    pub fn resource_index(&self, pid: usize) -> usize {
        self.resource_indices
            .as_ref()
            .and_then(|rows| rows.get(pid))
            .copied()
            .unwrap_or(pid)
    }

    pub fn team_slot(&self, pid: usize) -> usize {
        self.team_slots
            .get(pid)
            .copied()
            .flatten()
            .unwrap_or(pid % 5)
    }

    pub fn handle(&self, slot: usize) -> Option<u32> {
        self.controllers
            .get(&slot)
            .and_then(|binding| binding.assigned_hero)
            .or_else(|| {
                self.resource_handles
                    .get(self.resource_index(slot))
                    .copied()
                    .flatten()
            })
    }

    pub fn hero<'a>(&self, manager: &'a EntityManager, slot: usize) -> Option<&'a Entity> {
        let hero = manager.find_by_handle(self.handle(slot)?)?;
        hero.class_name.starts_with(HERO_PREFIX).then_some(hero)
    }
}
