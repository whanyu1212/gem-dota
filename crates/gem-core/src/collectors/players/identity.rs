//! Player hero selection and persistent combat-log names for one replay.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use crate::collectors::fields::read_integer;
use crate::collectors::visibility::{CanonicalHeroes, HERO_PREFIX, PLAYERS};
use crate::schema::{FieldPath, SendTableSchema, SerializerId};
use crate::state::combat_log::CombatLogEntry;
use crate::state::entities::{Entity, EntityManager, EntityOp, resolve_field};

#[derive(Clone, Copy, PartialEq, Eq)]
struct EntityRef {
    index: u32,
    serial: u32,
    class_id: i32,
}

impl From<&Entity> for EntityRef {
    fn from(entity: &Entity) -> Self {
        Self {
            index: entity.index,
            serial: entity.serial,
            class_id: entity.class_id,
        }
    }
}

impl EntityRef {
    fn resolve(self, manager: &EntityManager) -> Option<&Entity> {
        manager
            .find(self.index)
            .filter(|&entity| self == entity.into())
    }
}

/// Python keeps the last observed object when a different class takes over its slot.
enum TrackedEntity {
    Live(EntityRef),
    Detached(Box<Entity>),
}

impl TrackedEntity {
    fn resolve<'a>(&'a self, manager: &'a EntityManager) -> Option<&'a Entity> {
        match self {
            Self::Live(id) => id.resolve(manager),
            Self::Detached(entity) => Some(entity),
        }
    }

    fn is_live(&self, identity: EntityRef) -> bool {
        matches!(self, Self::Live(id) if *id == identity)
    }
}

#[derive(Default)]
pub(super) struct PlayerIdentity {
    canonical: CanonicalHeroes,
    player_fields: HashMap<SerializerId, [Option<FieldPath>; 2]>,
    heroes: BTreeMap<u32, TrackedEntity>,
    resource: Option<TrackedEntity>,
    teams: [Option<TrackedEntity>; 2],
    aliases: HashMap<Arc<str>, [String; 2]>,
    player_by_name: HashMap<String, usize>,
    name_updates: Vec<(String, usize)>,
    named_heroes: HashMap<usize, EntityRef>,
}

impl PlayerIdentity {
    pub(super) fn on_schema(&mut self, schema: &SendTableSchema) {
        self.canonical.on_schema(schema);
        self.player_fields = schema
            .serializers()
            .iter()
            .filter(|serializer| serializer.name.starts_with(HERO_PREFIX))
            .filter_map(|serializer| schema.serializer_id(&serializer.name))
            .map(|id| {
                (
                    id,
                    ["m_nPlayerID", "m_iPlayerID"].map(|name| resolve_field(schema, id, name)),
                )
            })
            .collect();
    }

    /// Apply identity updates and report whether the sampler should check this tick.
    pub(super) fn observe(
        &mut self,
        manager: &EntityManager,
        entity: &Entity,
        op: EntityOp,
    ) -> bool {
        let deleted = op.has(EntityOp::DELETED);
        let live = (!deleted).then(|| TrackedEntity::Live(entity.into()));
        match entity.class_name.as_ref() {
            "CDOTAGamerulesProxy" => {}
            "CDOTAPlayerController" => {
                let (slot, _) = self
                    .canonical
                    .observe_controller(manager.schema(), entity, op);
                return slot.is_some() && !deleted;
            }
            "CDOTA_PlayerResource" => {
                self.resource = live;
                self.canonical.observe_resource(entity, op);
            }
            "CDOTADataRadiant" | "CDOTA_DataRadiant" => self.teams[0] = live,
            "CDOTADataDire" | "CDOTA_DataDire" => self.teams[1] = live,
            class if class.starts_with(HERO_PREFIX) => {
                self.observe_hero(manager, entity, op);
            }
            _ => return false,
        }
        !deleted
    }

    /// Preserve an observed occupant across a CREATE without a preceding DELETE.
    pub(super) fn displace(&mut self, replacement: &Entity, displaced: Box<Entity>) {
        let binding = match displaced.class_name.as_ref() {
            "CDOTA_PlayerResource" => self.resource.as_mut(),
            "CDOTADataRadiant" | "CDOTA_DataRadiant" => self.teams[0].as_mut(),
            "CDOTADataDire" | "CDOTA_DataDire" => self.teams[1].as_mut(),
            class if class.starts_with(HERO_PREFIX) => self.heroes.get_mut(&replacement.index),
            _ => None,
        };
        if let Some(binding) = binding.filter(|binding| binding.is_live(displaced.as_ref().into()))
        {
            *binding = TrackedEntity::Detached(displaced);
        }
    }

