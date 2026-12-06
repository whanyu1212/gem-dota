//! Interval hero names follow the last direct player-ID observation, including reconnects.

use std::collections::HashMap;
use std::sync::Arc;

use crate::collectors::fields::{read_integer, resolve};
use crate::collectors::players::hero_aliases;
use crate::schema::{FieldPath, SendTableSchema, SerializerId};
use crate::state::entities::{Entity, EntityOp};
use crate::state::string_table::StringTable;

struct HeroPaths {
    players: [Option<FieldPath>; 2],
    names: [Option<FieldPath>; 2],
}

struct NamedHero {
    serial: u32,
    class: Arc<str>,
    player: usize,
    name: Arc<str>,
    canonical: bool,
}

#[derive(Default)]
pub(super) struct HeroNames {
    paths: HashMap<SerializerId, HeroPaths>,
    heroes: HashMap<u32, NamedHero>,
    source_by_player: HashMap<usize, u32>,
    canonical: HashMap<(Arc<str>, usize, i64), Arc<str>>,
    fallbacks: HashMap<Arc<str>, Arc<str>>,
}

impl HeroNames {
    pub(super) fn on_schema(&mut self) {
        self.paths.clear();
    }

    pub(super) fn name(&self, player: usize) -> &str {
        self.source_by_player
            .get(&player)
            .and_then(|index| self.heroes.get(index))
            .map_or("", |hero| &hero.name)
    }

    pub(super) fn observe(
        &mut self,
        schema: &SendTableSchema,
        names: Option<&StringTable>,
        entity: &Entity,
        op: EntityOp,
    ) {
        if op.has(EntityOp::DELETED) {
            if self
                .heroes
                .get(&entity.index)
                .is_some_and(|old| old.serial == entity.serial)
            {
                self.remove(entity.index);
            }
            return;
        }
        let Some(serializer) = entity.serializer else {
            return;
        };
        let paths = self.paths.entry(serializer).or_insert_with(|| {
            let field = |name| resolve(entity, schema, name);
            HeroPaths {
                players: ["m_nPlayerID", "m_iPlayerID"].map(field),
                names: [
                    "m_pEntity.m_nameStringableIndex",
                    "m_pEntity.m_nameStringTableIndex",
                ]
                .map(field),
            }
        });
        let Some(player) = paths
            .players
            .iter()
            .filter_map(|path| read_integer(entity, path))
            .find_map(|value| usize::try_from(value).ok())
        else {
            return;
        };

        if let Some(old) = self.heroes.get_mut(&entity.index).filter(|old| {
            old.serial == entity.serial && old.class == entity.class_name && old.canonical
        }) {
            if old.player != player && self.source_by_player.get(&old.player) == Some(&entity.index)
            {
                self.source_by_player.remove(&old.player);
            }
            old.player = player;
            self.source_by_player.insert(player, entity.index);
            return;
        }
        let canonical = names.and_then(|table| {
            let index = paths
                .names
                .iter()
                .find_map(|path| read_integer(entity, path))?;
            let item = table.get(index)?;
            let key = (entity.class_name.clone(), table.index(), index);
            Some(
                self.canonical
                    .entry(key)
                    .or_insert_with(|| Arc::from(item.key.as_str()))
                    .clone(),
            )
        });
        let stable = canonical.is_some();
        let name = canonical.unwrap_or_else(|| {
            self.fallbacks
                .entry(entity.class_name.clone())
                .or_insert_with(|| {
                    let [_, fallback] = hero_aliases(&entity.class_name);
                    Arc::from(fallback)
                })
                .clone()
        });
        self.remove(entity.index);
        self.heroes.insert(
            entity.index,
            NamedHero {
                serial: entity.serial,
                class: entity.class_name.clone(),
                player,
                name,
                canonical: stable,
            },
        );
        self.source_by_player.insert(player, entity.index);
    }

    fn remove(&mut self, index: u32) {
        if let Some(old) = self.heroes.remove(&index) {
            if self.source_by_player.get(&old.player) == Some(&index) {
                self.source_by_player.remove(&old.player);
            }
        }
    }
}
