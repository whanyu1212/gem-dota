//! Live hero state and team economy for the player sampler.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

static EMPTY_STR: LazyLock<Arc<str>> = LazyLock::new(|| Arc::from(""));

use super::cells::CELL_SIZE;
use super::identity::hero_aliases;
use crate::collectors::fields::{
    EntityNamesCache, as_coordinate, as_unsigned32, read_integer, resolve,
};
use crate::collectors::gold_ledger::team_slot_field;
use crate::schema::{FieldPath, SendTableSchema, SerializerId};
use crate::state::entities::{Entity, EntityManager};
use crate::state::string_table::StringTable;

pub(super) const ITEM_SLOTS: usize = 17;
pub(super) const ABILITY_SLOTS: usize = 32;
const TEAM_SLOTS: usize = 5;
const RESOURCE_ROWS: usize = 30;
pub(super) const NULL_HANDLE: u32 = 0xff_ffff;

type Path = Option<FieldPath>;

#[inline]
fn serializer_slot(id: Option<SerializerId>) -> usize {
    id.map_or(0, |id| id.index() + 1)
}

enum AbilitySlotPath {
    Missing,
    One(FieldPath),
    Both(FieldPath, FieldPath),
}

/// One sampled player, with economy and cumulative combat totals as of this tick.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayerSnapshot {
    pub tick: u32,
    pub player_id: usize,
    pub npc_name: Arc<str>,
    pub team: i64,
    pub level: i64,
    pub xp: i64,
    pub gold: i64,
    pub net_worth: i64,
    pub lh: i64,
    pub dn: i64,
    pub hp: i64,
    pub max_hp: i64,
    pub mana: f64,
    pub max_mana: f64,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub total_earned_gold: i64,
    pub total_earned_xp: i64,
    pub game_time_s: Option<i64>,
    pub life_state: i64,
    /// Learned abilities in first slot occurrence order, with their last observed level.
    pub ability_levels: Vec<(Arc<str>, i64)>,
    pub total_hero_damage: i64,
    pub total_hero_healing: i64,
    pub total_deaths: i64,
    pub total_stuns: f64,
    /// Occupied slots in ascending order, including backpack and stash on dense samples.
    pub items: Vec<(usize, Arc<str>)>,
}

impl Default for PlayerSnapshot {
    fn default() -> Self {
        Self {
            tick: 0,
            player_id: 0,
            npc_name: Arc::clone(&EMPTY_STR),
            team: 0,
            level: 0,
            xp: 0,
            gold: 0,
            net_worth: 0,
            lh: 0,
            dn: 0,
            hp: 0,
            max_hp: 0,
            mana: 0.0,
            max_mana: 0.0,
            x: None,
            y: None,
            total_earned_gold: 0,
            total_earned_xp: 0,
            game_time_s: None,
            life_state: 0,
            ability_levels: Vec::new(),
            total_hero_damage: 0,
            total_hero_healing: 0,
            total_deaths: 0,
            total_stuns: 0.0,
            items: Vec::new(),
        }
    }
}

impl AbilitySlotPath {
    fn handle(&self, hero: &Entity) -> Option<u32> {
        match self {
            Self::Missing => None,
            Self::One(path) => entity_u32(hero, path),
            Self::Both(modern, legacy) => {
                entity_u32(hero, modern).or_else(|| entity_u32(hero, legacy))
            }
        }
    }
}

struct HeroPaths {
    team: Path,
    level: Path,
    xp: Path,
    hp: Path,
    max_hp: Path,
    mana: Path,
    max_mana: Path,
    lh: Path,
    dn: Path,
    life_state: Path,
    position: [Path; 4],
    abilities: Vec<AbilitySlotPath>,
    items: [Path; ITEM_SLOTS],
    fallback: Option<(Arc<str>, Arc<str>)>,
}

impl HeroPaths {
    fn new(schema: &SendTableSchema, entity: &Entity) -> Self {
        let field = |name: &str| resolve(entity, schema, name);
        let fallback = entity.serializer.map(|_| {
            let [_, fallback] = hero_aliases(&entity.class_name);
            (Arc::clone(&entity.class_name), Arc::from(fallback))
        });
        let abilities = (0..ABILITY_SLOTS)
            .map(|slot| {
                let modern = field(&format!("m_hAbilities.{slot:04}"));
                let legacy = field(&format!("m_vecAbilities.{slot:04}"));
                match (modern, legacy) {
                    (Some(m), Some(l)) => AbilitySlotPath::Both(m, l),
                    (Some(m), None) | (None, Some(m)) => AbilitySlotPath::One(m),
                    (None, None) => AbilitySlotPath::Missing,
                }
            })
            .collect();
        Self {
            team: field("m_iTeamNum"),
            level: field("m_nCurrentLevel"),
            xp: field("m_iCurrentXP"),
            hp: field("m_iHealth"),
            max_hp: field("m_iMaxHealth"),
            mana: field("m_flMana"),
            max_mana: field("m_flMaxMana"),
            lh: field("m_iLastHitCount"),
            dn: field("m_iDenies"),
            life_state: field("m_lifeState"),
            position: [
                "CBodyComponent.m_cellX",
                "CBodyComponent.m_cellY",
                "CBodyComponent.m_vecX",
                "CBodyComponent.m_vecY",
            ]
            .map(field),
            abilities,
            items: std::array::from_fn(|slot| field(&format!("m_hItems.{slot:04}"))),
            fallback,
        }
    }

