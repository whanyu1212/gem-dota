//! Neutral spawner observations, creep lifetimes, candidate stacks, and team-slot credits.
//! OpenDota's Parse.java reads the same cumulative camps-stacked counter per team slot.

use std::collections::{BTreeMap, HashMap, hash_map::Entry};

use super::fields::{as_unsigned32, integer, read_integer, resolve, world_position};
use crate::schema::{FieldPath, SendTableSchema, SerializerId};
use crate::state::entities::{Entity, EntityFieldFilter, EntityOp};

const CREEP_FIELDS: [&str; 3] = ["m_hNeutralSpawner", "m_bIsWaitingToSpawn", "m_lifeState"];
const SLOTS: usize = 5;
const NULL_HANDLE: u32 = 0xff_ffff;
const HANDLE_INDEX_MASK: u32 = 0x3fff;
const CAMP_MATCH_DISTANCE: f64 = 16.0;
const CAMP_TYPES: [&str; 4] = ["small", "medium", "large", "ancient"];

/// The first position and the observed tier changes of one neutral spawner.
#[derive(Debug, PartialEq)]
pub struct NeutralSpawner {
    /// Entity index referenced by the camp creeps' spawner handles.
    pub index: u32,
    /// World coordinates at the first observation, if all four position fields existed.
    pub position: Option<(f64, f64)>,
    /// Closest catalog camp within sixteen world units.
    pub camp_id: Option<i64>,
    /// (Replay tick, raw m_Type) in event order, including changes on the same tick.
    pub types: Vec<(u32, i64)>,
}

impl NeutralSpawner {
    fn camp_type(&self, tick: u32) -> Option<&'static str> {
        let end = self.types.partition_point(|&(at, _)| at <= tick);
        let &(_, tier) = self.types[..end].last()?;
        CAMP_TYPES.get(usize::try_from(tier).ok()?).copied()
    }
}

/// A spawned camp creep and its observed death, before combat-log killer resolution.
#[derive(Debug, PartialEq, Eq)]
pub struct NeutralCreep {
    pub camp_id: Option<i64>,
    pub spawned_tick: u32,
    pub died_tick: Option<u32>,
}

/// A wave spawned while creeps from one or more earlier waves remained alive.
#[derive(Debug, PartialEq, Eq)]
pub struct CampStack {
    pub tick: u32,
    pub camp_id: Option<i64>,
    pub camp_type: Option<&'static str>,
    pub creeps_before: usize,
    /// Surviving earlier waves plus the new wave.
    pub waves_alive: usize,
}

/// An increase in a team slot's cumulative camps-stacked counter.
#[derive(Debug, PartialEq, Eq)]
pub struct StackCredit {
    pub tick: u32,
    pub team: u8,
    pub team_slot: usize,
    pub camps: i128,
}

/// Neutral entity records before stack attribution and combat-log killer resolution.
#[derive(Debug, Default, PartialEq)]
pub struct NeutralCampRecords {
    pub spawners: Vec<NeutralSpawner>,
    pub creeps: Vec<NeutralCreep>,
    pub stacks: Vec<CampStack>,
    pub credits: Vec<StackCredit>,
}

#[derive(Debug)]
struct TrackedCreep {
    spawner: u32,
    spawned: Option<u32>,
    died: Option<u32>,
}

#[derive(Debug, Default)]
pub(super) struct NeutralCampCollector {
    centres: Vec<(i64, f64, f64)>,
    spawner_indices: HashMap<u32, usize>,
    spawners: Vec<NeutralSpawner>,
    creep_indices: HashMap<(u32, u32), usize>,
    creeps: Vec<TrackedCreep>,
    creep_filter: Option<EntityFieldFilter>,
    counter_filter: Option<EntityFieldFilter>,
    counter_paths: HashMap<SerializerId, [Option<FieldPath>; SLOTS]>,
    counters: [[Option<i64>; SLOTS]; 2],
    credits: Vec<StackCredit>,
}

