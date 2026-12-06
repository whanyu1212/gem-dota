//! Team NPC visibility masks sampled at packet end, following Python's VisibilityExtractor.
//! Entity identities follow Manta entity.go and Clarity Entities.java. PlayerResource
//! slots and EntityNames come from the same fields as OpenDota Parse.java.

mod players;
mod timeline;
mod words;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use super::fields::read_integer;
use crate::replay::Replay;
use crate::schema::{FieldPath, SendTableSchema, SerializerId};
use crate::state::entities::{Entity, EntityManager, EntityOp, resolve_field};
use crate::state::string_table::StringTable;
pub(super) use players::{CanonicalHeroes, HERO_PREFIX, PLAYERS};
pub use timeline::{EntityVisibilityEvent, HeroVisibilityEvent, VisibilityRecords};
use timeline::{HeroSample, Metadata, NpcSample, Timeline};
use words::TeamWords;

type Identity = (u32, u32);
const METADATA_FIELDS: [&str; 3] = [
    "m_pEntity.m_nameStringTableIndex",
    "m_pEntity.m_nameStringableIndex",
    "m_iTeamNum",
];

/// The state of an entity's bit in one observing team's visibility mask.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum VisibilityState {
    Unknown,
    Hidden,
    Visible,
}

impl VisibilityState {
    /// The zero-based variant index aligned with the Python enum lookup tuple.
    #[must_use]
    pub const fn as_index(self) -> usize {
        match self {
            Self::Unknown => 0,
            Self::Hidden => 1,
            Self::Visible => 2,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Hidden => "hidden",
            Self::Visible => "visible",
        }
    }
}

struct ClassFields {
    npc: bool,
    paths: [Option<FieldPath>; 3],
}

impl ClassFields {
    fn metadata(&self, entity: &Entity) -> RawMetadata {
        let [first, second, team] = self.paths.each_ref().map(|path| read_integer(entity, path));
        RawMetadata {
            class: entity.class_name.clone(),
            indices: [first, second],
            team,
        }
    }

    fn watches_update(&self, entity: &Entity) -> bool {
        entity.state.updated_paths().is_none_or(|updated| {
            self.paths
                .iter()
                .flatten()
                .any(|path| updated.contains(path))
        })
    }
}

struct RawMetadata {
    class: Arc<str>,
    indices: [Option<i64>; 2],
    team: Option<i64>,
}

fn entity_name(table: Option<&StringTable>, indices: [Option<i64>; 2]) -> Option<&str> {
    let table = table?;
    indices
        .into_iter()
        .flatten()
        .filter(|&i| i >= 0)
        .filter_map(|i| table.get(i))
        .map(|entry| entry.key.as_ref())
        .find(|s| !s.is_empty())
}

#[derive(Default)]
pub(super) struct VisibilityCollector {
    fields: HashMap<SerializerId, ClassFields>,
    players: CanonicalHeroes,
    words: TeamWords,
    // Only read metadata when a watched field changes. Hold its indices until
    // packet end, where the replay exposes the packet's EntityNames table.
    pending_metadata: Vec<(Identity, RawMetadata)>,
    metadata: HashMap<Identity, Metadata>,
    active: BTreeMap<u32, Identity>,
    lifecycle: BTreeSet<Identity>,
    names: HashSet<Arc<str>>,
    hero_aliases: HashMap<Arc<str>, Arc<str>>,
    dirty: bool,
    timeline: Timeline,
}

impl VisibilityCollector {
    pub(super) fn on_schema(&mut self, schema: &SendTableSchema) {
        self.players.on_schema(schema);
        self.words.on_schema(schema);
        self.fields = schema
            .roots()
            .iter()
            .map(|&root| {
                let npc = resolve_field(schema, root, "m_iDayTimeVisionRange").is_some();
                let paths = METADATA_FIELDS.map(|name| resolve_field(schema, root, name));
                (root, ClassFields { npc, paths })
            })
            .collect();
    }

    pub(super) fn on_entity(
        &mut self,
        _tick: u32,
        manager: &EntityManager,
        entity: &Entity,
        op: EntityOp,
    ) {
        match entity.class_name.as_ref() {
            "CDOTAPlayerController" => {
                self.players
                    .observe_controller(manager.schema(), entity, op);
                self.dirty = true;
            }
            "CDOTA_PlayerResource" => {
                self.players.observe_resource(entity, op);
                self.dirty = true;
            }
            "CDOTADataRadiant" | "CDOTA_DataRadiant" => {
                self.dirty |= self.words.observe(0, entity, op)
            }
            "CDOTADataDire" | "CDOTA_DataDire" => self.dirty |= self.words.observe(1, entity, op),
            _ => {}
        }

        let Some(fields) = entity
            .serializer
            .and_then(|id| self.fields.get(&id))
            .filter(|f| f.npc)
        else {
            return;
        };
        if op == EntityOp::UPDATED && !fields.watches_update(entity) {
            return;
        }
        let identity = (entity.index, entity.serial);
        if op.has(EntityOp::LEFT) || op.has(EntityOp::DELETED) {
            if self.active.get(&entity.index) == Some(&identity) {
                self.active.remove(&entity.index);
            }
            self.lifecycle.insert(identity);
            self.dirty = true;
        } else if entity.active {
            let previous = self.active.insert(entity.index, identity);
            if previous != Some(identity) || op.has(EntityOp::CREATED) || op.has(EntityOp::ENTERED)
            {
                if let Some(old) = previous.filter(|&old| old != identity) {
                    self.lifecycle.insert(old);
                }
                self.lifecycle.insert(identity);
                self.dirty = true;
            }
            self.pending_metadata
                .push((identity, fields.metadata(entity)));
        }
    }

