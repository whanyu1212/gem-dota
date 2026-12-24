//! Player hero selection and persistent combat-log names for one replay.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

#[cfg(test)]
use crate::collectors::fields::UNCOMPUTED_SIG;
use crate::collectors::fields::{read_integer, sig_mask, updated_hits_sig_with};
use crate::collectors::visibility::{CanonicalHeroes, HERO_PREFIX, PLAYERS};
use crate::schema::{FieldPath, SendTableSchema};
use crate::state::combat_log::CombatLogEntry;
use crate::state::entities::{Entity, EntityManager, EntityOp, resolve_field};

const DIRECT_PLAYERS: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EntityRef {
    pub(crate) index: u32,
    pub(crate) serial: u32,
    pub(crate) class_id: i32,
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
    pub(super) fn resolve(self, manager: &EntityManager) -> Option<&Entity> {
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

struct HeroSchemaInfo {
    class_name: Arc<str>,
    fields: [Option<FieldPath>; 2],
    pid_sig: u64,
    aliases: [String; 2],
}

#[derive(Clone, Copy)]
struct HeroObserveCache {
    identity: EntityRef,
    alias_generation: u64,
    canonical_generation: u64,
}

pub(in crate::collectors::players) struct SelectedHeroes<'a> {
    pub(super) slots: [Option<&'a Entity>; PLAYERS],
    extra: Vec<(usize, &'a Entity)>,
}

impl<'a> SelectedHeroes<'a> {
    #[inline]
    fn insert(&mut self, pid: usize, hero: &'a Entity) {
        if pid < PLAYERS {
            self.slots[pid] = Some(hero);
        } else {
            self.insert_extra(pid, hero);
        }
    }

    #[inline]
    fn insert_if_absent(&mut self, pid: usize, hero: &'a Entity) {
        if pid < PLAYERS {
            if self.slots[pid].is_none() {
                self.slots[pid] = Some(hero);
            }
        } else if !self.extra.iter().any(|(existing, _)| *existing == pid) {
            self.insert_extra(pid, hero);
        }
    }

    fn insert_extra(&mut self, pid: usize, hero: &'a Entity) {
        match self.extra.binary_search_by_key(&pid, |&(k, _)| k) {
            Ok(pos) => self.extra[pos].1 = hero,
            Err(pos) => self.extra.insert(pos, (pid, hero)),
        }
    }

    #[cfg(test)]
    pub(in crate::collectors::players) fn keys(&self) -> impl Iterator<Item = usize> + '_ {
        (0..PLAYERS)
            .filter(|&pid| self.slots[pid].is_some())
            .chain(self.extra.iter().map(|&(pid, _)| pid))
    }
}

impl<'a> IntoIterator for SelectedHeroes<'a> {
    type Item = (usize, &'a Entity);
    type IntoIter = std::iter::Chain<
        std::iter::FilterMap<
            std::iter::Enumerate<std::array::IntoIter<Option<&'a Entity>, PLAYERS>>,
            fn((usize, Option<&'a Entity>)) -> Option<(usize, &'a Entity)>,
        >,
        std::vec::IntoIter<(usize, &'a Entity)>,
    >;

    fn into_iter(self) -> Self::IntoIter {
        fn some_slot((pid, hero): (usize, Option<&Entity>)) -> Option<(usize, &Entity)> {
            hero.map(|h| (pid, h))
        }
        self.slots
            .into_iter()
            .enumerate()
            .filter_map(some_slot as fn(_) -> _)
            .chain(self.extra)
    }
}

#[cfg(test)]
impl<'a> std::ops::Index<&usize> for SelectedHeroes<'a> {
    type Output = &'a Entity;

    fn index(&self, pid: &usize) -> &Self::Output {
        if *pid < PLAYERS {
            if let Some(hero) = &self.slots[*pid] {
                return hero;
            }
        }
        self.extra
            .iter()
            .find(|(id, _)| id == pid)
            .map(|(_, hero)| hero)
            .expect("missing selected hero")
    }
}

#[derive(Default)]
pub(super) struct PlayerIdentity {
    hero_schemas: Vec<Option<HeroSchemaInfo>>,
    hero_cache: Vec<Option<HeroObserveCache>>,
    heroes: BTreeMap<u32, TrackedEntity>,
    resource: Option<TrackedEntity>,
    teams: [Option<TrackedEntity>; 2],
    aliases: HashMap<Arc<str>, [String; 2]>,
    player_by_name: HashMap<String, usize>,
    name_updates: Vec<(String, usize)>,
    direct_named_heroes: [Option<EntityRef>; DIRECT_PLAYERS],
    extra_named_heroes: HashMap<usize, EntityRef>,
    alias_generation: u64,
    has_extra_pid_hero: bool,
}

impl PlayerIdentity {
    pub(super) fn on_schema(&mut self, schema: &SendTableSchema) {
        self.hero_schemas.clear();
        self.hero_schemas
            .resize_with(schema.serializers().len(), || None);
        self.hero_cache.clear();
        for serializer in schema.serializers() {
            if !serializer.name.starts_with(HERO_PREFIX) {
                continue;
            }
            let Some(id) = schema.serializer_id(&serializer.name) else {
                continue;
            };
            let fields = ["m_nPlayerID", "m_iPlayerID"].map(|name| resolve_field(schema, id, name));
            let pid_sig = sig_mask(fields.iter().flatten());
            let aliases = hero_aliases(&serializer.name);
            self.hero_schemas[id.index()] = Some(HeroSchemaInfo {
                class_name: Arc::clone(&serializer.name),
                fields,
                pid_sig,
                aliases,
            });
        }
    }

    #[inline]
    fn named_hero(&self, pid: usize) -> Option<EntityRef> {
        if pid < DIRECT_PLAYERS {
            self.direct_named_heroes[pid]
        } else {
            self.extra_named_heroes.get(&pid).copied()
        }
    }

    #[inline]
    fn set_named_hero(&mut self, pid: usize, identity: EntityRef) {
        if pid < DIRECT_PLAYERS {
            self.direct_named_heroes[pid] = Some(identity);
        } else {
            self.extra_named_heroes.insert(pid, identity);
        }
    }

    /// Apply identity updates and report whether the sampler should check this tick.
    #[cfg(test)]
    pub(super) fn observe(
        &mut self,
        manager: &EntityManager,
        canonical: &CanonicalHeroes,
        controller_slot: Option<usize>,
        entity: &Entity,
        op: EntityOp,
    ) -> bool {
        self.observe_with_sig(
            manager,
            canonical,
            controller_slot,
            entity,
            op,
            UNCOMPUTED_SIG,
        )
    }

    pub(super) fn observe_with_sig(
        &mut self,
        manager: &EntityManager,
        canonical: &CanonicalHeroes,
        controller_slot: Option<usize>,
        entity: &Entity,
        op: EntityOp,
        path_sig: u64,
    ) -> bool {
        let deleted = op.has(EntityOp::DELETED);
        let live = (!deleted).then(|| TrackedEntity::Live(entity.into()));
        match entity.class_name.as_ref() {
            "CDOTAGamerulesProxy" => {}
            "CDOTAPlayerController" => return controller_slot.is_some() && !deleted,
            "CDOTA_PlayerResource" => {
                self.resource = live;
            }
            "CDOTADataRadiant" | "CDOTA_DataRadiant" => self.teams[0] = live,
            "CDOTADataDire" | "CDOTA_DataDire" => self.teams[1] = live,
            class if class.starts_with(HERO_PREFIX) => {
                self.observe_hero(manager, canonical, entity, op, path_sig);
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
            class if class.starts_with(HERO_PREFIX) => {
                if let Some(slot) = self.hero_cache.get_mut(replacement.index as usize) {
                    *slot = None;
                }
                self.heroes.get_mut(&replacement.index)
            }
            _ => None,
        };
        if let Some(binding) = binding.filter(|binding| binding.is_live(displaced.as_ref().into()))
        {
            *binding = TrackedEntity::Detached(displaced);
        }
    }

    #[inline]
    fn can_skip_hero_update(
        &self,
        canonical: &CanonicalHeroes,
        entity: &Entity,
        identity: EntityRef,
        schema_info: Option<&HeroSchemaInfo>,
        path_sig: u64,
    ) -> bool {
        let Some(cache) = self
            .hero_cache
            .get(entity.index as usize)
            .and_then(Option::as_ref)
        else {
            return false;
        };
        if cache.identity != identity
            || cache.alias_generation != self.alias_generation
            || cache.canonical_generation != canonical.generation()
        {
            return false;
        }
        let (Some(info), Some(updated)) = (schema_info, entity.state.updated_paths()) else {
            return false;
        };
        !updated_hits_sig_with(updated, path_sig, info.pid_sig)
            || !updated.iter().any(|path| {
                info.fields[0].as_ref() == Some(path) || info.fields[1].as_ref() == Some(path)
            })
    }

    fn clear_named_hero_index(&mut self, entity_index: u32) {
        let mut cleared = false;
        for slot in &mut self.direct_named_heroes {
            if slot.is_some_and(|old| old.index == entity_index) {
                *slot = None;
                cleared = true;
            }
        }
        let before_extra = self.extra_named_heroes.len();
        self.extra_named_heroes
            .retain(|_, old| old.index != entity_index);
        if cleared || self.extra_named_heroes.len() != before_extra {
            self.alias_generation = self.alias_generation.wrapping_add(1);
        }
    }

    fn record_hero_aliases(
        &mut self,
        manager: &EntityManager,
        canonical: &CanonicalHeroes,
        entity: &Entity,
        identity: EntityRef,
        pid: usize,
    ) {
        let schema_idx = entity.serializer.map(|id| id.index()).filter(|&i| {
            self.hero_schemas
                .get(i)
                .and_then(Option::as_ref)
                .is_some_and(|info| info.class_name == entity.class_name)
        });
        if schema_idx.is_none() && !self.aliases.contains_key(&entity.class_name) {
            self.aliases
                .insert(entity.class_name.clone(), hero_aliases(&entity.class_name));
        }
        let aliases = if let Some(idx) = schema_idx {
            &self.hero_schemas[idx]
                .as_ref()
                .expect("checked above")
                .aliases
        } else {
            &self.aliases[&entity.class_name]
        };
        if self.named_hero(pid) == Some(identity)
            && self.player_by_name.get(&aliases[0]) == Some(&pid)
        {
            return;
        }

        let canonical_ok = if let Some(handle) = canonical.handle(pid) {
            manager
                .find_by_handle(handle)
                .is_some_and(|hero| std::ptr::eq(hero, entity))
        } else {
            !aliases
                .iter()
                .any(|name| self.player_by_name.contains_key(name))
        };
        if !canonical_ok {
            return;
        }
        let aliases = aliases.clone();
        for alias in aliases {
            if self.player_by_name.insert(alias.clone(), pid) != Some(pid) {
                self.name_updates.push((alias, pid));
            }
        }
        self.set_named_hero(pid, identity);
        self.alias_generation = self.alias_generation.wrapping_add(1);
    }

    fn observe_hero(
        &mut self,
        manager: &EntityManager,
        canonical: &CanonicalHeroes,
        entity: &Entity,
        op: EntityOp,
        path_sig: u64,
    ) {
        let identity = EntityRef::from(entity);
        let idx = entity.index as usize;
        if op.has(EntityOp::DELETED) {
            if let Some(slot) = self.hero_cache.get_mut(idx) {
                *slot = None;
            }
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
        if op == EntityOp::UPDATED {
            let schema_info = entity
                .serializer
                .and_then(|id| self.hero_schemas.get(id.index()).and_then(Option::as_ref));
            if self.can_skip_hero_update(canonical, entity, identity, schema_info, path_sig) {
                return;
            }
        }
        if op.has(EntityOp::CREATED) {
            // A newly allocated hero may reuse both the index and the serial.
            self.clear_named_hero_index(entity.index);
        }
        if !self
            .heroes
            .get(&entity.index)
            .is_some_and(|existing| existing.is_live(identity))
        {
            self.heroes
                .insert(entity.index, TrackedEntity::Live(identity));
        }

        if let Some(pid) = self
            .player_ids(entity)
            .into_iter()
            .flatten()
            .find_map(|value| usize::try_from(value).ok())
        {
            if pid >= PLAYERS {
                self.has_extra_pid_hero = true;
            }
            self.record_hero_aliases(manager, canonical, entity, identity, pid);
        }
        if idx >= self.hero_cache.len() {
            self.hero_cache.resize_with(idx + 1, || None);
        }
        self.hero_cache[idx] = Some(HeroObserveCache {
            identity,
            alias_generation: self.alias_generation,
            canonical_generation: canonical.generation(),
        });
    }

    fn player_ids(&self, hero: &Entity) -> [Option<i64>; 2] {
        hero.serializer
            .and_then(|id| self.hero_schemas.get(id.index()).and_then(Option::as_ref))
            .map(|info| {
                info.fields
                    .each_ref()
                    .map(|field| read_integer(hero, field))
            })
            .unwrap_or_default()
    }

    fn snapshot_player(&self, hero: &Entity) -> Option<usize> {
        // A negative primary ID rejects this snapshot even with a valid secondary ID.
        usize::try_from(self.player_ids(hero).into_iter().flatten().next()?).ok()
    }

    /// Resolve controller handles in slot order, keyed by the hero's player ID.
    /// Inventory requires a canonical assignment and must never use a fallback illusion.
    pub(super) fn canonical_selection<'a>(
        &'a self,
        manager: &'a EntityManager,
        canonical: &CanonicalHeroes,
    ) -> SelectedHeroes<'a> {
        let mut selected = SelectedHeroes {
            slots: [None; PLAYERS],
            extra: Vec::new(),
        };
        for hero in (0..PLAYERS).filter_map(|slot| canonical.hero(manager, slot)) {
            if let Some(pid) = self.snapshot_player(hero) {
                selected.insert(pid, hero);
            }
        }
        selected
    }

    /// Canonical handles take precedence in slot order. Fallback heroes compete by index.
    pub(super) fn selected<'a>(
        &'a self,
        manager: &'a EntityManager,
        canonical: &CanonicalHeroes,
    ) -> SelectedHeroes<'a> {
        let mut selected = self.canonical_selection(manager, canonical);
        if self.has_extra_pid_hero || selected.slots.iter().any(Option::is_none) {
            for hero in self.heroes.values().filter_map(|id| id.resolve(manager)) {
                if let Some(pid) = self.snapshot_player(hero) {
                    selected.insert_if_absent(pid, hero);
                }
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

    // Packet histories cannot use detached entities retained for legacy snapshots.
    pub(super) fn team_sources(&self) -> [Option<EntityRef>; 3] {
        [&self.resource, &self.teams[0], &self.teams[1]].map(|source| match source {
            Some(TrackedEntity::Live(id)) => Some(*id),
            _ => None,
        })
    }

    pub(super) fn live_team_row<'a>(
        &self,
        manager: &'a EntityManager,
        canonical: &CanonicalHeroes,
        pid: usize,
        team: Option<i64>,
    ) -> Option<(&'a Entity, usize)> {
        let team = team?;
        let slot = canonical.observed_team_slot(pid, team)?;
        let [resource, radiant, dire] = self.team_sources();
        resource?.resolve(manager)?;
        let data = if team == 2 { radiant } else { dire };
        Some((data?.resolve(manager)?, slot))
    }

    pub(super) fn resource_indices(&self, canonical: &CanonicalHeroes) -> Option<[usize; PLAYERS]> {
        canonical.resource_indices()
    }

    pub(super) fn resource_index(&self, canonical: &CanonicalHeroes, pid: usize) -> usize {
        canonical.resource_index(pid)
    }

    pub(super) fn team_slot(&self, canonical: &CanonicalHeroes, pid: usize) -> usize {
        canonical.team_slot(pid)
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
