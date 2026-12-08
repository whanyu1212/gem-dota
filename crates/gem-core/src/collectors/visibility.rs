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
use words::{TeamWords, WORD_COUNT};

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

    #[inline]
    fn watches_update(&self, entity: &Entity) -> bool {
        let Some(updated) = entity.state.updated_paths() else {
            return true;
        };
        let [p0, p1, p2] = &self.paths;
        updated.iter().any(|path| {
            p0.as_ref() == Some(path) || p1.as_ref() == Some(path) || p2.as_ref() == Some(path)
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

pub(super) struct VisibilityCollector {
    fields: Vec<Option<ClassFields>>,
    players: CanonicalHeroes,
    words: TeamWords,
    // Only read metadata when a watched field changes. Hold its indices until
    // packet end, where the replay exposes the packet's EntityNames table.
    pending_metadata: Vec<(Identity, RawMetadata)>,
    metadata: HashMap<Identity, Metadata>,
    active: BTreeMap<u32, Identity>,
    active_word_counts: [u16; WORD_COUNT],
    active_words: [u64; 4],
    lifecycle: BTreeSet<Identity>,
    names: HashSet<Arc<str>>,
    hero_aliases: HashMap<Arc<str>, Arc<str>>,
    dirty: bool,
    timeline: Timeline,
}

impl Default for VisibilityCollector {
    fn default() -> Self {
        Self {
            fields: Vec::new(),
            players: CanonicalHeroes::default(),
            words: TeamWords::default(),
            pending_metadata: Vec::new(),
            metadata: HashMap::new(),
            active: BTreeMap::new(),
            active_word_counts: [0; WORD_COUNT],
            active_words: [0; 4],
            lifecycle: BTreeSet::new(),
            names: HashSet::new(),
            hero_aliases: HashMap::new(),
            dirty: false,
            timeline: Timeline::default(),
        }
    }
}

#[inline]
fn set_word_bit(bits: &mut [u64; 4], word: u32) {
    let w = word as usize;
    if w < WORD_COUNT {
        bits[w >> 6] |= 1u64 << (w & 63);
    }
}

#[inline]
fn has_word_bit(bits: &[u64; 4], word: u32) -> bool {
    let w = word as usize;
    w < WORD_COUNT && (bits[w >> 6] & (1u64 << (w & 63))) != 0
}

#[inline]
fn inc_active_word(counts: &mut [u16; WORD_COUNT], words: &mut [u64; 4], index: u32) {
    let word = (index >> 6) as usize;
    if let Some(count) = counts.get_mut(word) {
        if *count == 0 {
            words[word >> 6] |= 1u64 << (word & 63);
        }
        *count += 1;
    }
}

#[inline]
fn dec_active_word(counts: &mut [u16; WORD_COUNT], words: &mut [u64; 4], index: u32) {
    let word = (index >> 6) as usize;
    if let Some(count) = counts.get_mut(word) {
        *count = count.saturating_sub(1);
        if *count == 0 {
            words[word >> 6] &= !(1u64 << (word & 63));
        }
    }
}

impl VisibilityCollector {
    pub(super) fn on_schema(&mut self, schema: &SendTableSchema) {
        self.players.on_schema(schema);
        self.words.on_schema(schema);
        self.fields.clear();
        self.fields.resize_with(schema.serializers().len(), || None);
        for &root in schema.roots() {
            let npc = resolve_field(schema, root, "m_iDayTimeVisionRange").is_some();
            let paths = METADATA_FIELDS.map(|name| resolve_field(schema, root, name));
            self.fields[root.index()] = Some(ClassFields { npc, paths });
        }
    }

    pub(super) fn is_npc_serializer(&self, serializer: SerializerId) -> bool {
        self.fields
            .get(serializer.index())
            .and_then(Option::as_ref)
            .is_some_and(|f| f.npc)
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
                let (_, changed) = self
                    .players
                    .observe_controller(manager.schema(), entity, op);
                self.dirty |= changed;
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
            .and_then(|id| self.fields.get(id.index()).and_then(Option::as_ref))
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
                dec_active_word(
                    &mut self.active_word_counts,
                    &mut self.active_words,
                    entity.index,
                );
            }
            self.lifecycle.insert(identity);
            self.dirty = true;
        } else if entity.active {
            let previous = self.active.insert(entity.index, identity);
            if previous.is_none() {
                inc_active_word(
                    &mut self.active_word_counts,
                    &mut self.active_words,
                    entity.index,
                );
            }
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
                .and_then(|id| self.fields.get(id.index()).and_then(Option::as_ref))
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
        let mut shared = [0u64; 4];
        for hero in heroes.iter().flatten() {
            let word = hero.index >> 6;
            if team_update || !self.words.sampled(word) {
                set_word_bit(&mut shared, word);
            }
        }
        if team_update {
            for (dst, src) in shared.iter_mut().zip(self.active_words) {
                *dst |= src;
            }
        }
        // Metadata and lifecycle reads refresh their own word. Only a team
        // update or a newly occupied hero word resamples its other active NPCs.
        let mut words = shared;
        for id in affected.iter() {
            if self.active.get(&id.0) == Some(id) {
                set_word_bit(&mut words, id.0 >> 6);
            }
        }
        for (chunk_idx, mut bits) in words.into_iter().enumerate() {
            while bits != 0 {
                let tz = bits.trailing_zeros();
                bits &= bits - 1;
                let word = (chunk_idx as u32) * 64 + tz;
                let diff = self.words.sample(word);
                if diff != 0 && has_word_bit(&shared, word) {
                    let first = word * 64;
                    if diff == u64::MAX {
                        affected.extend(self.active.range(first..first + 64).map(|(_, id)| *id));
                    } else {
                        affected.extend(
                            self.active
                                .range(first..first + 64)
                                .filter(|&(&idx, _)| (diff & (1u64 << (idx & 63))) != 0)
                                .map(|(_, id)| *id),
                        );
                    }
                }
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
