//! ActiveModifiers deltas (pinned Manta modifier.go and Clarity Modifiers.java).
//! On 7.41/7.42 sign-on and full snapshots contain future rows. Only live
//! updates establish membership. A row can change owners without a removal.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use prost::Message;

use super::teleport::{Channel, Incoming, Teleport};
use super::{
    Changes, ENTITY_NAMES, InventoryHistory, NULL_HANDLE, PLAYERS, SnapshotReader, record,
};
use crate::proto::{CdotaModifierBuffTableEntry as Buff, DotaModifierEntryType};
use crate::replay::EntityReplayState;
use crate::state::entities::{Entity, SLOT_MASK};
use crate::state::string_table::{StringTable, TableEntry};

const TABLE: &str = "ActiveModifiers";

/// One observed instance. Optional fields describe the latest payload only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveModifier {
    pub name: Option<Arc<str>>,
    pub parent_handle: u32,
    pub index: i32,
    pub serial_num: i32,
    pub first_observed_tick: u32,
    pub observed_tick: u32,
    pub stack_count: Option<i32>,
    pub caster_handle: Option<u32>,
    pub caster_player_id: Option<usize>,
    pub ability_handle: Option<u32>,
    pub ability_name: Option<Arc<str>>,
    pub ability_level: Option<i32>,
    pub aura_owner_handle: Option<u32>,
    pub aura_within_range: Option<bool>,
    // Exact wire bits, as for the cooldown history.
    creation_time: Option<u32>,
    duration: Option<u32>,
    // Only modifier_teleporting pays for the additional wire fields.
    channel: Option<Box<Channel>>,
}

impl ActiveModifier {
    /// Engine game time, which can change on refresh.
    pub fn creation_time_s(&self) -> Option<f32> {
        self.creation_time.map(f32::from_bits)
    }

    /// Reported duration, never used to synthesize removal.
    pub fn duration_s(&self) -> Option<f32> {
        self.duration.map(f32::from_bits)
    }

    fn identity(&self) -> (u32, i32, i32) {
        (self.parent_handle, self.index, self.serial_num)
    }
}

// Reuse a track once an instance leaves. Query work is bounded by peak
// simultaneous occupancy, independent of the number of rows ever touched.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ModifierHistory {
    available: Changes<Arc<str>>,
    tracks: Vec<Changes<ActiveModifier>>,
    travel_target: Changes<u32>,
}

// Choosing a row by iteration order would make ambiguous observations look certain.
fn unique<T>(mut rows: impl Iterator<Item = T>) -> Option<T> {
    let first = rows.next()?;
    rows.next().is_none().then_some(first)
}

impl ModifierHistory {
    pub(crate) fn teleport_at(
        &self,
        tick: u32,
        modifiers: &[ActiveModifier],
        engine_s: Option<f64>,
    ) -> Option<Teleport> {
        let modifier = unique(modifiers.iter().filter(|m| m.channel.is_some()))?;
        let (_, target) = super::latest(&self.travel_target, tick);
        Some(modifier.channel.as_ref()?.at(modifier, target, engine_s))
    }

    // Join only after all writes in the packet, including changes on non-hero
    // targets. Unrelated markers for earlier casts do not create ambiguity.
    fn target_for(&self, markers: impl Iterator<Item = Incoming>) -> Option<u32> {
        let mut markers = markers.peekable();
        markers.peek()?;
        let modifier = unique(
            self.tracks
                .iter()
                .filter_map(|track| track.last()?.1.as_ref())
                .filter(|m| m.channel.is_some()),
        )?;
        unique(markers.filter_map(|marker| marker.target_for(modifier)))
    }

    pub(crate) fn at_tick(&self, tick: u32, hero: &str) -> Option<Vec<ActiveModifier>> {
        let (_, name) = super::latest(&self.available, tick);
        if name.as_deref()? != hero {
            return None;
        }
        let mut result: Vec<_> = self
            .tracks
            .iter()
            .filter_map(|track| super::latest(track, tick).1)
            .collect();
        result.sort_unstable_by_key(ActiveModifier::identity);
        Some(result)
    }
}

