//! Lane and siege creep intervals. The materialized baseline, full handles
//! and departure semantics follow pinned Manta entity.go and Clarity Entities.java.
//! Only the opt-in layer retains the high-volume packet positions.

use std::sync::Arc;

use super::{Slot, reading::Paths};
use crate::collectors::changes::{Changes, latest, record};
use crate::replay::EntityReplayState;
use crate::state::entities::Entity;

const BUCKET: u32 = 300;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreepKind {
    Melee,
    Flagbearer,
    Ranged,
    Siege,
}

impl CreepKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Melee => "melee",
            Self::Flagbearer => "flagbearer",
            Self::Ranged => "ranged",
            Self::Siege => "siege",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpgradeTier {
    Base,
    Upgraded,
    Mega,
}

impl UpgradeTier {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Base => "base",
            Self::Upgraded => "upgraded",
            Self::Mega => "mega",
        }
    }
}

/// Fields that change independently of movement and health.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreepIdentity {
    pub unit_name: Option<Arc<str>>,
    pub kind: Option<CreepKind>,
    pub upgrade_tier: Option<UpgradeTier>,
    pub team: i64,
    pub owner_handle: Option<u32>,
    pub owner_player_id: Option<usize>,
    pub control_mask: Option<u64>,
    pub dominated: bool,
    pub infested: bool,
    pub parent_handle: Option<u32>,
}

/// One living creep visible at the requested tick.
#[derive(Clone, Debug, PartialEq)]
pub struct CreepState {
    pub handle: u32,
    pub class_name: Arc<str>,
    pub first_seen_tick: u32,
    pub life_start_tick: u32,
    pub spawn_team: i64,
    pub identity: CreepIdentity,
    pub hp: Option<i32>,
    pub max_hp: Option<i32>,
    pub status_tick: u32,
    pub position: Option<(f32, f32)>,
    pub position_tick: Option<u32>,
}

#[derive(Clone, Debug)]
pub(crate) struct Interval {
    pub(crate) handle: u32,
    pub(crate) class_name: Arc<str>,
    pub(crate) first_seen: u32,
    pub(crate) life_start: u32,
    pub(crate) spawn_team: i64,
    pub(crate) start: u32,
    pub(crate) end: Option<u32>,
    pub(crate) identities: Changes<CreepIdentity>,
    pub(crate) health: Changes<(Option<i32>, Option<i32>)>,
    pub(crate) positions: Changes<(f32, f32)>,
}

impl Interval {
    fn at(&self, tick: u32) -> Option<CreepState> {
        if tick < self.start || self.end.is_some_and(|end| tick >= end) {
            return None;
        }
        let (identity_tick, identity) = latest(&self.identities, tick);
        let (hp_tick, health) = latest(&self.health, tick);
        let (hp, max_hp) = health.unwrap_or_default();
        let (xy_tick, position) = latest(&self.positions, tick);
        Some(CreepState {
            handle: self.handle,
            class_name: self.class_name.clone(),
            first_seen_tick: self.first_seen,
            life_start_tick: self.life_start,
            spawn_team: self.spawn_team,
            identity: identity?,
            hp,
            max_hp,
            status_tick: identity_tick.max(hp_tick),
            position,
            position_tick: position.map(|_| xy_tick),
        })
    }
}

/// Candidate intervals in first-observed order. Open intervals end at the
/// replay horizon for lookup purposes only, without recording a death.
#[derive(Default, Clone, Debug)]
pub struct CreepHistory {
    pub(crate) intervals: Vec<Interval>,
    buckets: Vec<Vec<usize>>,
    pub(crate) horizon: u32,
}

impl CreepHistory {
    fn index(&mut self, horizon: u32) {
        self.horizon = horizon;
        // Bound allocations even for corrupt tick jumps or huge gaps. Fall
        // back to ordered scanning if the directory or ID count exceeds budget.
        let budget = self.intervals.len().saturating_mul(64);
        let count = (horizon / BUCKET) as usize + 1;
        if count > budget {
            return;
        }
        let mut remaining = budget;
        let mut buckets = vec![Vec::new(); count];
        for (id, life) in self.intervals.iter().enumerate() {
            if life.end == Some(life.start) || life.start > horizon {
                continue;
            }
            let last = life.end.map_or(horizon, |end| end - 1).min(horizon);
            let first = (life.start / BUCKET) as usize;
            let last = (last / BUCKET) as usize;
            let Some(left) = remaining.checked_sub(last - first + 1) else {
                return;
            };
            remaining = left;
            for bucket in &mut buckets[first..=last] {
                bucket.push(id);
            }
        }
        self.buckets = buckets;
    }

    pub(crate) fn at_tick(&self, tick: u32) -> Vec<CreepState> {
        if tick > self.horizon {
            return Vec::new();
        }
        if let Some(ids) = self.buckets.get((tick / BUCKET) as usize) {
            ids.iter()
                .filter_map(|&id| self.intervals[id].at(tick))
                .collect()
        } else {
            self.intervals
                .iter()
                .take_while(|l| l.start <= tick)
                .filter_map(|l| l.at(tick))
                .collect()
        }
    }
}

#[derive(Default)]
pub(super) struct Tracker {
    history: CreepHistory,
    pub pending: Vec<u32>,
    // Only fallback classifications can change on an ability lifecycle event.
    pub uses_abilities: bool,
}

impl Tracker {
    pub fn finish(mut self, horizon: u32) -> CreepHistory {
        self.history.index(horizon);
        self.history
    }

    pub fn close(&mut self, slot: &mut Slot, tick: u32) {
        if let Some(id) = slot.creep.take() {
            self.history.intervals[id].end = Some(tick);
        }
    }

    pub fn observe(
        &mut self,
        slot: &mut Slot,
        tick: u32,
        e: &Entity,
        start: u32,
        identity: CreepIdentity,
    ) {
        self.uses_abilities |= identity.upgrade_tier.is_none();
        let id = *slot.creep.get_or_insert_with(|| {
            let spawn_team = *slot.spawn_team.get_or_insert(identity.team);
            self.history.intervals.push(Interval {
                handle: slot.handle,
                class_name: e.class_name.clone(),
                first_seen: slot.first_seen,
                life_start: start,
                spawn_team,
                start: tick,
                end: None,
                identities: Vec::new(),
                health: Vec::new(),
                positions: Vec::new(),
            });
            // Refreshes triggered only by a dependency still need an initial sample.
            self.pending.push(e.index);
            self.history.intervals.len() - 1
        });
        record(
            &mut self.history.intervals[id].identities,
            tick,
            Some(identity),
        );
    }

    // Independent fast path for the millions of updates that change only
    // motion or health. Read after all slot/marker transitions in this packet.
    pub fn sample(
        &mut self,
        state: EntityReplayState<'_>,
        slots: &[Option<Slot>],
        paths: &[Option<Box<Paths>>],
    ) {
        for index in self.pending.drain(..) {
            let Some(id) = slots
                .get(index as usize)
                .and_then(Option::as_ref)
                .and_then(|s| s.creep)
            else {
                continue;
            };
            let life = &mut self.history.intervals[id];
            let Some(e) = state.manager.find_by_handle(life.handle) else {
                continue;
            };
            let Some(p) = e.serializer.and_then(|s| paths.get(s.index())?.as_ref()) else {
                continue;
            };
            let hp = p.health(e);
            record(&mut life.health, state.tick, Some(hp));
            let position = p.world_xy(e);
            record(&mut life.positions, state.tick, position);
        }
    }
}
