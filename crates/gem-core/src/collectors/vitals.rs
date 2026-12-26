//! Enemy HP and mana observations, keyed by OpenDota PlayerResource slots.
//! Manta entity.go and Clarity Entities.java distinguish instance baselines
//! from explicit deltas. Only a delta in a visible packet is evidence here.

use std::collections::HashMap;

use super::fields::{as_coordinate, as_integer};
use super::visibility::{CanonicalHeroes, HERO_PREFIX, PLAYERS, VisibilityCollector};
use crate::replay::Replay;
use crate::schema::{FieldPath, SendTableSchema};
use crate::state::entities::{Entity, EntityOp, resolve_field};

/// Independent (replay tick, value) pairs from one uninterrupted visible binding.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HeroVitals {
    pub hp: Option<(u32, i64)>,
    pub max_hp: Option<(u32, i64)>,
    pub mana: Option<(u32, f64)>,
    pub max_mana: Option<(u32, f64)>,
}

#[derive(Default, Debug, Clone)]
pub(crate) struct VitalsHistory {
    end: u32,
    slots: [Vec<(u32, HeroVitals)>; PLAYERS],
}

impl VitalsHistory {
    pub(crate) fn at(&self, team: u8, player: usize, tick: u32) -> Option<HeroVitals> {
        if tick > self.end || !matches!((team, player), (2, 5..=9) | (3, 0..=4)) {
            return None;
        }
        let rows = &self.slots[player];
        let i = rows.partition_point(|(t, _)| *t <= tick);
        let value = rows[i.checked_sub(1)?].1;
        (value != HeroVitals::default()).then_some(value)
    }

    fn record(&mut self, slot: usize, tick: u32, next: HeroVitals) {
        let rows = &mut self.slots[slot];
        if rows.last().map(|row| row.1).unwrap_or_default() == next {
            return;
        }
        // Multiple packets may share a tick. A loss of vision between
        // packets must reset all four fields even if visibility returns.
        if let Some((t, value)) = rows.last_mut()
            && *t == tick
        {
            *value = next;
        } else {
            rows.push((tick, next));
        }
    }
}

struct Paths {
    fields: [Option<FieldPath>; 4],
    team: Option<FieldPath>,
}

#[derive(Clone, Copy, PartialEq)]
struct Binding {
    hero: u32,
    resource: (u32, usize, usize),
}

#[derive(Default)]
pub(super) struct Tracker {
    paths: Vec<Option<Paths>>,
    writes: HashMap<u32, [bool; 4]>,
    bindings: [Option<Binding>; PLAYERS],
    last_tick: u32,
    history: Box<VitalsHistory>,
}

impl Tracker {
    pub(super) fn on_schema(&mut self, schema: &SendTableSchema) {
        self.writes.clear();
        self.bindings.fill(None);
        self.paths.clear();
        self.paths.resize_with(schema.serializers().len(), || None);
        for &id in schema.roots() {
            if schema.serializers()[id.index()]
                .name
                .starts_with(HERO_PREFIX)
            {
                let field = |name| resolve_field(schema, id, name);
                self.paths[id.index()] = Some(Paths {
                    fields: ["m_iHealth", "m_iMaxHealth", "m_flMana", "m_flMaxMana"].map(field),
                    team: field("m_iTeamNum"),
                });
            }
        }
    }

    fn paths(&self, entity: &Entity) -> Option<&Paths> {
        self.paths.get(entity.serializer?.index())?.as_ref()
    }

    pub(super) fn on_entity(&mut self, entity: &Entity, op: EntityOp) {
        let Some(paths) = entity
            .serializer
            .and_then(|id| self.paths.get(id.index())?.as_ref())
        else {
            return;
        };
        let handle = entity.handle();
        if op != EntityOp::UPDATED {
            self.writes.remove(&handle);
            for binding in &mut self.bindings {
                if binding.is_some_and(|b| b.hero == handle) {
                    *binding = None;
                }
            }
        }
        // A leave callback can still carry paths from the previous delta.
        if !op.has(EntityOp::CREATED) && !op.has(EntityOp::UPDATED) {
            return;
        }
        let Some(updated) = entity.state.updated_paths() else {
            return;
        };
        let changed = paths
            .fields
            .each_ref()
            .map(|p| p.as_ref().is_some_and(|path| updated.contains(path)));
        if changed.contains(&true) {
            let pending = self.writes.entry(handle).or_default();
            for (flag, write) in pending.iter_mut().zip(changed) {
                *flag |= write;
            }
        }
    }