#[derive(Default)]
struct Binding {
    hero: Option<(u32, Arc<str>)>,
    free_tracks: Vec<usize>,
    observed: bool,
    reset: bool,
}

#[derive(Default)]
pub(in crate::collectors::players) struct ModifierTracker {
    bindings: [Binding; PLAYERS],
    table: Option<(u64, usize)>,
    // Pending writes resolve against entities at the completed packet boundary.
    pending: Vec<(i64, Vec<u8>)>,
    // Row -> (player, reusable history track). Rows are sparse and untrusted.
    owners: HashMap<i64, (usize, usize)>,
    invalid: HashSet<i64>,
    // Travel markers can be on a creep. Track their rows independently of hero ownership.
    incoming: HashMap<i64, (usize, Incoming)>,
}

impl ModifierTracker {
    pub(in crate::collectors::players) fn queue(
        &mut self,
        epoch: u64,
        table: &StringTable,
        changes: &[TableEntry],
    ) {
        if table.name() != TABLE {
            return;
        }
        self.select_table(Some((epoch, table.index())));
        self.pending.extend(
            changes
                .iter()
                .map(|entry| (entry.index, entry.value.clone())),
        );
    }

    fn select_table(&mut self, table: Option<(u64, usize)>) {
        if self.table != table {
            self.invalidate_all();
            self.table = table;
        }
    }

    pub(in crate::collectors::players) fn invalidate_all(&mut self) {
        self.pending.clear();
        self.invalid.clear();
        self.incoming.clear();
        for binding in &mut self.bindings {
            binding.reset = true;
        }
    }

    pub(super) fn invalidate_slot(&mut self, index: u32) {
        for binding in &mut self.bindings {
            if binding
                .hero
                .as_ref()
                .is_some_and(|(h, _)| h & SLOT_MASK == index)
            {
                binding.reset = true;
            }
        }
    }

    pub(super) fn bind(&mut self, pid: usize, hero: Option<(&Entity, Arc<str>)>) {
        let binding = &mut self.bindings[pid];
        let next = hero.map(|(entity, name)| (entity.handle(), name));
        binding.reset |= binding.hero.as_ref().map(|v| v.0) != next.as_ref().map(|v| v.0);
        binding.hero = next;
    }

    fn player(&self, handle: u32) -> Option<usize> {
        self.bindings
            .iter()
            .position(|b| b.hero.as_ref().is_some_and(|v| v.0 == handle))
    }

    pub(super) fn finish_packet(
        &mut self,
        state: EntityReplayState<'_>,
        reader: &mut SnapshotReader,
        histories: &mut [InventoryHistory; PLAYERS],
    ) {
        let tables = state.string_tables;
        self.select_table(tables.by_name(TABLE).map(|t| (tables.epoch(), t.index())));
        for (pid, binding) in self.bindings.iter_mut().enumerate() {
            if std::mem::take(&mut binding.reset) {
                binding.observed = false;
                self.owners.retain(|_, (owner, _)| *owner != pid);
                self.incoming.retain(|_, (owner, _)| *owner != pid);
                binding.free_tracks.clear();
                for (slot, track) in histories[pid].modifiers.tracks.iter_mut().enumerate() {
                    binding.free_tracks.push(slot);
                    record(track, state.tick, None);
                }
            }
        }
        let mut pending = std::mem::take(&mut self.pending);
        for (row, bytes) in pending.drain(..) {
            let buff = Buff::decode(bytes.as_slice()).ok();
            self.apply(state, reader, histories, row, buff);
        }
        self.pending = pending;
        for (pid, (history, binding)) in histories.iter_mut().zip(&self.bindings).enumerate() {
            let markers = self
                .incoming
                .values()
                .filter_map(|(owner, marker)| (*owner == pid).then_some(*marker));
            let target = history.modifiers.target_for(markers);
            record(&mut history.modifiers.travel_target, state.tick, target);
            let available = binding
                .hero
                .as_ref()
                .filter(|_| binding.observed && self.invalid.is_empty())
                .map(|(_, name)| Arc::clone(name));
            record(&mut history.modifiers.available, state.tick, available);
        }
    }

