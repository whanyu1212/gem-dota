//! Live hero state and team economy for the player sampler.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

static EMPTY_STR: LazyLock<Arc<str>> = LazyLock::new(|| Arc::from(""));

use super::cells::CELL_SIZE;
use super::identity::hero_aliases;
use crate::collectors::fields::{as_coordinate, as_unsigned32, read_integer, resolve};
use crate::collectors::gold_ledger::team_slot_field;
use crate::schema::{FieldPath, SendTableSchema, SerializerId};
use crate::state::entities::{Entity, EntityManager};
use crate::state::string_table::StringTable;

const ITEM_SLOTS: usize = 17;
const ABILITY_SLOTS: usize = 32;
const NULL_HANDLE: u32 = 0xff_ffff;

type Path = Option<FieldPath>;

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
    abilities: [[Path; 2]; ABILITY_SLOTS],
    items: [Path; ITEM_SLOTS],
}

impl HeroPaths {
    fn new(schema: &SendTableSchema, entity: &Entity) -> Self {
        let field = |name: &str| resolve(entity, schema, name);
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
            abilities: std::array::from_fn(|slot| {
                ["m_hAbilities", "m_vecAbilities"].map(|name| field(&format!("{name}.{slot:04}")))
            }),
            items: std::array::from_fn(|slot| field(&format!("m_hItems.{slot:04}"))),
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
    paths: HashMap<Option<SerializerId>, [Path; 3]>,
}

impl NamedEntities {
    fn fields(&mut self, schema: &SendTableSchema, entity: &Entity) -> &[Path; 3] {
        self.paths.entry(entity.serializer).or_insert_with(|| {
            [
                "m_pEntity.m_nameStringTableIndex",
                "m_pEntity.m_nameStringableIndex",
                "m_iLevel",
            ]
            .map(|name| resolve(entity, schema, name))
        })
    }

    fn name<'a>(
        fields: &[Path; 3],
        entity: &Entity,
        names: &'a StringTable,
    ) -> Option<&'a Arc<str>> {
        // The older spelling is used only if the modern field has no integer value.
        let index =
            read_integer(entity, &fields[0]).or_else(|| read_integer(entity, &fields[1]))?;
        if index < 0 {
            return None;
        }
        names.get(index).map(|entry| &entry.key)
    }

    fn abilities(
        &mut self,
        manager: &EntityManager,
        names: &StringTable,
        hero: &Entity,
        slots: &[[Path; 2]],
    ) -> Vec<(Arc<str>, i64)> {
        let mut learned: Vec<(Arc<str>, i64)> = Vec::new();
        for [modern, legacy] in slots {
            let handle = read_u32(hero, modern).or_else(|| read_u32(hero, legacy));
            let Some(ability) = resolve_handle(manager, handle) else {
                continue;
            };
            let fields = self.fields(manager.schema(), ability);
            let Some(level) = read_integer(ability, &fields[2]).filter(|level| *level > 0) else {
                continue;
            };
            let Some(name) = Self::name(fields, ability, names).filter(|name| !name.is_empty())
            else {
                continue;
            };
            if let Some((_, previous)) = learned
                .iter_mut()
                .find(|(key, _)| key.as_ref() == name.as_ref())
            {
                *previous = level;
            } else {
                learned.push((Arc::clone(name), level));
            }
        }
        learned
    }
}

fn resolve_handle(manager: &EntityManager, handle: Option<u32>) -> Option<&Entity> {
    manager.find_by_handle(handle.filter(|handle| *handle != NULL_HANDLE)?)
}

#[derive(Default)]
pub(super) struct SnapshotReader {
    hero_paths: HashMap<Option<SerializerId>, HeroPaths>,
    named: NamedEntities,
    fallback_names: HashMap<Arc<str>, Arc<str>>,
    team_paths: HashMap<(Option<SerializerId>, usize), [Path; 7]>,
    resource_levels: HashMap<(Option<SerializerId>, usize), Path>,
}

impl SnapshotReader {
    fn hero_paths(&mut self, schema: &SendTableSchema, hero: &Entity) -> &HeroPaths {
        self.hero_paths
            .entry(hero.serializer)
            .or_insert_with(|| HeroPaths::new(schema, hero))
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

    pub(super) fn hero_name(
        &mut self,
        schema: &SendTableSchema,
        names: Option<&StringTable>,
        hero: &Entity,
    ) -> Option<Arc<str>> {
        let names = names?;
        NamedEntities::name(self.named.fields(schema, hero), hero, names).map(Arc::clone)
    }

    fn fallback_hero_name(&mut self, class_name: &Arc<str>) -> Arc<str> {
        self.fallback_names
            .entry(Arc::clone(class_name))
            .or_insert_with(|| {
                let [_, fallback] = hero_aliases(class_name);
                Arc::from(fallback)
            })
            .clone()
    }

    pub(super) fn build(
        &mut self,
        manager: &EntityManager,
        names: Option<&StringTable>,
        hero: &Entity,
        tick: u32,
        player_id: usize,
    ) -> PlayerSnapshot {
        let schema = manager.schema();
        let npc_name = self
            .hero_name(schema, names, hero)
            .unwrap_or_else(|| self.fallback_hero_name(&hero.class_name));
        let paths = self
            .hero_paths
            .entry(hero.serializer)
            .or_insert_with(|| HeroPaths::new(schema, hero));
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
            ability_levels: names
                .map(|table| self.named.abilities(manager, table, hero, &paths.abilities))
                .unwrap_or_default(),
            ..Default::default()
        }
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
        let schema = manager.schema();
        let paths = self
            .hero_paths
            .entry(hero.serializer)
            .or_insert_with(|| HeroPaths::new(schema, hero));
        paths
            .items
            .iter()
            .enumerate()
            .filter_map(|(slot, path)| {
                let item = resolve_handle(manager, read_u32(hero, path))?;
                let name = NamedEntities::name(self.named.fields(schema, item), item, names)?;
                (!name.is_empty()).then(|| (slot, Arc::clone(name)))
            })
            .collect()
    }

    fn team_fields(&mut self, schema: &SendTableSchema, team: &Entity, slot: usize) -> &[Path; 7] {
        self.team_paths
            .entry((team.serializer, slot))
            .or_insert_with(|| {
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
            })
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
            let path = self
                .resource_levels
                .entry((resource.serializer, resource_row))
                .or_insert_with(|| {
                    resolve(
                        resource,
                        schema,
                        &format!("m_vecPlayerTeamData.{resource_row:04}.m_iLevel"),
                    )
                });
            if let Some(level) = read_integer(resource, path).filter(|&level| level > 0) {
                snap.level = level;
            }
        }
    }
}

#[cfg(test)]
mod tests;
