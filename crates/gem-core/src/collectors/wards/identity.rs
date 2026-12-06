//! Resolve ward owners at placement and departure, and remember player hero names
//! for placements owned by a controller or a summoned unit.

use std::collections::HashMap;
use std::sync::Arc;

use super::super::fields::{integer, read_integer, resolve};
use super::super::visibility::HERO_PREFIX;
use crate::schema::{FieldPath, SendTableSchema, SerializerId};
use crate::state::{entities::Entity, string_table::StringTables};

#[derive(Debug, Default)]
pub(super) struct WardOwners {
    direct_ids: HashMap<SerializerId, [Option<FieldPath>; 2]>,
    names_by_class: HashMap<Arc<str>, Arc<str>>,
    names_by_player: HashMap<i64, Arc<str>>,
}

impl WardOwners {
    pub(super) fn on_schema(&mut self) {
        self.direct_ids.clear();
    }

    fn direct_id(&mut self, schema: &SendTableSchema, entity: &Entity) -> Option<i64> {
        let paths = self
            .direct_ids
            .entry(entity.serializer?)
            .or_insert_with(|| {
                ["m_nPlayerID", "m_iPlayerID"].map(|field| resolve(entity, schema, field))
            });
        paths
            .iter()
            .filter_map(|path| read_integer(entity, path))
            .find(|id| *id >= 0)
    }

    pub(super) fn owner_id(&mut self, schema: &SendTableSchema, owner: Option<&Entity>) -> i64 {
        owner
            .and_then(|entity| {
                self.direct_id(schema, entity)
                    .or_else(|| integer(entity, schema, "m_iPlayerOwnerID").filter(|id| *id >= 0))
            })
            .unwrap_or(-1)
    }

    pub(super) fn player_name(&self, id: i64) -> Option<&str> {
        self.names_by_player.get(&id).map(AsRef::as_ref)
    }

    pub(super) fn observe_hero(
        &mut self,
        schema: &SendTableSchema,
        tables: Option<&StringTables>,
        hero: &Entity,
    ) {
        if let Some(id) = self.direct_id(schema, hero) {
            if let Some(name) = self.hero_name(schema, tables, hero) {
                self.names_by_player.insert(id, name);
            }
        }
    }

    pub(super) fn hero_name(
        &mut self,
        schema: &SendTableSchema,
        tables: Option<&StringTables>,
        hero: &Entity,
    ) -> Option<Arc<str>> {
        let suffix = hero.class_name.strip_prefix(HERO_PREFIX)?;
        if let Some(name) = self.names_by_class.get(&hero.class_name) {
            return Some(name.clone());
        }
        let canonical = tables
            .and_then(|tables| tables.by_name("EntityNames"))
            .and_then(|names| {
                let index = integer(hero, schema, "m_pEntity.m_nameStringTableIndex")
                    .or_else(|| integer(hero, schema, "m_pEntity.m_nameStringableIndex"))?;
                names.get(index)
            });
        if let Some(canonical) = canonical {
            let name: Arc<str> = canonical.key.as_str().into();
            self.names_by_class
                .insert(hero.class_name.clone(), name.clone());
            Some(name)
        } else {
            // Retry the string table on later observations.
            Some(format!("npc_dota_hero_{}", suffix.to_lowercase()).into())
        }
    }
}