    fn apply(
        &mut self,
        state: EntityReplayState<'_>,
        reader: &mut SnapshotReader,
        histories: &mut [InventoryHistory; PLAYERS],
        row: i64,
        buff: Option<Buff>,
    ) {
        self.incoming.remove(&row);
        let previous = self.owners.remove(&row).and_then(|(pid, slot)| {
            self.bindings[pid].free_tracks.push(slot);
            let track = &mut histories[pid].modifiers.tracks[slot];
            let prev = track
                .last()?
                .1
                .as_ref()
                .map(|v| (v.identity(), v.first_observed_tick));
            record(track, state.tick, None);
            prev
        });
        // A malformed replacement could belong to any hero. Keep the set
        // unknown until that row is superseded or the registry resets.
        let Some((buff, identity, kind)) = buff.and_then(valid_entry) else {
            self.invalid.insert(row);
            return;
        };
        self.invalid.remove(&row);
        let (parent, index, serial_num) = identity;
        if kind == DotaModifierEntryType::Removed {
            return;
        }
        let name = buff
            .modifier_class
            .and_then(|class| {
                state
                    .string_tables
                    .by_name("ModifierNames")?
                    .get(i64::from(class))
            })
            .filter(|e| !e.key.is_empty())
            .map(|e| &e.key);
        if name.map(Arc::as_ref) == Some("modifier_boots_of_travel_incoming")
            && let Some(marker) = Incoming::from_buff(&buff, parent)
            && let Some(owner) = self.player(marker.caster)
        {
            self.incoming.insert(row, (owner, marker));
        }
        let Some(pid) = self.player(parent) else {
            return;
        };
        let name = name.cloned();
        let first = previous
            .filter(|(key, _)| *key == identity)
            .map_or(state.tick, |(_, tick)| tick);
        let handle = |v: Option<u32>| v.filter(|&h| h != NULL_HANDLE);
        let caster = handle(buff.caster);
        let ability = handle(buff.ability);
        let ability_name = ability
            .and_then(|h| state.manager.find_by_handle(h))
            .and_then(|e| {
                reader.entity_name(
                    state.manager.schema(),
                    state.string_tables.by_name(ENTITY_NAMES),
                    e,
                )
            })
            .filter(|name| !name.is_empty());
        let value = ActiveModifier {
            channel: (name.as_deref() == Some("modifier_teleporting"))
                .then(|| Box::new(Channel::from_buff(&buff))),
            name,
            parent_handle: parent,
            index,
            serial_num,
            first_observed_tick: first,
            observed_tick: state.tick,
            stack_count: buff.stack_count,
            caster_handle: caster,
            caster_player_id: caster.and_then(|h| self.player(h)),
            ability_handle: ability,
            ability_name,
            ability_level: buff.ability_level,
            aura_owner_handle: handle(buff.aura_owner),
            aura_within_range: buff.aura_within_range,
            creation_time: buff
                .creation_time
                .filter(|v| v.is_finite())
                .map(f32::to_bits),
            duration: buff.duration.filter(|v| v.is_finite()).map(f32::to_bits),
        };
        let tracks = &mut histories[pid].modifiers.tracks;
        let slot = self.bindings[pid].free_tracks.pop().unwrap_or_else(|| {
            tracks.push(Vec::new());
            tracks.len() - 1
        });
        record(&mut tracks[slot], state.tick, Some(value));
        self.owners.insert(row, (pid, slot));
        self.bindings[pid].observed = true;
    }
}

fn valid_entry(buff: Buff) -> Option<(Buff, (u32, i32, i32), DotaModifierEntryType)> {
    let kind = DotaModifierEntryType::try_from(
        buff.entry_type
            .unwrap_or(DotaModifierEntryType::Active as i32),
    )
    .ok()?;
    let parent = buff.parent.filter(|&h| h != NULL_HANDLE)?;
    let id = (parent, buff.index?, buff.serial_num?);
    Some((buff, id, kind))
}
