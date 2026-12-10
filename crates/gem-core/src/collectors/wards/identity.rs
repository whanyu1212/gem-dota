//! Resolve ward owners at placement and departure, and remember player hero names
//! for placements owned by a controller or a summoned unit.

use std::collections::HashMap;
use std::sync::Arc;

use super::super::fields::{
    EntityNamesCache, read_integer, resolve, sig_mask, updated_hits_sig_with,
};
use super::super::visibility::HERO_PREFIX;
use crate::schema::{FieldPath, SendTableSchema};
use crate::state::{
    entities::{Entity, EntityOp},
    string_table::StringTables,
};

const DIRECT_PLAYERS: usize = 32;

#[derive(Debug)]
struct OwnerPaths {
    direct_ids: [Option<FieldPath>; 2],
    owner_id: Option<FieldPath>,
    name_indices: [Option<FieldPath>; 2],
    pid_sig: u64,
}

impl OwnerPaths {
    fn resolve(schema: &SendTableSchema, entity: &Entity) -> Self {
        let direct_ids = ["m_nPlayerID", "m_iPlayerID"].map(|field| resolve(entity, schema, field));
        let owner_id = resolve(entity, schema, "m_iPlayerOwnerID");
        let name_indices = [
            "m_pEntity.m_nameStringTableIndex",
            "m_pEntity.m_nameStringableIndex",
        ]
        .map(|field| resolve(entity, schema, field));
        let pid_sig = sig_mask(direct_ids.iter().flatten());
        Self {
            direct_ids,
            owner_id,
            name_indices,
            pid_sig,
        }
    }

    #[inline]
    fn direct_id(&self, entity: &Entity) -> Option<i64> {
        self.direct_ids
            .iter()
            .filter_map(|path| read_integer(entity, path))
            .find(|id| *id >= 0)
    }

    #[inline]
    fn watches_pid(&self, updated: &[FieldPath], path_sig: u64) -> bool {
        updated_hits_sig_with(updated, path_sig, self.pid_sig)
            && updated.iter().any(|path| {
                self.direct_ids[0].as_ref() == Some(path)
                    || self.direct_ids[1].as_ref() == Some(path)
            })
    }
}

#[derive(Debug, Default)]
pub(super) struct WardOwners {
    paths: Vec<Option<OwnerPaths>>,
    names_by_class: HashMap<Arc<str>, Arc<str>>,
    names_by_player: [Option<Arc<str>>; DIRECT_PLAYERS],
    extra_names_by_player: HashMap<i64, Arc<str>>,
    observed_heroes: Vec<Option<(u32, i64, Arc<str>)>>,
    entity_names: EntityNamesCache,
}

impl WardOwners {
    pub(super) fn on_schema(&mut self) {
        self.paths.clear();
        self.observed_heroes.clear();
    }

    fn paths_for(&mut self, schema: &SendTableSchema, entity: &Entity) -> Option<usize> {
        let idx = entity.serializer?.index();
        if idx >= self.paths.len() {
            self.paths.resize_with(idx + 1, || None);
        }
        if self.paths[idx].is_none() {
            self.paths[idx] = Some(OwnerPaths::resolve(schema, entity));
        }
        Some(idx)
    }

    #[inline]
    fn player_name_arc(&self, id: i64) -> Option<&Arc<str>> {
        if let Ok(slot) = usize::try_from(id) {
            if slot < DIRECT_PLAYERS {
                return self.names_by_player[slot].as_ref();
            }
        }
        self.extra_names_by_player.get(&id)
    }

    fn set_player_name(&mut self, id: i64, name: Arc<str>) {
        if let Ok(slot) = usize::try_from(id) {
            if slot < DIRECT_PLAYERS {
                self.names_by_player[slot] = Some(name);
                return;
            }
        }
        self.extra_names_by_player.insert(id, name);
    }

    pub(super) fn owner_id(&mut self, schema: &SendTableSchema, owner: Option<&Entity>) -> i64 {
        let Some(entity) = owner else {
            return -1;
        };
        let Some(idx) = self.paths_for(schema, entity) else {
            return -1;
        };
        let paths = self.paths[idx].as_ref().expect("populated above");
        paths
            .direct_id(entity)
            .or_else(|| read_integer(entity, &paths.owner_id).filter(|id| *id >= 0))
            .unwrap_or(-1)
    }

    pub(super) fn player_name(&self, id: i64) -> Option<&str> {
        self.player_name_arc(id).map(AsRef::as_ref)
    }

    pub(super) fn observe_hero(
        &mut self,
        schema: &SendTableSchema,
        tables: Option<&StringTables>,
        hero: &Entity,
        op: EntityOp,
        path_sig: u64,
    ) {
        let Some(s_idx) = self.paths_for(schema, hero) else {
            return;
        };
        let slot = hero.index as usize;
        if op == EntityOp::UPDATED {
            if let Some((serial, id, canonical_name)) =
                self.observed_heroes.get(slot).and_then(Option::as_ref)
            {
                let paths = self.paths[s_idx].as_ref().expect("populated above");
                if *serial == hero.serial
                    && self
                        .player_name_arc(*id)
                        .is_some_and(|existing| Arc::ptr_eq(existing, canonical_name))
                    && hero
                        .state
                        .updated_paths()
                        .is_some_and(|updated| !paths.watches_pid(updated, path_sig))
                {
                    return;
                }
            }
        }
        let id = self.paths[s_idx]
            .as_ref()
            .and_then(|paths| paths.direct_id(hero));
        let mut cached = false;
        if let Some(id) = id {
            let (name, is_canonical) = self.resolve_hero_name(Some(s_idx), tables, hero);
            if let Some(name) = name {
                self.set_player_name(id, Arc::clone(&name));
                if is_canonical {
                    if slot >= self.observed_heroes.len() {
                        self.observed_heroes.resize_with(slot + 1, || None);
                    }
                    self.observed_heroes[slot] = Some((hero.serial, id, name));
                    cached = true;
                }
            }
        }
        if !cached {
            if let Some(entry) = self.observed_heroes.get_mut(slot) {
                *entry = None;
            }
        }
    }

    pub(super) fn hero_name(
        &mut self,
        schema: &SendTableSchema,
        tables: Option<&StringTables>,
        hero: &Entity,
    ) -> Option<Arc<str>> {
        let s_idx = self.paths_for(schema, hero);
        self.resolve_hero_name(s_idx, tables, hero).0
    }

    fn resolve_hero_name(
        &mut self,
        s_idx: Option<usize>,
        tables: Option<&StringTables>,
        hero: &Entity,
    ) -> (Option<Arc<str>>, bool) {
        let Some(suffix) = hero.class_name.strip_prefix(HERO_PREFIX) else {
            return (None, false);
        };
        if let Some(name) = self.names_by_class.get(&hero.class_name) {
            return (Some(Arc::clone(name)), true);
        }
        let canonical = s_idx
            .and_then(|idx| self.paths.get(idx).and_then(Option::as_ref))
            .and_then(|paths| {
                tables
                    .and_then(|tables| tables.by_name("EntityNames"))
                    .and_then(|names| {
                        let index = paths
                            .name_indices
                            .iter()
                            .find_map(|path| read_integer(hero, path))?;
                        self.entity_names.get(names, index)
                    })
            });
        if let Some(name) = canonical {
            self.names_by_class
                .insert(hero.class_name.clone(), Arc::clone(&name));
            (Some(name), true)
        } else {
            // Retry the string table on later observations.
            (
                Some(format!("npc_dota_hero_{}", suffix.to_lowercase()).into()),
                false,
            )
        }
    }
}
