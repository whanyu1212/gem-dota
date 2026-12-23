//! Player snapshots from entity callbacks and OpenDota's pre-delta tick-start interval.

mod cells;
mod identity;
mod inventory;
mod sampling;
mod scoreboard;
mod snapshot;
mod tick_start;

use std::collections::{BTreeMap, HashMap};

pub use cells::od_cell_index;
use inventory::InventoryTracker;
pub use inventory::{
    ActiveModifier, Cooldown, CooldownKind, HeroFacing, HeroInventory, HeroTimer, InventoryHistory,
    InventoryItem, Teleport,
};
pub use scoreboard::{CounterRise, ScoreboardRow};
pub use snapshot::PlayerSnapshot;
pub use tick_start::{IntervalSample, LaneSample, StartingItem};

use crate::collectors::visibility::CanonicalHeroes;
use crate::replay::{EntityReplayState, Replay};
use crate::schema::SendTableSchema;
use crate::state::{
    combat_log::{CombatLogEntry, CombatLogType},
    entities::{Entity, EntityOp},
    string_table::{StringTable, TableEntry},
};

use identity::PlayerIdentity;
pub(super) use identity::hero_aliases;
pub(super) use inventory::ItemReader;
use sampling::{SampleKind, Sampling};
use scoreboard::Scoreboard;
pub(super) use snapshot::SnapshotReader;
use tick_start::TickStart;

const RESOURCE_CLASS: &str = "CDOTA_PlayerResource";
pub(super) const ENTITY_NAMES: &str = "EntityNames";

/// The last named dense snapshot for one logical player slot.
#[derive(Debug, PartialEq, Eq)]
pub struct TerminalHero {
    pub player_id: usize,
    pub npc_name: String,
    pub team: i64,
}

/// One hero alias becoming available before a combat entry is dispatched.
#[derive(Debug, PartialEq, Eq)]
pub struct CombatNameUpdate {
    pub combat_log_index: usize,
    pub npc_name: String,
    pub player_id: usize,
}

/// Dense and minute samples and the player records used by result assembly.
#[derive(Debug, Default, PartialEq)]
pub struct PlayerRecords {
    pub inventories: Option<Box<[InventoryHistory; 10]>>,
    pub snapshots: Vec<PlayerSnapshot>,
    pub minute_snapshots: Vec<PlayerSnapshot>,
    pub terminal_heroes: Vec<TerminalHero>,
    pub scoreboard: Vec<ScoreboardRow>,
    pub kill_ticks: Vec<CounterRise>,
    pub death_ticks: Vec<CounterRise>,
    pub assist_ticks: Vec<CounterRise>,
    pub resource_indices: Option<[usize; 10]>,
    pub starting_items: Vec<StartingItem>,
    pub first_snapshot_tick: BTreeMap<usize, u32>,
    pub lane_samples: Vec<LaneSample>,
    pub interval_samples: Vec<IntervalSample>,
    pub combat_name_updates: Vec<CombatNameUpdate>,
    combat_log_count: usize,
}

#[derive(Default)]
struct CombatTotals {
    damage: i64,
    healing: i64,
    deaths: i64,
    stuns: f64,
}

#[derive(Default)]
pub(super) struct PlayerCollector {
    identity: PlayerIdentity,
    reader: SnapshotReader,
    inventory: Option<Box<InventoryTracker>>,
    scoreboard: Scoreboard,
    sampling: Sampling,
    tick_start: TickStart,
    totals: [CombatTotals; 10],
    extra_totals: HashMap<usize, CombatTotals>,
    records: PlayerRecords,
}

impl PlayerCollector {
    #[inline]
    fn totals_mut(&mut self, id: usize) -> &mut CombatTotals {
        if id < self.totals.len() {
            &mut self.totals[id]
        } else {
            self.extra_totals.entry(id).or_default()
        }
    }

    #[inline]
    fn totals_get(&self, id: usize) -> Option<&CombatTotals> {
        if id < self.totals.len() {
            Some(&self.totals[id])
        } else {
            self.extra_totals.get(&id)
        }
    }

    pub(super) fn enable_inventory(&mut self) {
        self.inventory = Some(Box::default());
        self.records.inventories = Some(Box::default());
    }

    #[inline]
    pub(super) fn inventory_change(&mut self, entity: &Entity, op: EntityOp, hero: bool) {
        if let Some(tracker) = self.inventory.as_mut() {
            tracker.on_entity(entity, op, hero);
        }
    }

