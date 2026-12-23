//! Packet-end map buildings. Handle lifetimes follow pinned Manta entity.go
//! and Clarity Entities.java. Coordinates follow OpenDota Parse.java.
//! The five class names and map labels were checked on 7.41 and 7.42.

use std::collections::HashMap;
use std::sync::Arc;

use super::changes::{Changes, latest, record};
use super::fields::{PositionPaths, read_integer, sig_mask, updated_hits_sig};
use super::players::ENTITY_NAMES;
use crate::replay::EntityReplayState;
use crate::schema::{FieldPath, SendTableSchema, SerializerId};
use crate::state::entities::{Entity, EntityOp, resolve_field};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildingKind {
    Tower,
    Barracks,
    Ancient,
    Fountain,
    Outpost,
}

impl BuildingKind {
    fn from_class(class: &str) -> Option<Self> {
        match class {
            "CDOTA_BaseNPC_Tower" => Some(Self::Tower),
            "CDOTA_BaseNPC_Barracks" => Some(Self::Barracks),
            "CDOTA_BaseNPC_Fort" => Some(Self::Ancient),
            "CDOTA_Unit_Fountain" => Some(Self::Fountain),
            "CDOTA_BaseNPC_Watch_Tower" => Some(Self::Outpost),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tower => "tower",
            Self::Barracks => "barracks",
            Self::Ancient => "ancient",
            Self::Fountain => "fountain",
            Self::Outpost => "outpost",
        }
    }
}

/// Observed fields and causal map labels for one building at a query tick.
#[derive(Debug, Clone, PartialEq)]
pub struct BuildingState {
    pub handle: u32,
    pub name: Option<Arc<str>>,
    pub kind: BuildingKind,
    pub lane: Option<&'static str>,
    pub tier: Option<i64>,
    pub tier4_side: Option<&'static str>,
    pub barracks_type: Option<&'static str>,
    pub team: Option<i64>,
    pub health: Option<i64>,
    pub max_health: Option<i64>,
    pub life_state: Option<i64>,
    pub position: Option<(f64, f64)>,
    pub first_observed_tick: u32,
    pub observed_tick: u32,
    pub age_ticks: u32,
    pub destroyed_tick: Option<u32>,
}

#[derive(Debug, Default, Clone, PartialEq)]
struct Reading {
    name: Option<Arc<str>>,
    team: Option<i64>,
    health: Option<i64>,
    max_health: Option<i64>,
    life_state: Option<i64>,
    position: Option<(f64, f64)>,
    level: Option<i64>,
}

/// A change log for one full handle, including gaps in active observations.
#[derive(Debug, Clone)]
pub struct BuildingHistory {
    handle: u32,
    kind: BuildingKind,
    changes: Changes<Reading>,
    destroyed_tick: Option<u32>,
}

impl BuildingHistory {
    fn observe(&mut self, tick: u32, value: Option<Reading>) {
        // Retain the terminal record across removal. A live entity leaving
        // visibility, being deleted or being displaced supplies no death fact.
        if value.is_none() && self.destroyed_tick.is_some() {
            return;
        }
        // Same-tick packets replace one another, even a provisional zero.
        if self.destroyed_tick == Some(tick) {
            self.destroyed_tick = None;
        }
        if value.as_ref().is_some_and(|r| r.health == Some(0)) {
            self.destroyed_tick.get_or_insert(tick);
        }
        record(&mut self.changes, tick, value);
    }

    pub(crate) fn at_tick(&self, tick: u32) -> Option<BuildingState> {
        let (observed_tick, reading) = latest(&self.changes, tick);
        let r = reading?;
        let mut result = BuildingState {
            handle: self.handle,
            name: r.name,
            kind: self.kind,
            lane: None,
            tier: None,
            tier4_side: None,
            barracks_type: None,
            team: r.team,
            health: r.health,
            max_health: r.max_health,
            life_state: r.life_state,
            position: r.position,
            first_observed_tick: self.changes.first()?.0,
            observed_tick,
            age_ticks: tick - observed_tick,
            destroyed_tick: self.destroyed_tick.filter(|&t| t <= tick),
        };
        result.set_labels(r.level);
        Some(result)
    }
}

