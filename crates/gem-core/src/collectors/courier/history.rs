//! Courier lifetimes follow Manta entity.go and Clarity Entities.java. The
//! 7.41/7.42 courier vector has 25 entries, including recipes beyond slot 5.
//! Reuse the OpenDota Parse.java item semantics without assigning hero areas.

use super::CourierSnapshot;
use crate::collectors::{
    InventoryItem,
    changes::{Changes, latest, record},
    fields::{integer, read_integer, world_position},
    players::{ENTITY_NAMES, ItemReader, SnapshotReader},
};
use crate::replay::EntityReplayState;
use crate::schema::{FieldPath, SendTableSchema};
use crate::state::entities::{Entity, EntityOp, SLOT_MASK, resolve_field};
use std::collections::HashSet;

const SLOTS: usize = 25;
const PREFIX: &str = "CDOTA_Unit_Courier";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CourierInventory {
    pub items: Vec<InventoryItem>,
    pub unknown_slots: Vec<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CourierStatus {
    pub owner_player_id: Option<i64>,
    pub hp: Option<i64>,
    pub max_hp: Option<i64>,
    pub life_state: Option<i64>,
}

/// A lifetime ends exclusively on removal or displacement, never on death.
#[derive(Debug, Clone)]
pub struct CourierHistory {
    pub(crate) handle: u32,
    pub(crate) end: Option<u32>,
    pub(crate) samples: Vec<CourierSnapshot>,
    pub(crate) status: Changes<CourierStatus>,
    pub(crate) inventory: Changes<CourierInventory>,
}

fn observed<T: Clone>(changes: &Changes<T>, tick: u32) -> Option<(u32, T)> {
    let (t, value) = latest(changes, tick);
    value.map(|v| (t, v))
}

impl CourierHistory {
    pub(crate) fn sample_at(&self, tick: u32) -> Option<CourierSnapshot> {
        if self.end.is_some_and(|end| tick >= end) {
            return None;
        }
        let n = self.samples.partition_point(|s| s.tick <= tick);
        self.samples[..n].last().copied()
    }

    pub(crate) fn status_at(&self, tick: u32) -> Option<(u32, CourierStatus)> {
        observed(&self.status, tick)
    }

    pub(crate) fn inventory_at(&self, tick: u32) -> Option<(u32, CourierInventory)> {
        observed(&self.inventory, tick)
    }

    fn sample(&mut self, state: EntityReplayState<'_>, e: &Entity) {
        let schema = state.manager.schema();
        let get = |name| integer(e, schema, name);
        let (x, y) = world_position(e, schema).unzip();
        let sample = CourierSnapshot {
            tick: state.tick,
            team: get("m_iTeamNum").unwrap_or(0),
            state: get("m_nCourierState")
                .or_else(|| get("m_iCourierState"))
                .unwrap_or(0),
            flying: get("m_bFlyingCourier").unwrap_or(0) != 0,
            x,
            y,
        };
        if self.samples.last().is_some_and(|s| s.tick == state.tick) {
            self.samples.pop();
        }
        self.samples.push(sample);
    }
}

struct Paths {
    status: [Option<FieldPath>; 4],
    items: Option<FieldPath>,
    slots: [Option<FieldPath>; SLOTS],
}

impl Paths {
    fn changed(&self, e: &Entity) -> bool {
        e.state.updated_paths().is_none_or(|paths| {
            paths.iter().any(|p| {
                self.items
                    .as_ref()
                    .is_some_and(|root| p.indices().starts_with(root.indices()))
                    || self.status.iter().flatten().any(|field| p == field)
            })
        })
    }

    fn status(&self, e: &Entity) -> Option<CourierStatus> {
        let [owner, hp, max_hp, life_state] = self.status.each_ref().map(|p| read_integer(e, p));
        let owner_player_id = owner.filter(|&id| id >= 0);
        [owner_player_id, hp, max_hp, life_state]
            .iter()
            .any(Option::is_some)
            .then_some(CourierStatus {
                owner_player_id,
                hp,
                max_hp,
                life_state,
            })
    }
}

#[derive(Default)]
pub(in crate::collectors) struct CourierTracker {
    pub(in crate::collectors) histories: Vec<CourierHistory>,
    // Only current lifetimes participate in invalidation and sampling.
    pub(in crate::collectors) live: Vec<usize>,
    paths: Vec<Option<Box<Paths>>>,
    // Reverse links include the courier itself and unresolved item slots.
    // Slots invalidate. Only full handles supply values.
    watchers: Vec<Vec<u32>>,
    pending: Vec<u32>,
    seen: HashSet<u32>,
    names_version: Option<(u64, usize, usize)>,
    epoch: Option<u64>,
    last_tick: u32,
    reader: SnapshotReader,
    items: ItemReader,
}

impl CourierTracker {
    pub(in crate::collectors) fn on_schema(&mut self, schema: &SendTableSchema) {
        self.epoch = None;
        self.reader = SnapshotReader::default();
        self.items = ItemReader::default();
        self.paths.clear();
        self.paths.resize_with(schema.serializers().len(), || None);
        for &id in schema.roots() {
            if schema.serializers()[id.index()].name.starts_with(PREFIX) {
                let path = |name: &str| resolve_field(schema, id, name);
                self.paths[id.index()] = Some(Box::new(Paths {
                    status: [
                        "m_nPlayerOwnerID",
                        "m_iHealth",
                        "m_iMaxHealth",
                        "m_lifeState",
                    ]
                    .map(path),
                    items: path("m_hItems"),
                    slots: std::array::from_fn(|i| path(&format!("m_hItems.{i:04}"))),
                }));
            }
        }
    }

    #[inline]
    pub(in crate::collectors) fn on_entity(&mut self, e: &Entity, op: EntityOp, courier: bool) {
        if courier && e.class_name.starts_with(PREFIX) {
            if op != EntityOp::UPDATED
                || e.serializer
                    .and_then(|id| self.paths.get(id.index())?.as_ref())
                    .is_none_or(|p| p.changed(e))
            {
                self.pending.push(e.index);
            }
            if op == EntityOp::UPDATED {
                return;
            }
        }
        // A new courier can also displace an item another courier held.
        if let Some(owners) = self.watchers.get(e.index as usize)
            && !owners.is_empty()
        {
            self.pending.extend_from_slice(owners);
        }
    }

    pub(in crate::collectors) fn on_packet_end(
        &mut self,
        state: EntityReplayState<'_>,
        sample: bool,
    ) {
        if state.tick < self.last_tick {
            return;
        }
        self.last_tick = state.tick;
        let epoch = state.manager.slot_epoch();
        if self.epoch != Some(epoch) {
            for i in self.live.drain(..) {
                self.histories[i].end = Some(state.tick);
            }
            self.watchers.clear();
            self.epoch = Some(epoch);
        }
        let version = state
            .string_tables
            .by_name(ENTITY_NAMES)
            .map(|t| (state.string_tables.epoch(), t.index(), t.entries().len()));
        if version != self.names_version {
            self.names_version = version;
            self.pending.extend(
                self.live
                    .iter()
                    .map(|&i| self.histories[i].handle & SLOT_MASK),
            );
        }
        let mut pending = std::mem::take(&mut self.pending);
        for idx in pending.drain(..) {
            if self.seen.insert(idx) {
                self.refresh(state, idx);
            }
        }
        self.seen.clear();
        self.pending = pending;
        if sample {
            for &i in &self.live {
                let history = &mut self.histories[i];
                if let Some(e) = state.manager.find_by_handle(history.handle) {
                    history.sample(state, e);
                }
            }
        }
    }

    fn refresh(&mut self, state: EntityReplayState<'_>, idx: u32) {
        let entity = state
            .manager
            .find(idx)
            .filter(|e| e.class_name.starts_with(PREFIX));
        let previous = self.unbind(idx, entity, state.tick);
        let Some(e) = entity else { return };
        let i = previous.unwrap_or_else(|| self.start(state, e));
        let paths = e
            .serializer
            .and_then(|id| self.paths.get(id.index())?.as_ref());
        record(
            &mut self.histories[i].status,
            state.tick,
            paths.and_then(|p| p.status(e)),
        );
        let inventory = paths.and_then(|paths| {
            let mut inv = CourierInventory {
                items: vec![],
                unknown_slots: vec![],
            };
            let handles = paths
                .slots
                .iter()
                .map(|path| read_integer(e, path).and_then(|n| u32::try_from(n).ok()));
            self.items.read(
                &mut self.reader,
                state,
                state.string_tables.by_name(ENTITY_NAMES),
                handles,
                &mut inv.items,
                &mut inv.unknown_slots,
            );
            (inv.unknown_slots.len() != SLOTS).then_some(inv)
        });
        if let Some(inv) = &inventory {
            for item in &inv.items {
                self.watch(item.handle & SLOT_MASK, idx);
            }
        }
        record(&mut self.histories[i].inventory, state.tick, inventory);
    }

    // Remove links from the previous completed packet before rebinding. A
    // missing or replaced courier closes its lifetime even without a delete.
    fn unbind(&mut self, idx: u32, entity: Option<&Entity>, tick: u32) -> Option<usize> {
        let pos = self
            .live
            .iter()
            .position(|&i| self.histories[i].handle & SLOT_MASK == idx)?;
        let i = self.live[pos];
        let history = &mut self.histories[i];
        if let Some((_, Some(inventory))) = history.inventory.last() {
            for item in &inventory.items {
                self.watchers[(item.handle & SLOT_MASK) as usize].retain(|&owner| owner != idx);
            }
        }
        if entity.is_some_and(|e| e.handle() == history.handle) {
            return Some(i);
        }
        history.end = Some(tick);
        self.live.remove(pos);
        self.watchers[idx as usize].retain(|&owner| owner != idx);
        None
    }

    fn start(&mut self, state: EntityReplayState<'_>, e: &Entity) -> usize {
        let i = self.histories.len();
        self.live.push(i);
        self.histories.push(CourierHistory {
            handle: e.handle(),
            end: None,
            samples: vec![],
            status: vec![],
            inventory: vec![],
        });
        self.watch(e.index, e.index);
        // A courier can first appear between the existing 150-tick samples.
        self.histories[i].sample(state, e);
        i
    }

    fn watch(&mut self, slot: u32, owner: u32) {
        let slot = slot as usize;
        if self.watchers.len() <= slot {
            self.watchers.resize_with(slot + 1, Vec::new);
        }
        self.watchers[slot].push(owner);
    }
}