    pub(super) fn on_string_table_update(
        &mut self,
        epoch: u64,
        table: &StringTable,
        changes: &[TableEntry],
    ) {
        if let Some(tracker) = &mut self.inventory {
            tracker.modifiers.queue(epoch, table, changes);
        }
    }

    pub(super) fn observe_inventory(&mut self, replay: &Replay, canonical: &CanonicalHeroes) {
        if let (Some(tracker), Some(histories)) =
            (&mut self.inventory, &mut self.records.inventories)
        {
            let Some(state) = replay.entity_state() else {
                // A missing schema must not accumulate pending rows across packets.
                tracker.modifiers.invalidate_all();
                return;
            };
            tracker.on_packet_end(
                state,
                canonical,
                &self.identity,
                &mut self.reader,
                histories,
            );
        }
    }

    pub(super) fn on_schema(&mut self, schema: &SendTableSchema) {
        self.identity.on_schema(schema);
        self.reader = SnapshotReader::default();
        if let Some(tracker) = self.inventory.as_deref_mut() {
            tracker.on_schema(schema);
        }
        self.scoreboard.on_schema(schema);
    }

    #[inline]
    pub(super) fn sampling_started(&self) -> bool {
        self.sampling.started()
    }

    #[inline]
    pub(super) fn observe_start_or_displace(
        &mut self,
        state: EntityReplayState<'_>,
        entity: &Entity,
        displaced: Option<Box<Entity>>,
        canonical: &CanonicalHeroes,
    ) {
        if let Some(displaced) = displaced {
            self.identity.displace(entity, displaced);
        }
        if self.sampling.observe_start(state) {
            self.sample(state, SampleKind::Minute, canonical);
        }
    }

    pub(super) fn on_entity_with_sig(
        &mut self,
        state: EntityReplayState<'_>,
        canonical: &CanonicalHeroes,
        controller_slot: Option<usize>,
        entity: &Entity,
        op: EntityOp,
        path_sig: u64,
    ) {
        let refreshed_resource =
            entity.class_name.as_ref() == RESOURCE_CLASS && !op.has(EntityOp::DELETED);
        let should_sample = self.identity.observe_with_sig(
            state.manager,
            canonical,
            controller_slot,
            entity,
            op,
            path_sig,
        );
        let combat_log_index = self.records.combat_log_count;
        self.records
            .combat_name_updates
            .extend(
                self.identity
                    .take_name_updates()
                    .into_iter()
                    .map(|(npc_name, player_id)| CombatNameUpdate {
                        combat_log_index,
                        npc_name,
                        player_id,
                    }),
            );
        if refreshed_resource {
            let current_rows = self.identity.resource_indices(canonical);
            if self.records.resource_indices.is_some()
                && self.records.resource_indices != current_rows
            {
                self.scoreboard.reset();
            }
            self.records.resource_indices = current_rows;
            self.scoreboard
                .record_changes(state.tick, entity, canonical, &mut self.records);
        }

        if should_sample {
            if let Some(kind) = self.sampling.on_change(state) {
                self.sample(state, kind, canonical);
            }
        }
    }

    pub(super) fn on_tick_start(
        &mut self,
        state: EntityReplayState<'_>,
        canonical: &CanonicalHeroes,
    ) {
        self.tick_start.sample(
            state,
            &self.identity,
            canonical,
            &mut self.reader,
            self.sampling.ended(),
            &mut self.records,
        );
    }

    pub(super) fn on_game_end(
        &mut self,
        state: Option<EntityReplayState<'_>>,
        canonical: &CanonicalHeroes,
    ) {
        self.sampling.end();
        let Some(state) = state else {
            return;
        };
        self.sample(state, SampleKind::Dense, canonical);
        if let Some(resource) = self.identity.resource(state.manager) {
            self.records.scoreboard = self.scoreboard.final_rows(resource, canonical);
        }
    }

