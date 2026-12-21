//! Handle resolution follows pinned Manta entity.go and Clarity Entities.java.
//! OpenDota Parse.java supplies slot conventions. In 7.41/7.42 replays
//! m_fCooldown counts down in seconds, including nonuniform steps. It is
//! neither a deadline nor a promise about when the entity can be used.

use std::sync::Arc;

use super::{ABILITY_SLOTS, ENTITY_NAMES, HeroInventory, ITEM_SLOTS, SnapshotReader};
use crate::collectors::fields::{read_integer, resolve};
use crate::replay::EntityReplayState;
use crate::schema::{FieldPath, FieldValue, SendTableSchema};
use crate::state::entities::Entity;

pub(super) const COOLDOWN_FIELDS: [&str; 2] = ["m_fCooldown", "m_flCooldownLength"];

/// Slot namespaces overlap, and multiple items can have the same name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CooldownKind {
    Ability,
    Item,
}

/// Most recent packet observation of a slot and its cooldown fields.
#[derive(Clone, Debug, PartialEq)]
pub struct Cooldown {
    pub kind: CooldownKind,
    pub slot: usize,
    pub handle: u32,
    pub name: Option<Arc<str>>,
    pub remaining_s: Option<f32>,
    pub length_s: Option<f64>,
    pub observed_tick: u32,
}

#[derive(Default)]
pub(super) struct CooldownReader {
    paths: Vec<Option<[Option<FieldPath>; 3]>>,
}

impl CooldownReader {
    fn fields(&mut self, schema: &SendTableSchema, entity: &Entity) -> &[Option<FieldPath>; 3] {
        let index = entity.serializer.map_or(0, |id| id.index() + 1);
        if index >= self.paths.len() {
            self.paths.resize_with(index + 1, || None);
        }
        self.paths[index].get_or_insert_with(|| {
            [COOLDOWN_FIELDS[0], COOLDOWN_FIELDS[1], "m_iLevel"]
                .map(|field| resolve(entity, schema, field))
        })
    }

    fn values(&mut self, schema: &SendTableSchema, entity: &Entity) -> [Option<f64>; 2] {
        let [remaining, length, _] = self.fields(schema, entity);
        [remaining, length].map(|path| match entity.state.get(path.as_ref()?)? {
            FieldValue::Float(v) if v.is_finite() && *v >= 0.0 => Some(*v),
            _ => None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Source {
    hero: Arc<str>,
    handle: u32,
    name: Option<Arc<str>>,
}

type Changes<T> = Vec<(u32, Option<T>)>;

// Packet ticks are monotone at the tracker boundary. Collapse same-tick
// overwrites, including a change followed by a return to the previous value.
fn record<T: PartialEq>(log: &mut Changes<T>, tick: u32, value: Option<T>) {
    if log.last().is_some_and(|(t, _)| *t == tick) {
        log.pop();
    }
    if log.last().and_then(|(_, v)| v.as_ref()) != value.as_ref() {
        log.push((tick, value));
    }
}

fn latest<T: Clone>(log: &Changes<T>, tick: u32) -> (u32, Option<T>) {
    let end = log.partition_point(|(t, _)| *t <= tick);
    log[..end].last().cloned().unwrap_or_default()
}

// The float32 countdown changes hundreds of thousands of times per match.
// Keep names and the much less frequent quantized length changes out of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Slot {
    sources: Changes<Source>,
    // Store the IEEE bits to preserve exact wire/decoder values and history equality.
    remaining: Changes<u32>,
    lengths: Changes<u64>,
}

impl Slot {
    fn read(&mut self, state: EntityReplayState<'_>, reader: &mut CooldownReader) {
        let entity = self
            .sources
            .last()
            .and_then(|(_, source)| state.manager.find_by_handle(source.as_ref()?.handle));
        let [remaining, length] =
            entity.map_or([None; 2], |e| reader.values(state.manager.schema(), e));
        record(
            &mut self.remaining,
            state.tick,
            remaining.map(|s| (s as f32).to_bits()),
        );
        record(&mut self.lengths, state.tick, length.map(f64::to_bits));
    }

    fn at_tick(&self, tick: u32, hero: &str, index: usize) -> Option<Cooldown> {
        let (bound, source) = latest(&self.sources, tick);
        let source = source.filter(|s| s.hero.as_ref() == hero)?;
        let (r, remaining_s) = latest(&self.remaining, tick);
        let (l, length_s) = latest(&self.lengths, tick);
        let (kind, slot) = if index < ABILITY_SLOTS {
            (CooldownKind::Ability, index)
        } else {
            (CooldownKind::Item, index - ABILITY_SLOTS)
        };
        Some(Cooldown {
            kind,
            slot,
            handle: source.handle,
            name: source.name,
            remaining_s: remaining_s.map(f32::from_bits),
            length_s: length_s.map(f64::from_bits),
            observed_tick: bound.max(r).max(l),
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CooldownHistory(Vec<Slot>);

impl CooldownHistory {
    pub(crate) fn at_tick(&self, tick: u32, hero: &str) -> Vec<Cooldown> {
        self.0
            .iter()
            .enumerate()
            .filter_map(|(i, slot)| slot.at_tick(tick, hero, i))
            .collect()
    }

    pub(super) fn update(
        &mut self,
        state: EntityReplayState<'_>,
        slot: usize,
        reader: &mut CooldownReader,
    ) {
        self.0[slot].read(state, reader);
    }

    pub(super) fn refresh(
        &mut self,
        state: EntityReplayState<'_>,
        reader: &mut CooldownReader,
        snapshots: &mut SnapshotReader,
        hero: Option<Arc<str>>,
        inventory: Option<&HeroInventory>,
        abilities: &[Option<u32>; ABILITY_SLOTS],
    ) {
        let schema = state.manager.schema();
        let names = state.string_tables.by_name(ENTITY_NAMES);
        let mut sources = [const { None }; ABILITY_SLOTS + ITEM_SLOTS];
        if let Some(hero) = hero {
            let source = |handle, name| {
                Some(Source {
                    hero: Arc::clone(&hero),
                    handle,
                    name,
                })
            };
            for (i, &handle) in abilities.iter().enumerate() {
                let Some(handle) = handle else { continue };
                let Some(entity) = state.manager.find_by_handle(handle) else {
                    continue;
                };
                if read_integer(entity, &reader.fields(schema, entity)[2])
                    .is_some_and(|level| level > 0)
                {
                    let name = snapshots
                        .entity_name(schema, names, entity)
                        .filter(|n| !n.is_empty());
                    sources[i] = source(handle, name);
                }
            }
            if let Some(inventory) = inventory {
                for item in &inventory.items {
                    sources[ABILITY_SLOTS + item.slot] = source(item.handle, item.name.clone());
                }
            }
        }
        self.0.resize_with(sources.len(), Slot::default);
        for (slot, source) in self.0.iter_mut().zip(sources) {
            record(&mut slot.sources, state.tick, source);
            slot.read(state, reader);
        }
    }
}