    fn resolve_metadata(&mut self, table: Option<&StringTable>) -> BTreeSet<Identity> {
        let mut changed = BTreeSet::new();
        for (identity, raw) in self.pending_metadata.drain(..) {
            let name = entity_name(table, raw.indices)
                .map_or_else(|| raw.class.clone(), |name| intern(&mut self.names, name));
            let metadata = Metadata {
                class: raw.class,
                name,
                team: raw.team,
            };
            if self.metadata.get(&identity) != Some(&metadata) {
                self.metadata.insert(identity, metadata);
                changed.insert(identity);
            }
        }
        changed
    }

    pub(super) fn on_packet_end(&mut self, replay: &Replay) {
        if !self.dirty && self.pending_metadata.is_empty() {
            return;
        }
        let table = replay.string_tables.by_name("EntityNames");
        let mut affected = self.resolve_metadata(table);
        if !std::mem::take(&mut self.dirty) && affected.is_empty() {
            return;
        }
        self.timeline.begin(replay.tick);
        affected.append(&mut self.lifecycle);
        let heroes =
            std::array::from_fn(|slot| self.players.hero(replay.entity_manager.as_ref()?, slot));
        self.sample_words(&heroes, &mut affected);
        for identity in affected {
            let active = self.active.get(&identity.0) == Some(&identity);
            let metadata = if active {
                self.metadata.get(&identity).cloned()
            } else {
                self.metadata.remove(&identity)
            };
            if let Some(metadata) = metadata {
                let states = if active {
                    self.words.states(identity.0)
                } else {
                    [VisibilityState::Unknown; 2]
                };
                self.timeline.npcs.insert(
                    identity,
                    NpcSample {
                        metadata,
                        active,
                        states,
                    },
                );
            }
        }

        self.timeline.heroes = heroes.map(|hero| {
            let hero = hero?;
            let indices = hero
                .serializer
                .and_then(|id| self.fields.get(&id))
                .map(|fields| {
                    [
                        read_integer(hero, &fields.paths[0]),
                        read_integer(hero, &fields.paths[1]),
                    ]
                })
                .unwrap_or_default();
            let name = match entity_name(table, indices) {
                Some(name) => intern(&mut self.names, name),
                None => self
                    .hero_aliases
                    .entry(hero.class_name.clone())
                    .or_insert_with(|| {
                        let suffix = hero
                            .class_name
                            .strip_prefix(HERO_PREFIX)
                            .unwrap_or_default()
                            .to_lowercase();
                        format!("npc_dota_hero_{suffix}").into()
                    })
                    .clone(),
            };
            Some(HeroSample {
                identity: (hero.index, hero.serial),
                name,
                states: self.words.states(hero.index),
            })
        });
    }

    fn sample_words(
        &mut self,
        heroes: &[Option<&Entity>; players::PLAYERS],
        affected: &mut BTreeSet<Identity>,
    ) {
        let team_update = std::mem::take(&mut self.words.dirty);
        let mut shared: BTreeSet<_> = heroes
            .iter()
            .flatten()
            .map(|hero| hero.index >> 6)
            .filter(|&word| team_update || !self.words.sampled(word))
            .collect();
        if team_update {
            shared.extend(self.active.keys().map(|index| index >> 6));
        }
        // Metadata and lifecycle reads refresh their own word. Only a team
        // update or a newly occupied hero word resamples its other active NPCs.
        let mut words = shared.clone();
        words.extend(
            affected
                .iter()
                .filter(|id| self.active.get(&id.0) == Some(id))
                .map(|id| id.0 >> 6),
        );
        for word in words {
            if self.words.sample(word) && shared.contains(&word) {
                let first = word * 64;
                affected.extend(self.active.range(first..first + 64).map(|(_, id)| *id));
            }
        }
    }

    pub(super) fn finish(self) -> VisibilityRecords {
        self.timeline.finish()
    }
}

fn intern(names: &mut HashSet<Arc<str>>, value: &str) -> Arc<str> {
    if let Some(name) = names.get(value) {
        return name.clone();
    }
    let name: Arc<str> = value.into();
    names.insert(name.clone());
    name
}

#[cfg(test)]
mod tests;
