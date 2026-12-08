//! Courier state sampled in the order each live courier was first seen.

use crate::schema::{FieldPath, SendTableSchema, SerializerId};
use crate::state::entities::{Entity, EntityManager, EntityOp, resolve_field};

use super::fields::{PositionPaths, read_integer};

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

#[derive(Debug)]
struct CourierPaths {
    team: Option<FieldPath>,
    state: Option<FieldPath>,
    flying: Option<FieldPath>,
    position: PositionPaths,
}

impl CourierPaths {
    fn resolve(schema: &SendTableSchema, serializer: SerializerId) -> Self {
        let field = |name: &str| resolve_field(schema, serializer, name);
        Self {
            team: field("m_iTeamNum"),
            state: field("m_iCourierState"),
            flying: field("m_bFlyingCourier"),
            position: PositionPaths::resolve(schema, serializer),
        }
    }

    fn position(&self, entity: &Entity) -> Option<(f64, f64)> {
        self.position.read(entity)
    }
}

/// Samples tracked couriers when a non-deletion courier callback reaches the interval.
#[derive(Debug)]
pub struct CourierCollector {
    interval: u32,
    last_sample: Option<u32>,
    cached_paths: Option<(SerializerId, CourierPaths)>,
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
            cached_paths: None,
            live: Vec::new(),
            snapshots: Vec::new(),
        }
    }

    /// Clear cached field paths whenever a new send-table schema is installed.
    pub fn on_schema(&mut self) {
        self.cached_paths = None;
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
        let snapshot = if let Some(serializer) = entity.serializer {
            let paths = match &self.cached_paths {
                Some((id, paths)) if *id == serializer => paths,
                _ => {
                    self.cached_paths =
                        Some((serializer, CourierPaths::resolve(schema, serializer)));
                    &self
                        .cached_paths
                        .as_ref()
                        .expect("just populated courier paths")
                        .1
                }
            };
            let (x, y) = paths.position(entity).unzip();
            CourierSnapshot {
                tick,
                team: read_integer(entity, &paths.team).unwrap_or(0),
                state: read_integer(entity, &paths.state).unwrap_or(0),
                flying: read_integer(entity, &paths.flying).unwrap_or(0) != 0,
                x,
                y,
            }
        } else {
            CourierSnapshot {
                tick,
                team: 0,
                state: 0,
                flying: false,
                x: None,
                y: None,
            }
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
