//! Courier state sampled in the order each live courier was first seen.

use crate::state::entities::{Entity, EntityManager, EntityOp};

use super::fields::{integer, world_position};

/// One courier's state at a sampling tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CourierSnapshot {
    pub tick: u32,
    pub team: i64,
    pub state: i64,
    pub flying: bool,
    pub x: Option<f64>,
    pub y: Option<f64>,
}

/// Samples tracked couriers when a non-deletion courier callback reaches the interval.
#[derive(Debug)]
pub struct CourierCollector {
    interval: u32,
    last_sample: Option<u32>,
    // At most a handful of couriers. Replacing in place preserves insertion order,
    // and retaining their last state preserves inactive or silently displaced couriers.
    live: Vec<(u32, CourierSnapshot)>,
    snapshots: Vec<CourierSnapshot>,
}

impl CourierCollector {
    /// Start with a minimum tick gap between samples. The first courier always triggers one.
    #[must_use]
    pub fn new(sample_interval: u32) -> Self {
        Self {
            interval: sample_interval,
            last_sample: None,
            live: Vec::new(),
            snapshots: Vec::new(),
        }
    }

    /// Observe one entity at the point its packet entry was applied.
    pub fn on_entity(&mut self, tick: u32, manager: &EntityManager, entity: &Entity, op: EntityOp) {
        if !entity.class_name.starts_with("CDOTA_Unit_Courier") {
            return;
        }
        let slot = self
            .live
            .iter()
            .position(|(index, _)| *index == entity.index);
        if op.has(EntityOp::DELETED) {
            if let Some(slot) = slot {
                self.live.remove(slot);
            }
            return;
        }

        let schema = manager.schema();
        let (x, y) = world_position(entity, schema).unzip();
        let snapshot = CourierSnapshot {
            tick,
            team: integer(entity, schema, "m_iTeamNum").unwrap_or(0),
            state: integer(entity, schema, "m_iCourierState").unwrap_or(0),
            flying: integer(entity, schema, "m_bFlyingCourier").unwrap_or(0) != 0,
            x,
            y,
        };
        if let Some(slot) = slot {
            self.live[slot].1 = snapshot;
        } else {
            self.live.push((entity.index, snapshot));
        }

        if self
            .last_sample
            .is_some_and(|last| tick.checked_sub(last).is_none_or(|gap| gap < self.interval))
        {
            return;
        }
        self.last_sample = Some(tick);
        self.snapshots.extend(
            self.live
                .iter()
                .map(|(_, state)| CourierSnapshot { tick, ..*state }),
        );
    }

    /// Return all samples in packet and courier insertion order.
    #[must_use]
    pub fn finish(self) -> Vec<CourierSnapshot> {
        self.snapshots
    }
}

#[cfg(test)]
mod tests;