    pub(super) fn on_combat_log(&mut self, entry: &CombatLogEntry) {
        self.records.combat_log_count += 1;
        match entry.log_type {
            CombatLogType::Damage if entry.target_is_hero && !entry.target_is_illusion => {
                if let Some(id) = self.identity.source_to_pid(entry) {
                    self.totals_mut(id).damage += i64::from(entry.value);
                }
            }
            CombatLogType::Heal if entry.target_is_hero && !entry.target_is_illusion => {
                let source = if entry.damage_source_name.is_empty() {
                    &entry.attacker_name
                } else {
                    &entry.damage_source_name
                };
                if &entry.target_name != source {
                    if let Some(id) = self.identity.source_to_pid(entry) {
                        self.totals_mut(id).healing += i64::from(entry.value);
                    }
                }
            }
            CombatLogType::Death if entry.target_is_hero && !entry.will_reincarnate => {
                if let Some(id) = self.identity.hero_to_pid(&entry.target_name) {
                    self.totals_mut(id).deaths += 1;
                }
            }
            _ => {}
        }
        if entry.stun_duration > 0.0 && entry.attacker_is_hero {
            if let Some(id) = self.identity.hero_to_pid(&entry.attacker_name) {
                self.totals_mut(id).stuns += f64::from(entry.stun_duration);
            }
        }
    }

    fn sample(
        &mut self,
        state: EntityReplayState<'_>,
        kind: SampleKind,
        canonical: &CanonicalHeroes,
    ) {
        let names = state.string_tables.by_name(ENTITY_NAMES);
        let manager = state.manager;
        let dense = matches!(kind, SampleKind::Dense);
        for (player, hero) in self.identity.selected(manager, canonical) {
            let mut row = self
                .reader
                .build_with_items(manager, names, hero, state.tick, player, dense);
            row.game_time_s = state.clock.game_time_s;
            let team_data = self.identity.team_data(manager, Some(row.team));
            self.reader.overlay(
                &mut row,
                manager.schema(),
                team_data,
                self.identity.team_slot(canonical, player),
                self.identity.resource(manager),
                self.identity.resource_index(canonical, player),
            );
            if let Some(totals) = self.totals_get(player) {
                row.total_hero_damage = totals.damage;
                row.total_hero_healing = totals.healing;
                row.total_deaths = totals.deaths;
                row.total_stuns = totals.stuns;
            }
            match kind {
                SampleKind::Dense => {
                    if state.clock.tick_start_raw_s.is_none() {
                        self.records.capture_starting_items(
                            state.tick,
                            player,
                            &row.npc_name,
                            &row.items,
                            self.identity.hero_to_pid(&row.npc_name),
                        );
                    }
                    self.records.snapshots.push(row);
                }
                SampleKind::Minute => self.records.minute_snapshots.push(row),
            }
        }
    }

    pub(super) fn finish(mut self) -> PlayerRecords {
        let mut latest = [None; 10];
        for row in self.records.snapshots.iter().rev() {
            if let Some(slot) = latest.get_mut(row.player_id) {
                if slot.is_none_or(|previous: &PlayerSnapshot| {
                    previous.npc_name.is_empty() && !row.npc_name.is_empty()
                }) {
                    *slot = Some(row);
                }
            }
        }
        self.records.terminal_heroes = latest
            .into_iter()
            .flatten()
            .map(|row| TerminalHero {
                player_id: row.player_id,
                npc_name: row.npc_name.to_string(),
                team: row.team,
            })
            .collect();
        self.records
    }

    pub(super) fn finish_for_match(self) -> PlayerRecords {
        self.records
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inventory_buffers_are_opt_in() {
        let mut collector = PlayerCollector::default();
        assert!(collector.inventory.is_none());
        assert!(collector.records.inventories.is_none());
        collector.enable_inventory();
        assert!(collector.inventory.is_some());
        assert!(collector.finish_for_match().inventories.is_some());
    }

    #[test]
    fn takes_last_named_hero() {
        let mut collector = PlayerCollector::default();
        for (player_id, name, team) in [
            (0, "npc_dota_hero_axe", 2),
            (1, "", 3),
            (0, "npc_dota_hero_lina", 3),
            (1, "", 2),
            (0, "", 2),
        ] {
            collector.records.snapshots.push(PlayerSnapshot {
                player_id,
                npc_name: name.into(),
                team,
                ..PlayerSnapshot::default()
            });
        }
        assert_eq!(
            collector.finish().terminal_heroes,
            [
                TerminalHero {
                    player_id: 0,
                    npc_name: "npc_dota_hero_lina".into(),
                    team: 3,
                },
                TerminalHero {
                    player_id: 1,
                    npc_name: String::new(),
                    team: 2
                },
            ]
        );
    }
}