    fn observe_hero(&mut self, manager: &EntityManager, entity: &Entity, op: EntityOp) {
        let identity = EntityRef::from(entity);
        if op.has(EntityOp::DELETED) {
            if self
                .heroes
                .get(&entity.index)
                .is_some_and(|old| old.is_live(identity))
            {
                self.heroes.remove(&entity.index);
            }
            // Combat-log names survive deletion, including the death of an enemy illusion.
            return;
        }
        if op.has(EntityOp::CREATED) {
            // A newly allocated hero may reuse both the index and the serial.
            self.named_heroes.retain(|_, old| old.index != entity.index);
        }
        self.heroes
            .insert(entity.index, TrackedEntity::Live(identity));
        let Some(pid) = self
            .player_ids(entity)
            .into_iter()
            .flatten()
            .find_map(|value| usize::try_from(value).ok())
        else {
            return;
        };
        let aliases = self
            .aliases
            .entry(entity.class_name.clone())
            .or_insert_with(|| hero_aliases(&entity.class_name));
        if self.named_heroes.get(&pid) == Some(&identity)
            && self.player_by_name.get(&aliases[0]) == Some(&pid)
        {
            return;
        }
        if let Some(handle) = self.canonical.handle(pid) {
            if !manager
                .find_by_handle(handle)
                .is_some_and(|hero| std::ptr::eq(hero, entity))
            {
                return;
            }
        } else if aliases
            .iter()
            .any(|name| self.player_by_name.contains_key(name))
        {
            return;
        }
        for alias in aliases {
            if self.player_by_name.insert(alias.clone(), pid) != Some(pid) {
                self.name_updates.push((alias.clone(), pid));
            }
        }
        self.named_heroes.insert(pid, identity);
    }

    fn player_ids(&self, hero: &Entity) -> [Option<i64>; 2] {
        hero.serializer
            .and_then(|id| self.player_fields.get(&id))
            .map(|fields| fields.each_ref().map(|field| read_integer(hero, field)))
            .unwrap_or_default()
    }

    fn snapshot_player(&self, hero: &Entity) -> Option<usize> {
        // A negative primary ID rejects this snapshot even with a valid secondary ID.
        usize::try_from(self.player_ids(hero).into_iter().flatten().next()?).ok()
    }

    /// Canonical handles take precedence in slot order. Fallback heroes compete by index.
    pub(super) fn selected<'a>(
        &'a self,
        manager: &'a EntityManager,
    ) -> BTreeMap<usize, &'a Entity> {
        let mut selected = BTreeMap::new();
        for hero in (0..PLAYERS).filter_map(|slot| self.canonical.hero(manager, slot)) {
            if let Some(pid) = self.snapshot_player(hero) {
                selected.insert(pid, hero);
            }
        }
        for hero in self.heroes.values().filter_map(|id| id.resolve(manager)) {
            if let Some(pid) = self.snapshot_player(hero) {
                selected.entry(pid).or_insert(hero);
            }
        }
        selected
    }

    pub(super) fn resource<'a>(&'a self, manager: &'a EntityManager) -> Option<&'a Entity> {
        self.resource.as_ref()?.resolve(manager)
    }

    pub(super) fn team_data<'a>(
        &'a self,
        manager: &'a EntityManager,
        team: Option<i64>,
    ) -> Option<&'a Entity> {
        self.teams[usize::from(team != Some(2))]
            .as_ref()?
            .resolve(manager)
    }

    pub(super) fn resource_indices(&self) -> Option<[usize; PLAYERS]> {
        self.canonical.resource_indices()
    }

    pub(super) fn resource_index(&self, pid: usize) -> usize {
        self.canonical.resource_index(pid)
    }

    pub(super) fn team_slot(&self, pid: usize) -> usize {
        self.canonical.team_slot(pid)
    }

    pub(super) fn hero_to_pid(&self, name: &str) -> Option<usize> {
        self.player_by_name
            .get(name)
            .or_else(|| self.player_by_name.get(&name.to_lowercase()))
            .copied()
    }

    pub(super) fn take_name_updates(&mut self) -> Vec<(String, usize)> {
        std::mem::take(&mut self.name_updates)
    }

    pub(super) fn source_to_pid(&self, entry: &CombatLogEntry) -> Option<usize> {
        let source = if entry.damage_source_name.is_empty() {
            &entry.attacker_name
        } else {
            &entry.damage_source_name
        };
        self.hero_to_pid(source)
    }
}

/// OpenDota registers both the class suffix and its word-separated combat-log spelling.
pub(in crate::collectors) fn hero_aliases(class_name: &str) -> [String; 2] {
    let ending = class_name.strip_prefix(HERO_PREFIX).unwrap_or_default();
    let mut separated = String::from("npc_dota_hero");
    for ch in ending.chars().filter(|&ch| ch != '_') {
        if ch.is_ascii_uppercase() {
            separated.push('_');
        }
        separated.push(ch);
    }
    [
        format!("npc_dota_hero_{}", ending.to_lowercase()),
        separated.to_lowercase(),
    ]
}

#[cfg(test)]
mod tests;