    fn position(&self, hero: &Entity) -> Option<(f64, f64)> {
        let [cx, cy, vx, vy] = &self.position;
        Some((
            f64::from(read_u32(hero, cx)?) * CELL_SIZE + read_float(hero, vx)?,
            f64::from(read_u32(hero, cy)?) * CELL_SIZE + read_float(hero, vy)?,
        ))
    }
}

fn read_float(entity: &Entity, path: &Path) -> Option<f64> {
    entity.state.get(path.as_ref()?).and_then(as_coordinate)
}

fn read_u32(entity: &Entity, path: &Path) -> Option<u32> {
    entity.state.get(path.as_ref()?).and_then(as_unsigned32)
}

#[derive(Default)]
struct NamedEntities {
    paths: Vec<Option<[Path; 3]>>,
    table_cache: EntityNamesCache,
}

impl NamedEntities {
    fn fields_and_cache(
        &mut self,
        schema: &SendTableSchema,
        entity: &Entity,
    ) -> (&[Path; 3], &mut EntityNamesCache) {
        let slot = serializer_slot(entity.serializer);
        if slot >= self.paths.len() {
            self.paths.resize_with(slot + 1, || None);
        }
        let fields = self.paths[slot].get_or_insert_with(|| {
            [
                "m_pEntity.m_nameStringTableIndex",
                "m_pEntity.m_nameStringableIndex",
                "m_iLevel",
            ]
            .map(|name| resolve(entity, schema, name))
        });
        (fields, &mut self.table_cache)
    }

    fn name(
        fields: &[Path; 3],
        entity: &Entity,
        names: &StringTable,
        cache: &mut EntityNamesCache,
    ) -> Option<Arc<str>> {
        // The older spelling is used only if the modern field has no integer value.
        let index =
            read_integer(entity, &fields[0]).or_else(|| read_integer(entity, &fields[1]))?;
        if index < 0 {
            return None;
        }
        cache.get(names, index)
    }

    fn abilities(
        &mut self,
        manager: &EntityManager,
        names: &StringTable,
        hero: &Entity,
        slots: &[AbilitySlotPath],
    ) -> Vec<(Arc<str>, i64)> {
        let mut learned: Vec<(Arc<str>, i64)> = Vec::with_capacity(8);
        for slot in slots {
            let handle = slot.handle(hero);
            let Some(ability) = resolve_handle(manager, handle) else {
                continue;
            };
            let (fields, cache) = self.fields_and_cache(manager.schema(), ability);
            let Some(level) = read_integer(ability, &fields[2]).filter(|level| *level > 0) else {
                continue;
            };
            let Some(name) =
                Self::name(fields, ability, names, cache).filter(|name| !name.is_empty())
            else {
                continue;
            };
            if let Some((_, previous)) = learned
                .iter_mut()
                .find(|(key, _)| key.as_ref() == name.as_ref())
            {
                *previous = level;
            } else {
                learned.push((name, level));
            }
        }
        learned
    }
}

#[inline]
fn entity_u32(entity: &Entity, path: &FieldPath) -> Option<u32> {
    entity.state.get(path).and_then(as_unsigned32)
}

fn resolve_handle(manager: &EntityManager, handle: Option<u32>) -> Option<&Entity> {
    manager.find_by_handle(handle.filter(|handle| *handle != NULL_HANDLE)?)
}

#[derive(Default)]
pub(in crate::collectors) struct SnapshotReader {
    hero_paths: Vec<Option<HeroPaths>>,
    named: NamedEntities,
    fallback_names: HashMap<Arc<str>, Arc<str>>,
    team_paths: Vec<Option<[Option<[Path; 7]>; TEAM_SLOTS]>>,
    extra_team_paths: HashMap<(Option<SerializerId>, usize), [Path; 7]>,
    resource_levels: Vec<Option<[Option<Path>; RESOURCE_ROWS]>>,
    extra_resource_levels: HashMap<(Option<SerializerId>, usize), Path>,
}

