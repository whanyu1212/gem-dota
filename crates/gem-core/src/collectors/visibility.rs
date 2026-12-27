//! Team NPC visibility masks sampled at packet end, following Python's VisibilityExtractor.
//! Entity identities follow Manta entity.go and Clarity Entities.java. PlayerResource
//! slots and EntityNames come from the same fields as OpenDota Parse.java.

mod players;
mod timeline;
mod words;

use std::collections::HashMap;
use std::sync::Arc;

#[cfg(test)]
use super::fields::UNCOMPUTED_SIG;
use super::fields::{EntityNamesCache, read_integer, sig_mask, updated_hits_sig_with};
use crate::replay::Replay;
use crate::schema::{FieldPath, SendTableSchema, SerializerId};
use crate::state::entities::{Entity, EntityOp, resolve_field};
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

#[derive(Copy, Clone, Eq, PartialEq)]
enum ClassRole {
    Other,
    RadiantData,
    DireData,
}

struct ClassFields {
    npc: bool,
    role: ClassRole,
    paths: [Option<FieldPath>; 3],
    update_sig: u64,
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
    fn watches_update(&self, entity: &Entity, path_sig: u64) -> bool {
        let Some(updated) = entity.state.updated_paths() else {
            return true;
        };
        if !updated_hits_sig_with(updated, path_sig, self.update_sig) {
            return false;
        }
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

pub(super) struct VisibilityCollector {
    fields: Vec<Option<ClassFields>>,
    words: TeamWords,
    // Only read metadata when a watched field changes. Hold its indices until
    // packet end, where the replay exposes the packet's EntityNames table.
    pending_metadata: Vec<(Identity, RawMetadata)>,
    metadata: HashMap<Identity, Metadata>,
    active: Vec<Option<Identity>>,
    active_slot_bits: [u64; WORD_COUNT],
    active_words: [u64; 4],
    lifecycle: Vec<Identity>,
    affected_buf: Vec<Identity>,
    entity_names: EntityNamesCache,
    hero_aliases: HashMap<Arc<str>, Arc<str>>,
    dirty: bool,
    timeline: Timeline,
}

impl Default for VisibilityCollector {
    fn default() -> Self {
        Self {
            fields: Vec::new(),
            words: TeamWords::default(),
            pending_metadata: Vec::new(),
            metadata: HashMap::new(),
            active: Vec::new(),
            active_slot_bits: [0; WORD_COUNT],
            active_words: [0; 4],
            lifecycle: Vec::new(),
            affected_buf: Vec::new(),
            entity_names: EntityNamesCache::default(),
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

impl VisibilityCollector {
    pub(super) fn on_schema(&mut self, schema: &SendTableSchema) {
        self.words.on_schema(schema);
        self.fields.clear();
        self.fields.resize_with(schema.serializers().len(), || None);
        for &root in schema.roots() {
            let role = match schema.serializers()[root.index()].name.as_ref() {
                "CDOTADataRadiant" | "CDOTA_DataRadiant" => ClassRole::RadiantData,
                "CDOTADataDire" | "CDOTA_DataDire" => ClassRole::DireData,
                _ => ClassRole::Other,
            };
            let npc = resolve_field(schema, root, "m_iDayTimeVisionRange").is_some();
            let paths = METADATA_FIELDS.map(|name| resolve_field(schema, root, name));
            let update_sig = if npc {
                sig_mask(paths.iter().flatten())
            } else {
                0
            };
            self.fields[root.index()] = Some(ClassFields {
                npc,
                role,
                paths,
                update_sig,
            });
        }
    }

    #[inline]
    pub(super) fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    pub(super) fn is_npc_serializer(&self, serializer: SerializerId) -> bool {
        self.fields
            .get(serializer.index())
            .and_then(Option::as_ref)
            .is_some_and(|f| f.npc)
    }

    pub(super) fn npc_update_sig(&self, serializer: SerializerId) -> Option<u64> {
        self.fields
            .get(serializer.index())
            .and_then(Option::as_ref)
            .filter(|f| f.npc && f.role == ClassRole::Other)
            .map(|f| f.update_sig)
    }

    #[inline]
    fn is_active(&self, identity: Identity) -> bool {
        self.active.get(identity.0 as usize).copied().flatten() == Some(identity)
    }

    #[inline]
    fn set_active(&mut self, identity: Identity) -> Option<Identity> {
        let idx = identity.0 as usize;
        if idx >= self.active.len() {
            self.active.resize(idx + 1, None);
        }
        let previous = self.active[idx].replace(identity);
        if previous.is_none() {
            let word = idx >> 6;
            if let Some(slot_bits) = self.active_slot_bits.get_mut(word) {
                if *slot_bits == 0 {
                    self.active_words[word >> 6] |= 1u64 << (word & 63);
                }
                *slot_bits |= 1u64 << (idx & 63);
            }
        }
        previous
    }

    #[inline]
    fn clear_active(&mut self, identity: Identity) {
        let idx = identity.0 as usize;
        if self.active.get(idx).copied().flatten() == Some(identity) {
            self.active[idx] = None;
            let word = idx >> 6;
            if let Some(slot_bits) = self.active_slot_bits.get_mut(word) {
                *slot_bits &= !(1u64 << (idx & 63));
                if *slot_bits == 0 {
                    self.active_words[word >> 6] &= !(1u64 << (word & 63));
                }
            }
        }
    }

    #[cfg(test)]
    pub(super) fn on_entity(&mut self, tick: u32, entity: &Entity, op: EntityOp) {
        self.on_entity_with_sig(tick, entity, op, UNCOMPUTED_SIG);
    }

    pub(super) fn on_entity_with_sig(
        &mut self,
        _tick: u32,
        entity: &Entity,
        op: EntityOp,
        path_sig: u64,
    ) {
        let class_fields = entity
            .serializer
            .and_then(|id| self.fields.get(id.index()).and_then(Option::as_ref));
        match class_fields.map(|f| f.role) {
            Some(ClassRole::RadiantData) => {
                self.dirty |= self.words.observe(0, entity, op);
            }
            Some(ClassRole::DireData) => {
                self.dirty |= self.words.observe(1, entity, op);
            }
            Some(ClassRole::Other) => {}
            None => match entity.class_name.as_ref() {
                "CDOTADataRadiant" | "CDOTA_DataRadiant" => {
                    self.dirty |= self.words.observe(0, entity, op);
                }
                "CDOTADataDire" | "CDOTA_DataDire" => {
                    self.dirty |= self.words.observe(1, entity, op);
                }
                _ => {}
            },
        }

        let Some(fields) = class_fields.filter(|f| f.npc) else {
            return;
        };
        if op == EntityOp::UPDATED && !fields.watches_update(entity, path_sig) {
            return;
        }
        let identity = (entity.index, entity.serial);
        if op.has(EntityOp::LEFT) || op.has(EntityOp::DELETED) {
            self.clear_active(identity);
            self.lifecycle.push(identity);
            self.dirty = true;
        } else if entity.active {
            let metadata = fields.metadata(entity);
            let previous = self.set_active(identity);
            if previous != Some(identity) || op.has(EntityOp::CREATED) || op.has(EntityOp::ENTERED)
            {
                if let Some(old) = previous.filter(|&old| old != identity) {
                    self.lifecycle.push(old);
                }
                self.lifecycle.push(identity);
                self.dirty = true;
            }
            self.pending_metadata.push((identity, metadata));
        }
    }

    fn resolve_metadata(&mut self, table: Option<&StringTable>) -> usize {
        self.affected_buf.clear();
        for (identity, raw) in self.pending_metadata.drain(..) {
            let name = table
                .and_then(|t| self.entity_names.first_non_empty(t, raw.indices))
                .unwrap_or_else(|| raw.class.clone());
            let metadata = Metadata {
                class: raw.class,
                name,
                team: raw.team,
            };
            if self.metadata.get(&identity) != Some(&metadata) {
                self.metadata.insert(identity, metadata);
                self.affected_buf.push(identity);
            }
        }
        self.affected_buf.len()
    }

    pub(super) fn on_packet_end(&mut self, replay: &Replay, players: &CanonicalHeroes) {
        if !self.dirty && self.pending_metadata.is_empty() {
            return;
        }
        let table = replay.string_tables.by_name("EntityNames");
        let changed_count = self.resolve_metadata(table);
        if !std::mem::take(&mut self.dirty) && changed_count == 0 {
            return;
        }
        self.timeline.begin(replay.tick);
        self.affected_buf.append(&mut self.lifecycle);
        let heroes =
            std::array::from_fn(|slot| players.hero(replay.entity_manager.as_ref()?, slot));
        self.sample_words(&heroes);
        self.affected_buf.sort_unstable();
        self.affected_buf.dedup();
        let mut affected = std::mem::take(&mut self.affected_buf);
        for &identity in &affected {
            let active = self.is_active(identity);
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
        affected.clear();
        self.affected_buf = affected;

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
            let name = table
                .and_then(|t| self.entity_names.first_non_empty(t, indices))
                .unwrap_or_else(|| {
                    self.hero_aliases
                        .entry(hero.class_name.clone())
                        .or_insert_with(|| {
                            let suffix = hero
                                .class_name
                                .strip_prefix(HERO_PREFIX)
                                .unwrap_or_default()
                                .to_lowercase();
                            format!("npc_dota_hero_{suffix}").into()
                        })
                        .clone()
                });
            Some(HeroSample {
                identity: (hero.index, hero.serial),
                name,
                states: self.words.states(hero.index),
            })
        });
    }

    pub(super) fn visible_to_enemy(
        &self,
        manager: &crate::state::entities::EntityManager,
        hero: &Entity,
        slot: usize,
    ) -> bool {
        self.visible_to_side(manager, hero, 1 - slot / 5)
    }

    pub(super) fn visible_to_side(
        &self,
        manager: &crate::state::entities::EntityManager,
        entity: &Entity,
        side: usize,
    ) -> bool {
        self.is_active((entity.index, entity.serial))
            && self.words.live_visible(manager, side, entity.index)
            && self.words.states(entity.index)[side] == VisibilityState::Visible
    }

    fn sample_words(&mut self, heroes: &[Option<&Entity>; players::PLAYERS]) {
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
        for id in &self.affected_buf {
            if self.is_active(*id) {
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
                    let mut hit = diff & self.active_slot_bits[word as usize];
                    let first = (word as usize) * 64;
                    while hit != 0 {
                        let bit = hit.trailing_zeros() as usize;
                        hit &= hit - 1;
                        if let Some(id) = self.active.get(first + bit).copied().flatten() {
                            self.affected_buf.push(id);
                        }
                    }
                }
            }
        }
    }

    pub(super) fn finish(self) -> VisibilityRecords {
        self.timeline.finish()
    }
}

#[cfg(test)]
mod tests;