impl BuildingState {
    /// Destruction requires a zero HP observation on this lifetime.
    #[must_use]
    pub fn destroyed(&self) -> Option<bool> {
        self.destroyed_tick
            .map(|_| true)
            .or_else(|| self.health.map(|_| false))
    }

    fn set_labels(&mut self, level: Option<i64>) {
        let name = self.name.as_deref().unwrap_or_default();
        match self.kind {
            BuildingKind::Tower => {
                self.tier = level.filter(|n| (1..=4).contains(n));
                let Some((prefix, suffix)) = name.rsplit_once('_') else {
                    return;
                };
                let Some(tower) = prefix
                    .strip_prefix("dota_goodguys_tower")
                    .or_else(|| prefix.strip_prefix("dota_badguys_tower"))
                else {
                    return;
                };
                match tower {
                    "4" => self.tier4_side = lane(suffix).filter(|&s| s != "mid"),
                    "1" | "2" | "3" => self.lane = lane(suffix),
                    _ => {}
                }
            }
            BuildingKind::Barracks => {
                let Some(rax) = name
                    .strip_prefix("good_rax_")
                    .or_else(|| name.strip_prefix("bad_rax_"))
                else {
                    return;
                };
                let Some((kind, suffix)) = rax.split_once('_') else {
                    return;
                };
                self.barracks_type = match kind {
                    "melee" => Some("melee"),
                    "range" => Some("ranged"),
                    _ => None,
                };
                self.lane = lane(suffix);
            }
            _ => {}
        }
    }
}

fn lane(suffix: &str) -> Option<&'static str> {
    ["top", "mid", "bot"]
        .into_iter()
        .find(|&name| name == suffix)
}

struct Paths {
    kind: BuildingKind,
    fields: [Option<FieldPath>; 7],
    position: PositionPaths,
    mask: u64,
}

impl Paths {
    fn new(schema: &SendTableSchema, id: SerializerId, kind: BuildingKind) -> Self {
        let fields = [
            "m_iTeamNum",
            "m_iHealth",
            "m_iMaxHealth",
            "m_lifeState",
            "m_iCurrentLevel",
            "m_pEntity.m_nameStringTableIndex",
            "m_pEntity.m_nameStringableIndex",
        ]
        .map(|name| resolve_field(schema, id, name));
        let position = PositionPaths::resolve(schema, id);
        let mask = sig_mask(fields.iter().chain(position.paths()).flatten());
        Self {
            kind,
            fields,
            position,
            mask,
        }
    }

    fn read(&self, state: EntityReplayState<'_>, e: &Entity) -> Reading {
        let [team, health, max_health, life_state, level, index, legacy] =
            self.fields.each_ref().map(|path| read_integer(e, path));
        let name = state.string_tables.by_name(ENTITY_NAMES).and_then(|table| {
            [index, legacy]
                .into_iter()
                .flatten()
                .filter_map(|i| table.get(i))
                .find(|entry| !entry.key.is_empty())
                .map(|entry| Arc::clone(&entry.key))
        });
        Reading {
            name,
            team,
            health,
            max_health,
            life_state,
            level,
            position: self.position.read(e),
        }
    }
}

#[derive(Default)]
pub(super) struct BuildingTracker {
    pub(super) histories: Vec<BuildingHistory>,
    live: HashMap<u32, usize>,
    paths: Vec<Option<Box<Paths>>>,
    pending: Vec<u32>,
    departures: Vec<(u32, u32, BuildingKind, Reading)>,
    epoch: Option<u64>,
    names_version: Option<(u64, usize, usize)>,
    last_tick: u32,
}

