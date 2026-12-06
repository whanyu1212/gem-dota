//! Canonical hero handles only. The PlayerResource row scan follows OpenDota's Parse.java.

use super::{Entity, EntityManager, EntityOp, FieldPath, Identity, SendTableSchema};
use crate::collectors::fields::{as_unsigned32, integer, read_integer};
use crate::state::entities::resolve_field;

pub(super) const PLAYERS: usize = 10;
pub(super) const HERO_PREFIX: &str = "CDOTA_Unit_Hero_";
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
pub(super) struct CanonicalHeroes {
    controllers: [ControllerBinding; PLAYERS],
    resource_handles: [Option<u32>; PLAYERS],
    resource_indices: Option<[usize; PLAYERS]>,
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
    }

    pub fn observe_resource(&mut self, entity: &Entity, op: EntityOp) {
        if op.has(EntityOp::DELETED) {
            self.resource_handles.fill(None);
            return;
        }
        let mut valid = self.rows.iter().enumerate().filter_map(|(i, row)| {
            (matches!(read_integer(entity, &row.team), Some(2 | 3))
                && read_integer(entity, &row.team_slot).is_some_and(|slot| slot >= 0))
            .then_some(i)
        });
        // Only adopt a coach-aware remap after all ten logical slots resolve.
        let indices = std::array::from_fn(|_| valid.next().unwrap_or(RESOURCE_ROWS));
        if indices[PLAYERS - 1] != RESOURCE_ROWS {
            self.resource_indices = Some(indices);
        }
        self.resource_handles = std::array::from_fn(|slot| {
            let index = self.resource_indices.map_or(slot, |rows| rows[slot]);
            entity
                .state
                .get(self.rows[index].hero.as_ref()?)
                .and_then(as_unsigned32)
                .filter(|&value| value != NULL_HANDLE)
        });
    }

    pub fn observe_controller(&mut self, schema: &SendTableSchema, entity: &Entity, op: EntityOp) {
        let identity = (entity.index, entity.serial);
        let handle = entity
            .get(schema, "m_hAssignedHero")
            .and_then(as_unsigned32)
            .filter(|&h| h != NULL_HANDLE);
        // Multiple logical slots can temporarily reference the same controller as
        // its player ID changes. All such references observe its current handle.
        for binding in &mut self.controllers {
            if binding.live_identity != Some(identity) {
                continue;
            }
            if op.has(EntityOp::CREATED) {
                // A create allocates a new entity even when both wire IDs are
                // reused. Existing slots retain the old object's final handle.
                binding.live_identity = None;
            } else {
                binding.assigned_hero = handle;
            }
        }
        let slot = ["m_nPlayerID", "m_iPlayerID"]
            .iter()
            .filter_map(|name| integer(entity, schema, name))
            .find(|id| *id >= 0)
            .and_then(|id| usize::try_from(id).ok());
        if let Some(binding) = slot.and_then(|slot| self.controllers.get_mut(slot)) {
            *binding = if op.has(EntityOp::DELETED) {
                ControllerBinding::default()
            } else {
                ControllerBinding {
                    live_identity: Some(identity),
                    assigned_hero: handle,
                }
            };
        }
    }

    pub fn hero<'a>(&self, manager: &'a EntityManager, slot: usize) -> Option<&'a Entity> {
        let assigned = self.controllers[slot].assigned_hero;
        let hero = manager.find_by_handle(assigned.or(self.resource_handles[slot])?)?;
        hero.class_name.starts_with(HERO_PREFIX).then_some(hero)
    }
}