impl SnapshotReader {
    fn ensure_hero_paths(&mut self, schema: &SendTableSchema, hero: &Entity) -> usize {
        let slot = serializer_slot(hero.serializer);
        if slot >= self.hero_paths.len() {
            self.hero_paths.resize_with(slot + 1, || None);
        }
        if self.hero_paths[slot].is_none() {
            self.hero_paths[slot] = Some(HeroPaths::new(schema, hero));
        }
        slot
    }

    fn hero_paths(&mut self, schema: &SendTableSchema, hero: &Entity) -> &HeroPaths {
        let slot = self.ensure_hero_paths(schema, hero);
        self.hero_paths[slot].as_ref().expect("populated above")
    }

    pub(super) fn position(
        &mut self,
        schema: &SendTableSchema,
        hero: &Entity,
    ) -> Option<(f64, f64)> {
        self.hero_paths(schema, hero).position(hero)
    }

    pub(super) fn life_state(&mut self, schema: &SendTableSchema, hero: &Entity) -> Option<i64> {
        read_integer(hero, &self.hero_paths(schema, hero).life_state)
    }

    pub(super) fn team(&mut self, schema: &SendTableSchema, hero: &Entity) -> Option<i64> {
        read_integer(hero, &self.hero_paths(schema, hero).team)
    }

    pub(super) fn entity_name(
        &mut self,
        schema: &SendTableSchema,
        names: Option<&StringTable>,
        hero: &Entity,
    ) -> Option<Arc<str>> {
        let names = names?;
        let (fields, cache) = self.named.fields_and_cache(schema, hero);
        NamedEntities::name(fields, hero, names, cache)
    }

    pub(super) fn snapshot_name(
        &mut self,
        schema: &SendTableSchema,
        names: Option<&StringTable>,
        hero: &Entity,
    ) -> Arc<str> {
        self.entity_name(schema, names, hero).unwrap_or_else(|| {
            self.fallback_hero_name(&hero.class_name, serializer_slot(hero.serializer))
        })
    }

    pub(super) fn ability_handles(
        &mut self,
        schema: &SendTableSchema,
        hero: &Entity,
    ) -> [Option<u32>; ABILITY_SLOTS] {
        let paths = &self.hero_paths(schema, hero).abilities;
        std::array::from_fn(|i| paths[i].handle(hero).filter(|&h| h != NULL_HANDLE))
    }

    pub(super) fn item_handles(
        &mut self,
        schema: &SendTableSchema,
        hero: &Entity,
    ) -> [Option<u32>; ITEM_SLOTS] {
        self.hero_paths(schema, hero)
            .items
            .each_ref()
            .map(|path| read_u32(hero, path))
    }

    fn fallback_hero_name(&mut self, class_name: &Arc<str>, serializer_slot: usize) -> Arc<str> {
        if let Some((cached_class, name)) = self
            .hero_paths
            .get(serializer_slot)
            .and_then(Option::as_ref)
            .and_then(|paths| paths.fallback.as_ref())
        {
            if cached_class == class_name {
                return Arc::clone(name);
            }
        }
        self.fallback_names
            .entry(Arc::clone(class_name))
            .or_insert_with(|| {
                let [_, fallback] = hero_aliases(class_name);
                Arc::from(fallback)
            })
            .clone()
    }

    #[cfg(test)]
    pub(super) fn build(
        &mut self,
        manager: &EntityManager,
        names: Option<&StringTable>,
        hero: &Entity,
        tick: u32,
        player_id: usize,
    ) -> PlayerSnapshot {
        self.build_with_items(manager, names, hero, tick, player_id, false)
    }

