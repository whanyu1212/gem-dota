//! Interval hero names follow the last direct player-ID observation, including reconnects.

use std::collections::HashMap;
use std::sync::Arc;

use crate::collectors::fields::{
    EntityNamesCache, read_integer, resolve, sig_mask, updated_hits_sig_with,
};
use crate::collectors::players::hero_aliases;
use crate::schema::{FieldPath, SendTableSchema};
use crate::state::entities::{Entity, EntityOp};
use crate::state::string_table::{StringTable, StringTables};

const DIRECT_PLAYERS: usize = 32;

#[derive(Clone, Copy)]
pub(in crate::collectors) enum EntityNamesSource<'a> {
    #[cfg(test)]
    None,
    #[cfg(test)]
    Table(&'a StringTable),
    Tables(&'a StringTables),
}

impl<'a> EntityNamesSource<'a> {
    fn resolve(self) -> Option<&'a StringTable> {
        match self {
            #[cfg(test)]
            Self::None => None,
            #[cfg(test)]
            Self::Table(table) => Some(table),
            Self::Tables(tables) => tables.by_name("EntityNames"),
        }
    }
}

struct HeroPaths {
    players: [Option<FieldPath>; 2],
    names: [Option<FieldPath>; 2],
    pid_sig: u64,
    fallback_class: Arc<str>,
    fallback: Arc<str>,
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
    paths: Vec<Option<HeroPaths>>,
    heroes: Vec<Option<NamedHero>>,
    direct_by_player: [Option<u32>; DIRECT_PLAYERS],
    extra_by_player: HashMap<usize, u32>,
    entity_names: EntityNamesCache,
    extra_fallbacks: HashMap<Arc<str>, Arc<str>>,
}

impl HeroNames {
    pub(super) fn on_schema(&mut self) {
        self.paths.clear();
    }

    pub(super) fn name(&self, player: usize) -> &str {
        self.source_index(player)
            .and_then(|index| self.heroes.get(index as usize).and_then(Option::as_ref))
            .map_or("", |hero| &hero.name)
    }

    #[inline]
    fn source_index(&self, player: usize) -> Option<u32> {
        if player < DIRECT_PLAYERS {
            self.direct_by_player[player]
        } else {
            self.extra_by_player.get(&player).copied()
        }
    }

    #[inline]
    fn set_source(&mut self, player: usize, entity_index: u32) {
        if player < DIRECT_PLAYERS {
            self.direct_by_player[player] = Some(entity_index);
        } else {
            self.extra_by_player.insert(player, entity_index);
        }
    }

    #[inline]
    fn clear_source_if(&mut self, player: usize, entity_index: u32) {
        if player < DIRECT_PLAYERS {
            if self.direct_by_player[player] == Some(entity_index) {
                self.direct_by_player[player] = None;
            }
        } else if self.extra_by_player.get(&player) == Some(&entity_index) {
            self.extra_by_player.remove(&player);
        }
    }

    pub(super) fn observe_with_sig(
        &mut self,
        schema: &SendTableSchema,
        names: EntityNamesSource<'_>,
        entity: &Entity,
        op: EntityOp,
        path_sig: u64,
    ) {
        let hero_slot = entity.index as usize;
        if op.has(EntityOp::DELETED) {
            if self
                .heroes
                .get(hero_slot)
                .and_then(Option::as_ref)
                .is_some_and(|old| old.serial == entity.serial)
            {
                self.remove(entity.index);
            }
            return;
        }
        let Some(serializer) = entity.serializer else {
            return;
        };
        let s_idx = serializer.index();
        if s_idx >= self.paths.len() {
            self.paths.resize_with(s_idx + 1, || None);
        }
        if self.paths[s_idx].is_none() {
            let field = |name| resolve(entity, schema, name);
            let players = ["m_nPlayerID", "m_iPlayerID"].map(field);
            let names = [
                "m_pEntity.m_nameStringableIndex",
                "m_pEntity.m_nameStringTableIndex",
            ]
            .map(field);
            let pid_sig = sig_mask(players.iter().flatten());
            let [_, fallback] = hero_aliases(&entity.class_name);
            self.paths[s_idx] = Some(HeroPaths {
                players,
                names,
                pid_sig,
                fallback_class: Arc::clone(&entity.class_name),
                fallback: Arc::from(fallback),
            });
        }
        let paths = self.paths[s_idx].as_ref().expect("populated above");

        if let Some(old) = self.heroes.get(hero_slot).and_then(Option::as_ref) {
            if old.serial == entity.serial
                && old.class == entity.class_name
                && old.canonical
                && op == EntityOp::UPDATED
                && entity.state.updated_paths().is_some_and(|updated| {
                    !updated_hits_sig_with(updated, path_sig, paths.pid_sig)
                        || !updated.iter().any(|path| {
                            paths.players[0].as_ref() == Some(path)
                                || paths.players[1].as_ref() == Some(path)
                        })
                })
            {
                let old_player = old.player;
                if self.source_index(old_player) == Some(entity.index) {
                    return;
                }
            }
        }

        let Some(player) = paths
            .players
            .iter()
            .filter_map(|path| read_integer(entity, path))
            .find_map(|value| usize::try_from(value).ok())
        else {
            return;
        };

        let reuse_canonical = self
            .heroes
            .get(hero_slot)
            .and_then(Option::as_ref)
            .is_some_and(|old| {
                old.serial == entity.serial && old.class == entity.class_name && old.canonical
            });
        if reuse_canonical {
            let old_player = self.heroes[hero_slot]
                .as_mut()
                .map(|old| {
                    let prev = old.player;
                    old.player = player;
                    prev
                })
                .expect("checked Some above");
            if old_player != player {
                self.clear_source_if(old_player, entity.index);
            }
            self.set_source(player, entity.index);
            return;
        }

        let canonical = names.resolve().and_then(|table| {
            let index = paths
                .names
                .iter()
                .find_map(|path| read_integer(entity, path))?;
            self.entity_names.get(table, index)
        });
        let stable = canonical.is_some();
        let name = canonical.unwrap_or_else(|| {
            if paths.fallback_class == entity.class_name {
                Arc::clone(&paths.fallback)
            } else {
                self.extra_fallbacks
                    .entry(Arc::clone(&entity.class_name))
                    .or_insert_with(|| {
                        let [_, fallback] = hero_aliases(&entity.class_name);
                        Arc::from(fallback)
                    })
                    .clone()
            }
        });
        self.remove(entity.index);
        if hero_slot >= self.heroes.len() {
            self.heroes.resize_with(hero_slot + 1, || None);
        }
        self.heroes[hero_slot] = Some(NamedHero {
            serial: entity.serial,
            class: entity.class_name.clone(),
            player,
            name,
            canonical: stable,
        });
        self.set_source(player, entity.index);
    }

    fn remove(&mut self, index: u32) {
        if let Some(old) = self.heroes.get_mut(index as usize).and_then(Option::take) {
            self.clear_source_if(old.player, index);
        }
    }
}
