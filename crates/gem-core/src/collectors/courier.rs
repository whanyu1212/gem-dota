//! Courier state sampled in the order each live courier was first seen.

mod history;
pub(super) use history::CourierTracker;
pub use history::{CourierHistory, CourierInventory, CourierStatus};

use crate::schema::{FieldPath, SendTableSchema, SerializerId};
use crate::state::entities::{Entity, EntityManager, EntityOp, resolve_field};

use super::fields::{PositionPaths, UNCOMPUTED_SIG, read_integer, sig_mask, updated_hits_sig_with};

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
    update_sig: u64,
}

impl CourierPaths {
    fn resolve(schema: &SendTableSchema, serializer: SerializerId) -> Self {
        let field = |name: &str| resolve_field(schema, serializer, name);
        let team = field("m_iTeamNum");
        let state = field("m_iCourierState");
        let flying = field("m_bFlyingCourier");
        let position = PositionPaths::resolve(schema, serializer);
        let update_sig = sig_mask(
            [&team, &state, &flying]
                .into_iter()
                .chain(position.paths())
                .filter_map(|path| path.as_ref()),
        );
        Self {
            team,
            state,
            flying,
            position,
            update_sig,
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
        let pos = self.position.paths();
        updated.iter().any(|path| {
            self.team.as_ref() == Some(path)
                || self.state.as_ref() == Some(path)
                || self.flying.as_ref() == Some(path)
                || pos.iter().any(|p| p.as_ref() == Some(path))
        })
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
    paths: Vec<Option<CourierPaths>>,
    // At most a handful of couriers. Replacing in place preserves insertion order,
    // and retaining their last state preserves inactive or silently displaced couriers.
    live: Vec<(u32, u32, CourierSnapshot)>,
    snapshots: Vec<CourierSnapshot>,
}

impl CourierCollector {
    /// Start with a minimum tick gap between samples. The first courier always triggers one.
    #[must_use]
    pub fn new(sample_interval: u32) -> Self {
        Self {
            interval: sample_interval,
            last_sample: None,
            paths: Vec::new(),
            live: Vec::new(),
            snapshots: Vec::new(),
        }
    }

    /// Clear cached field paths whenever a new send-table schema is installed.
    pub fn on_schema(&mut self) {
        self.paths.clear();
    }

    /// Observe one entity at the point its packet entry was applied.
    pub fn on_entity(&mut self, tick: u32, manager: &EntityManager, entity: &Entity, op: EntityOp) {
        self.on_entity_with_sig(tick, manager, entity, op, UNCOMPUTED_SIG);
    }

    pub(super) fn on_entity_with_sig(
        &mut self,
        tick: u32,
        manager: &EntityManager,
        entity: &Entity,
        op: EntityOp,
        path_sig: u64,
    ) {
        if !entity.class_name.starts_with("CDOTA_Unit_Courier") {
            return;
        }
        let slot = self
            .live
            .iter()
            .position(|(index, _, _)| *index == entity.index);
        if op.has(EntityOp::DELETED) {
            if let Some(slot) = slot {
                self.live.remove(slot);
            }
            return;
        }

        let schema = manager.schema();
        let skip_read = op == EntityOp::UPDATED
            && slot.is_some_and(|i| self.live[i].1 == entity.serial)
            && entity.serializer.is_some_and(|serializer| {
                let idx = serializer.index();
                if idx >= self.paths.len() {
                    self.paths.resize_with(idx + 1, || None);
                }
                let paths = self.paths[idx]
                    .get_or_insert_with(|| CourierPaths::resolve(schema, serializer));
                !paths.watches_update(entity, path_sig)
            });

        if !skip_read {
            let snapshot = if let Some(serializer) = entity.serializer {
                let idx = serializer.index();
                if idx >= self.paths.len() {
                    self.paths.resize_with(idx + 1, || None);
                }
                let paths = self.paths[idx]
                    .get_or_insert_with(|| CourierPaths::resolve(schema, serializer));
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
                self.live[slot].1 = entity.serial;
                self.live[slot].2 = snapshot;
            } else {
                self.live.push((entity.index, entity.serial, snapshot));
            }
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
                .map(|(_, _, state)| CourierSnapshot { tick, ..*state }),
        );
    }

    pub(super) fn sampled_at(&self, tick: u32) -> bool {
        self.last_sample == Some(tick)
    }

    /// Return all samples in packet and courier insertion order.
    #[must_use]
    pub fn finish(self) -> Vec<CourierSnapshot> {
        self.snapshots
    }
}

#[cfg(test)]
mod tests;