impl BuildingTracker {
    pub(super) fn on_schema(&mut self, schema: &SendTableSchema) {
        self.epoch = None;
        self.pending.clear();
        self.departures.clear();
        self.paths.clear();
        self.paths.resize_with(schema.serializers().len(), || None);
        for &id in schema.roots() {
            if let Some(kind) = BuildingKind::from_class(&schema.serializers()[id.index()].name) {
                self.paths[id.index()] = Some(Box::new(Paths::new(schema, id, kind)));
            }
        }
    }

    fn paths(&self, e: &Entity) -> Option<&Paths> {
        self.paths.get(e.serializer?.index())?.as_deref()
    }

    pub(super) fn on_entity(&mut self, e: &Entity, op: EntityOp) {
        // A create of any class may silently take over a building slot.
        let displaced = op.has(EntityOp::CREATED) && self.live.contains_key(&e.index);
        if displaced
            || self.paths(e).is_some_and(|paths| {
                op != EntityOp::UPDATED
                    || e.state
                        .updated_paths()
                        .is_none_or(|p| updated_hits_sig(p, paths.mask))
            })
        {
            self.pending.push(e.index);
        }
    }

    // Multiple entity messages can share a packet. Preserve the outgoing
    // handle's final fields before a delete or replacement makes them unavailable.
    pub(super) fn on_departure(&mut self, state: EntityReplayState<'_>, e: &Entity) {
        if let Some(paths) = self.paths(e) {
            self.departures
                .push((e.index, e.handle(), paths.kind, paths.read(state, e)));
        }
    }

    pub(super) fn on_packet_end(&mut self, state: EntityReplayState<'_>) {
        if state.tick < self.last_tick {
            self.departures.clear();
            return;
        }
        self.last_tick = state.tick;
        let epoch = state.manager.slot_epoch();
        if self.epoch != Some(epoch) {
            for (_, i) in self.live.drain() {
                self.histories[i].observe(state.tick, None);
            }
            self.epoch = Some(epoch);
        }
        for (slot, handle, kind, reading) in std::mem::take(&mut self.departures) {
            self.observe_slot(state.tick, slot, Some((handle, kind, Some(reading))));
        }
        // Names can arrive after their entities. Never backfill earlier readings.
        let version = state
            .string_tables
            .by_name(ENTITY_NAMES)
            .map(|t| (state.string_tables.epoch(), t.index(), t.entries().len()));
        if version != self.names_version {
            self.names_version = version;
            self.pending.extend(self.live.keys().copied());
        }
        let mut pending = std::mem::take(&mut self.pending);
        for slot in pending.drain(..) {
            self.refresh(state, slot);
        }
        self.pending = pending;
    }

    fn refresh(&mut self, state: EntityReplayState<'_>, slot: u32) {
        let entity = state.manager.find(slot).and_then(|e| {
            let paths = self.paths(e)?;
            Some((
                e.handle(),
                paths.kind,
                e.active.then(|| paths.read(state, e)),
            ))
        });
        self.observe_slot(state.tick, slot, entity);
    }

    fn observe_slot(
        &mut self,
        tick: u32,
        slot: u32,
        entity: Option<(u32, BuildingKind, Option<Reading>)>,
    ) {
        if let Some(&i) = self.live.get(&slot)
            && entity
                .as_ref()
                .is_none_or(|(handle, _, _)| *handle != self.histories[i].handle)
        {
            self.histories[i].observe(tick, None);
            self.live.remove(&slot);
        }
        let Some((handle, kind, value)) = entity else {
            return;
        };
        let i = *self.live.entry(slot).or_insert_with(|| {
            self.histories.push(BuildingHistory {
                handle,
                kind,
                changes: Vec::new(),
                destroyed_tick: None,
            });
            self.histories.len() - 1
        });
        self.histories[i].observe(tick, value);
    }
}

#[cfg(test)]
mod tests;
