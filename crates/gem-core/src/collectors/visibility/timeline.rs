//! Packet samples sharing a replay tick collapse to their final identity and state.

use super::{Identity, VisibilityState, players::PLAYERS};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

type States = [VisibilityState; 2];
const UNKNOWN: States = [VisibilityState::Unknown; 2];

/// Per-team visibility of a player's canonical hero.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeroVisibilityEvent {
    pub tick: u32,
    pub player_id: usize,
    pub hero_name: Arc<str>,
    pub entity_index: u32,
    pub entity_serial: u32,
    pub radiant_state: VisibilityState,
    pub dire_state: VisibilityState,
}

/// Per-team visibility and lifecycle of a networked NPC identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityVisibilityEvent {
    pub tick: u32,
    pub entity_index: u32,
    pub entity_serial: u32,
    pub class_name: Arc<str>,
    pub npc_name: Arc<str>,
    pub team: Option<i64>,
    pub active: bool,
    pub radiant_state: VisibilityState,
    pub dire_state: VisibilityState,
}

/// Ordered hero and NPC timelines, sampled only after completed packets.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct VisibilityRecords {
    pub hero_events: Vec<HeroVisibilityEvent>,
    pub entity_events: Vec<EntityVisibilityEvent>,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Metadata {
    pub class: Arc<str>,
    pub name: Arc<str>,
    pub team: Option<i64>,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct HeroSample {
    pub identity: Identity,
    pub name: Arc<str>,
    pub states: States,
}

impl HeroSample {
    fn event(
        &self,
        tick: u32,
        player_id: usize,
        [radiant_state, dire_state]: States,
    ) -> HeroVisibilityEvent {
        HeroVisibilityEvent {
            tick,
            player_id,
            hero_name: self.name.clone(),
            entity_index: self.identity.0,
            entity_serial: self.identity.1,
            radiant_state,
            dire_state,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct NpcSample {
    pub metadata: Metadata,
    pub active: bool,
    pub states: States,
}

#[derive(Default)]
pub(super) struct Timeline {
    tick: Option<u32>,
    previous_heroes: [Option<HeroSample>; PLAYERS],
    pub heroes: [Option<HeroSample>; PLAYERS],
    previous_npcs: Vec<Option<(u32, NpcSample)>>,
    previous_npcs_overflow: HashMap<Identity, NpcSample>,
    pub npcs: BTreeMap<Identity, NpcSample>,
    records: VisibilityRecords,
}

impl Timeline {
    pub fn begin(&mut self, tick: u32) {
        if self.tick != Some(tick) {
            self.flush();
            self.tick = Some(tick);
        }
    }

    fn flush(&mut self) {
        let Some(tick) = self.tick else { return };
        for (slot, (before, after)) in self
            .previous_heroes
            .iter_mut()
            .zip(&mut self.heroes)
            .enumerate()
        {
            if before == after {
                continue;
            }
            if let Some(previous) = before {
                if after
                    .as_ref()
                    .is_none_or(|sample| sample.identity != previous.identity)
                {
                    self.records
                        .hero_events
                        .push(previous.event(tick, slot, UNKNOWN));
                }
            }
            if let Some(current) = after {
                self.records
                    .hero_events
                    .push(current.event(tick, slot, current.states));
            }
            *before = after.take();
        }

        for ((entity_index, entity_serial), current) in std::mem::take(&mut self.npcs) {
            let idx = entity_index as usize;
            let identity = (entity_index, entity_serial);
            let changed = if current.active {
                let matches_slot = self
                    .previous_npcs
                    .get(idx)
                    .and_then(Option::as_ref)
                    .is_some_and(|(serial, sample)| *serial == entity_serial && *sample == current);
                !matches_slot && self.previous_npcs_overflow.get(&identity) != Some(&current)
            } else if self
                .previous_npcs
                .get(idx)
                .and_then(Option::as_ref)
                .is_some_and(|(serial, _)| *serial == entity_serial)
            {
                self.previous_npcs[idx] = None;
                true
            } else {
                self.previous_npcs_overflow.remove(&identity).is_some()
            };
            if !changed {
                continue;
            }
            let [radiant_state, dire_state] = current.states;
            self.records.entity_events.push(EntityVisibilityEvent {
                tick,
                entity_index,
                entity_serial,
                class_name: current.metadata.class.clone(),
                npc_name: current.metadata.name.clone(),
                team: current.metadata.team,
                active: current.active,
                radiant_state,
                dire_state,
            });
            if current.active {
                if idx >= self.previous_npcs.len() {
                    self.previous_npcs.resize(idx + 1, None);
                }
                if let Some((old_serial, old_sample)) =
                    self.previous_npcs[idx].replace((entity_serial, current))
                {
                    if old_serial != entity_serial {
                        self.previous_npcs_overflow
                            .insert((entity_index, old_serial), old_sample);
                    }
                }
                self.previous_npcs_overflow.remove(&identity);
            }
        }
    }

    pub fn finish(mut self) -> VisibilityRecords {
        self.flush();
        self.records
    }
}
