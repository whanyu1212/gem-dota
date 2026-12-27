//! Anonymous summon sightings. Manta entity.go and Clarity Entities.java
//! distinguish a live occupant from a reusable slot. OpenDota Parse.java
//! reads life state separately from entity presence.

use std::collections::{BTreeMap, HashMap};

use super::Paths;
use crate::collectors::{
    changes::{Changes, latest, record},
    visibility::VisibilityCollector,
};
use crate::replay::Replay;
use crate::schema::{SendTableSchema, SerializerId};
use crate::state::entities::Entity;

// Only affiliation and the start of uninterrupted vision reach the query.
// Internally, each slot has independent Radiant and Dire change logs.
type Sighting = (u8, u32);

#[derive(Debug, Default, Clone)]
pub(crate) struct History {
    end: u32,
    slots: BTreeMap<u32, [Changes<Sighting>; 2]>,
}

impl History {
    fn observe(&mut self, index: u32, tick: u32, reset: bool, visible: [Option<u8>; 2]) {
        if visible == [None; 2] && !self.slots.contains_key(&index) {
            return;
        }
        for (log, affiliation) in self.slots.entry(index).or_default().iter_mut().zip(visible) {
            let previous = log.last().and_then(|(_, row)| *row);
            let since = previous.filter(|_| !reset).map_or(tick, |(_, start)| start);
            record(log, tick, affiliation.map(|team| (team, since)));
        }
    }

    pub(crate) fn at(&self, team: u8, tick: u32) -> Vec<Sighting> {
        if tick > self.end || !matches!(team, 2 | 3) {
            return Vec::new();
        }
        let side = usize::from(team - 2);
        let mut result: Vec<_> = self
            .slots
            .values()
            .filter_map(|logs| latest(&logs[side], tick).1)
            .collect();
        result.sort_unstable();
        result
    }
}

#[derive(Default)]
pub(in crate::collectors) struct Tracker {
    paths: HashMap<SerializerId, Paths>,
    // Re-entry and creation (even with the same serial) break continuity.
    active: BTreeMap<u32, bool>,
    history: History,
    last_tick: u32,
}

impl Tracker {
    pub(in crate::collectors) fn on_schema(&mut self, schema: &SendTableSchema) {
        self.paths = schema
            .roots()
            .iter()
            .filter_map(|&id| Paths::named_summon(schema, id).map(|p| (id, p)))
            .collect();
        self.active.values_mut().for_each(|reset| *reset = true);
    }

    pub(in crate::collectors) fn on_enter(&mut self, entity: &Entity) {
        if entity
            .serializer
            .is_some_and(|id| self.paths.contains_key(&id))
        {
            self.active.insert(entity.index, true);
        }
    }

    pub(in crate::collectors) fn on_packet_end(
        &mut self,
        replay: &Replay,
        vision: &VisibilityCollector,
    ) {
        let tick = replay.tick;
        if tick < self.last_tick {
            // Do not backdate observations across an out-of-order span.
            for logs in self.history.slots.values_mut() {
                for log in logs {
                    log.truncate(log.partition_point(|(t, _)| *t < tick));
                    record(log, tick, None);
                }
            }
            return;
        }
        self.last_tick = tick;
        let state = replay.entity_state();
        self.active.retain(|&index, reset| {
            let candidate = state.and_then(|s| {
                let entity = s.manager.find(index).filter(|e| e.active)?;
                let paths = self.paths.get(&entity.serializer?)?;
                Some((s, entity, paths))
            });
            let visible = candidate
                .and_then(|(s, e, paths)| {
                    let team = paths.summon_team(s, e)?;
                    Some(std::array::from_fn(|side| {
                        vision.visible_to_side(s.manager, e, side).then_some(team)
                    }))
                })
                .unwrap_or([None; 2]);
            self.history.observe(index, tick, *reset, visible);
            *reset = false;
            candidate.is_some()
        });
    }

    pub(in crate::collectors) fn finish(mut self, end: u32) -> History {
        self.history.end = end;
        self.history
    }
}

#[cfg(test)]
mod tests;