impl NeutralCampCollector {
    pub(super) fn new(centres: Vec<(i64, f64, f64)>) -> Self {
        Self {
            centres,
            ..Self::default()
        }
    }

    pub(super) fn on_schema(&mut self, schema: &SendTableSchema) {
        self.creep_filter = Some(EntityFieldFilter::compile(
            schema,
            &CREEP_FIELDS[..1],
            &CREEP_FIELDS,
        ));
        let names = std::array::from_fn::<_, SLOTS, _>(counter_field);
        let watched = names.each_ref().map(String::as_str);
        self.counter_filter = Some(EntityFieldFilter::compile(schema, &watched[..1], &watched));
        self.counter_paths.clear();
    }

    pub(super) fn matches_serializer(&self, serializer: SerializerId) -> bool {
        self.creep_filter
            .as_ref()
            .is_some_and(|filter| filter.matches_serializer(serializer))
            || self
                .counter_filter
                .as_ref()
                .is_some_and(|filter| filter.matches_serializer(serializer))
    }

    pub(super) fn on_entity(
        &mut self,
        tick: u32,
        schema: &SendTableSchema,
        entity: &Entity,
        op: EntityOp,
    ) {
        if op.has(EntityOp::DELETED) {
            return;
        }
        if entity.class_name.as_ref() == "CDOTA_NeutralSpawner" {
            self.observe_spawner(tick, schema, entity);
        }
        if self
            .creep_filter
            .as_ref()
            .is_some_and(|filter| filter.accepts(entity, op))
        {
            self.observe_creep(tick, schema, entity);
        }
        if self
            .counter_filter
            .as_ref()
            .is_some_and(|filter| filter.accepts(entity, op))
        {
            self.observe_counters(tick, schema, entity, op);
        }
    }

    fn observe_spawner(&mut self, tick: u32, schema: &SendTableSchema, entity: &Entity) {
        let index = self.spawner_indices.entry(entity.index).or_insert_with(|| {
            let position = world_position(entity, schema);
            let camp_id = position.and_then(|(x, y)| nearest_camp(&self.centres, x, y));
            self.spawners.push(NeutralSpawner {
                index: entity.index,
                position,
                camp_id,
                types: Vec::new(),
            });
            self.spawners.len() - 1
        });
        let history = &mut self.spawners[*index].types;
        if let Some(tier) = integer(entity, schema, "m_Type") {
            if history.last().is_none_or(|&(_, before)| before != tier) {
                history.push((tick, tier));
            }
        }
    }

    fn observe_creep(&mut self, tick: u32, schema: &SendTableSchema, entity: &Entity) {
        let index = match self.creep_indices.entry((entity.index, entity.serial)) {
            Entry::Occupied(entry) => *entry.get(),
            Entry::Vacant(entry) => {
                let handle = entity.get(schema, CREEP_FIELDS[0]).and_then(as_unsigned32);
                let Some(handle) = handle.filter(|&handle| handle != NULL_HANDLE) else {
                    return;
                };
                let index = self.creeps.len();
                self.creeps.push(TrackedCreep {
                    spawner: handle & HANDLE_INDEX_MASK,
                    spawned: None,
                    died: None,
                });
                entry.insert(index);
                index
            }
        };
        let creep = &mut self.creeps[index];
        if creep.spawned.is_none() {
            if integer(entity, schema, CREEP_FIELDS[1]) == Some(0) {
                creep.spawned = Some(tick);
            }
        } else if creep.died.is_none() && integer(entity, schema, CREEP_FIELDS[2]).unwrap_or(0) != 0
        {
            creep.died = Some(tick);
        }
    }