    pub(super) fn build_with_items(
        &mut self,
        manager: &EntityManager,
        names: Option<&StringTable>,
        hero: &Entity,
        tick: u32,
        player_id: usize,
        include_items: bool,
    ) -> PlayerSnapshot {
        let schema = manager.schema();
        let hero_slot = self.ensure_hero_paths(schema, hero);
        let npc_name = self.snapshot_name(schema, names, hero);
        let ability_levels = names
            .map(|table| {
                let paths = self.hero_paths[hero_slot]
                    .as_ref()
                    .expect("populated above");
                self.named.abilities(manager, table, hero, &paths.abilities)
            })
            .unwrap_or_default();
        let items = if include_items {
            names
                .map(|table| self.read_items(manager, table, hero, hero_slot))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let paths = self.hero_paths[hero_slot]
            .as_ref()
            .expect("populated above");
        let int = |path| read_integer(hero, path).unwrap_or_default();
        let mana = |path| {
            read_float(hero, path)
                .filter(|&v| v != 0.0)
                .unwrap_or_default()
        };
        let (x, y) = paths.position(hero).unzip();
        PlayerSnapshot {
            tick,
            player_id,
            npc_name,
            x,
            y,
            team: int(&paths.team),
            level: int(&paths.level),
            xp: int(&paths.xp),
            hp: int(&paths.hp),
            max_hp: int(&paths.max_hp),
            mana: mana(&paths.mana),
            max_mana: mana(&paths.max_mana),
            lh: int(&paths.lh),
            dn: int(&paths.dn),
            life_state: int(&paths.life_state),
            ability_levels,
            items,
            ..Default::default()
        }
    }

    fn read_items(
        &mut self,
        manager: &EntityManager,
        names: &StringTable,
        hero: &Entity,
        hero_slot: usize,
    ) -> Vec<(usize, Arc<str>)> {
        let schema = manager.schema();
        let paths = self.hero_paths[hero_slot]
            .as_ref()
            .expect("populated above");
        let mut items = Vec::with_capacity(6);
        for (slot, path) in paths.items.iter().enumerate() {
            let Some(item) = resolve_handle(manager, read_u32(hero, path)) else {
                continue;
            };
            let (fields, cache) = self.named.fields_and_cache(schema, item);
            if let Some(name) =
                NamedEntities::name(fields, item, names, cache).filter(|n| !n.is_empty())
            {
                items.push((slot, name));
            }
        }
        items
    }

    pub(super) fn inventory(
        &mut self,
        manager: &EntityManager,
        names: Option<&StringTable>,
        hero: &Entity,
    ) -> Vec<(usize, Arc<str>)> {
        let Some(names) = names else {
            return Vec::new();
        };
        let hero_slot = self.ensure_hero_paths(manager.schema(), hero);
        self.read_items(manager, names, hero, hero_slot)
    }

    fn team_fields(&mut self, schema: &SendTableSchema, team: &Entity, slot: usize) -> &[Path; 7] {
        let build = || {
            [
                "m_iNetWorth",
                "m_iTotalEarnedGold",
                "m_iTotalEarnedXP",
                "m_iLastHitCount",
                "m_iDenyCount",
                "m_iReliableGold",
                "m_iUnreliableGold",
            ]
            .map(|name| resolve(team, schema, &team_slot_field(slot, name)))
        };
        if slot < TEAM_SLOTS {
            let s_idx = serializer_slot(team.serializer);
            if s_idx >= self.team_paths.len() {
                self.team_paths.resize_with(s_idx + 1, || None);
            }
            let by_slot =
                self.team_paths[s_idx].get_or_insert_with(|| std::array::from_fn(|_| None));
            by_slot[slot].get_or_insert_with(build)
        } else {
            self.extra_team_paths
                .entry((team.serializer, slot))
                .or_insert_with(build)
        }
    }

    pub(super) fn total_earned_xp(
        &mut self,
        schema: &SendTableSchema,
        team: &Entity,
        team_slot: usize,
    ) -> Option<i64> {
        read_integer(team, &self.team_fields(schema, team, team_slot)[2])
    }

    pub(super) fn overlay(
        &mut self,
        snap: &mut PlayerSnapshot,
        schema: &SendTableSchema,
        team: Option<&Entity>,
        team_slot: usize,
        resource: Option<&Entity>,
        resource_row: usize,
    ) {
        if let Some(team) = team {
            let [nw, gold, xp, lh, dn, reliable, unreliable] =
                self.team_fields(schema, team, team_slot);
            for (out, path) in [
                (&mut snap.net_worth, nw),
                (&mut snap.total_earned_gold, gold),
                (&mut snap.total_earned_xp, xp),
                (&mut snap.lh, lh),
                (&mut snap.dn, dn),
            ] {
                if let Some(value) = read_integer(team, path).filter(|&value| value > 0) {
                    *out = value;
                }
            }
            snap.gold = read_integer(team, reliable).unwrap_or_default()
                + read_integer(team, unreliable).unwrap_or_default();
        }
        if let Some(resource) = resource {
            let resolve_row = || {
                resolve(
                    resource,
                    schema,
                    &format!("m_vecPlayerTeamData.{resource_row:04}.m_iLevel"),
                )
            };
            let path = if resource_row < RESOURCE_ROWS {
                let s_idx = serializer_slot(resource.serializer);
                if s_idx >= self.resource_levels.len() {
                    self.resource_levels.resize_with(s_idx + 1, || None);
                }
                let by_row = self.resource_levels[s_idx]
                    .get_or_insert_with(|| std::array::from_fn(|_| None));
                by_row[resource_row].get_or_insert_with(resolve_row)
            } else {
                self.extra_resource_levels
                    .entry((resource.serializer, resource_row))
                    .or_insert_with(resolve_row)
            };
            if let Some(level) = read_integer(resource, path).filter(|&level| level > 0) {
                snap.level = level;
            }
        }
    }
}

#[cfg(test)]
mod tests;