    // Keep histories ordered. After a regressing packet the retained values
    // and bindings no longer establish continuous vision, even on catch-up.
    fn accept_packet(&mut self, tick: u32) -> bool {
        if tick < self.last_tick {
            // An out-of-order hide/reveal also invalidates previously
            // recorded rows in the overlapping span. Keep only its prefix.
            for slot in 0..PLAYERS {
                let rows = &mut self.history.slots[slot];
                rows.truncate(rows.partition_point(|(t, _)| *t < tick));
                self.history.record(slot, tick, HeroVitals::default());
            }
            self.bindings.fill(None);
            self.writes.clear();
            return false;
        }
        self.last_tick = tick;
        true
    }

    pub(super) fn on_packet_end(
        &mut self,
        replay: &Replay,
        heroes: &CanonicalHeroes,
        vision: &VisibilityCollector,
    ) {
        if !self.accept_packet(replay.tick) {
            return;
        }
        let manager = replay.entity_manager.as_ref();
        let claims = manager
            .map(|m| heroes.movement_handles(m))
            .unwrap_or_default();
        for (slot, claim) in claims.into_iter().enumerate() {
            let current = claim.and_then(|handle| {
                let manager = manager?;
                let hero = heroes.hero(manager, slot)?;
                if !hero.active
                    || hero.handle() != handle
                    || !vision.visible_to_enemy(manager, hero, slot)
                {
                    return None;
                }
                let resource = heroes.selected_row(manager, slot, handle)?;
                let paths = self.paths(hero)?;
                if let Some(team) = paths.team.as_ref().and_then(|p| hero.state.get(p))
                    && as_integer(team) != Some(2 + (slot / 5) as i64)
                {
                    return None;
                }
                Some((
                    Binding {
                        hero: handle,
                        resource,
                    },
                    hero,
                ))
            });
            self.record_slot(slot, replay.tick, current);
        }
        self.writes.clear();
    }

    fn record_slot(&mut self, slot: usize, tick: u32, current: Option<(Binding, &Entity)>) {
        let Some((binding, hero)) = current else {
            self.bindings[slot] = None;
            self.history.record(slot, tick, HeroVitals::default());
            return;
        };
        let mut next = if self.bindings[slot].replace(binding) == Some(binding) {
            self.history.slots[slot]
                .last()
                .map(|row| row.1)
                .unwrap_or_default()
        } else {
            HeroVitals::default()
        };
        if let Some(writes) = self.writes.get(&binding.hero)
            && let Some(paths) = self.paths(hero)
        {
            next.observe(tick, hero, paths, *writes);
        }
        self.history.record(slot, tick, next);
    }

    pub(super) fn finish(mut self, end: u32) -> Box<VitalsHistory> {
        self.history.end = end;
        self.history
    }
}

impl HeroVitals {
    fn observe(&mut self, tick: u32, hero: &Entity, paths: &Paths, writes: [bool; 4]) {
        let value = |i: usize| hero.state.get(paths.fields[i].as_ref()?);
        let hp = |i| Some((tick, as_integer(value(i)?).filter(|&n| n >= 0)?));
        let mana = |i| Some((tick, as_coordinate(value(i)?).filter(|&n| n >= 0.0)?));
        if writes[0] {
            self.hp = hp(0);
        }
        if writes[1] {
            self.max_hp = hp(1);
        }
        if writes[2] {
            self.mana = mana(2);
        }
        if writes[3] {
            self.max_mana = mana(3);
        }
    }
}

#[cfg(test)]
mod tests;