    fn observe_counters(
        &mut self,
        tick: u32,
        schema: &SendTableSchema,
        entity: &Entity,
        op: EntityOp,
    ) {
        let Some(serializer) = entity.serializer else {
            return;
        };
        let paths = self.counter_paths.entry(serializer).or_insert_with(|| {
            std::array::from_fn(|slot| resolve(entity, schema, &counter_field(slot)))
        });
        let dire = !entity.class_name.contains("Radiant");
        let counters = &mut self.counters[usize::from(dire)];
        for (team_slot, (counter, path)) in counters.iter_mut().zip(paths).enumerate() {
            let Some(current) = read_integer(entity, path) else {
                continue;
            };
            if let Some(before) = counter
                .replace(current)
                .filter(|&before| !op.has(EntityOp::CREATED_ENTERED) && current > before)
            {
                self.credits.push(StackCredit {
                    tick,
                    team: if dire { 3 } else { 2 },
                    team_slot,
                    camps: i128::from(current) - i128::from(before),
                });
            }
        }
    }

    pub(super) fn finish(self) -> NeutralCampRecords {
        let mut creeps = Vec::new();
        let mut waves_by_spawner = HashMap::<u32, BTreeMap<u32, Vec<Option<u32>>>>::new();
        // Camps with equal sort keys keep the order of their first recorded, spawned creep.
        let mut camp_order = Vec::new();
        for creep in self.creeps {
            let Some(spawned_tick) = creep.spawned else {
                continue;
            };
            let camp_id = self
                .spawner_indices
                .get(&creep.spawner)
                .and_then(|&i| self.spawners[i].camp_id);
            creeps.push(NeutralCreep {
                camp_id,
                spawned_tick,
                died_tick: creep.died,
            });
            let waves = waves_by_spawner.entry(creep.spawner).or_insert_with(|| {
                camp_order.push(creep.spawner);
                BTreeMap::new()
            });
            waves.entry(spawned_tick).or_default().push(creep.died);
        }
        creeps.sort_by_key(|creep| creep.spawned_tick);
        let mut stacks = Vec::new();
        for index in camp_order {
            let spawner = self.spawner_indices.get(&index).map(|&i| &self.spawners[i]);
            if let Some(waves) = waves_by_spawner.remove(&index) {
                collect_stacks(&mut stacks, spawner, waves);
            }
        }
        stacks.sort_by_key(|stack| (stack.tick, stack.camp_id.is_none(), stack.camp_id));
        NeutralCampRecords {
            spawners: self.spawners,
            creeps,
            stacks,
            credits: self.credits,
        }
    }
}

fn nearest_camp(centres: &[(i64, f64, f64)], x: f64, y: f64) -> Option<i64> {
    centres
        .iter()
        .map(|&(id, cx, cy)| ((x - cx).hypot(y - cy), id))
        .filter(|&(distance, _)| distance <= CAMP_MATCH_DISTANCE)
        .min_by(|(da, a), (db, b)| da.total_cmp(db).then(a.cmp(b)))
        .map(|(_, id)| id)
}

fn counter_field(slot: usize) -> String {
    format!("m_vecDataTeam.{slot:04}.m_iCampsStacked")
}

fn collect_stacks(
    stacks: &mut Vec<CampStack>,
    spawner: Option<&NeutralSpawner>,
    waves: BTreeMap<u32, Vec<Option<u32>>>,
) {
    // Entries are grouped by wave tick. Keep only living creeps for the next spawn.
    let mut living = Vec::<(u32, Option<u32>)>::new();
    for (tick, deaths) in waves {
        living.retain(|&(_, died)| died.is_none_or(|at| at > tick));
        if !living.is_empty() {
            stacks.push(CampStack {
                tick,
                camp_id: spawner.and_then(|s| s.camp_id),
                camp_type: spawner.and_then(|s| s.camp_type(tick)),
                creeps_before: living.len(),
                waves_alive: living.chunk_by(|a, b| a.0 == b.0).count() + 1,
            });
        }
        living.extend(deaths.into_iter().map(|died| (tick, died)));
    }
}

#[cfg(test)]
mod tests;
