//! OpenDota-style interval samples, gold ledgers and terminal player counters.
//! The timing follows OpenDota's Parse.java tick-start polling. The ledger and
//! buyback fields themselves are validated against replays as in gem's Python extractors.

mod buybacks;
mod hero_names;
mod team_data;

use std::collections::HashMap;

use crate::replay::Replay;
use crate::schema::{FieldPath, SendTableSchema, SerializerId};
use crate::state::entities::{Entity, EntityManager, EntityOp};
#[cfg(test)]
use crate::state::string_table::StringTable;
use crate::state::string_table::StringTables;

#[cfg(test)]
use super::fields::UNCOMPUTED_SIG;
use super::fields::{as_coordinate, read_integer, resolve};
pub use buybacks::BuybackSpend;
use buybacks::BuybackTracker;
use hero_names::{EntityNamesSource, HeroNames};
pub use team_data::GoldLedger;
use team_data::{FrameValues, TeamData, TeamPaths};

const SLOTS: usize = 5;
const TEAM_RADIANT: u8 = 2;
const TEAM_DIRE: u8 = 3;
const PLAYERS: usize = 10;
const RESOURCE_ROWS: usize = 30;
const INTERVAL_S: i64 = 60;
const FINAL_GRACE_S: i64 = 15;
const RESOURCE: &str = "CDOTA_PlayerResource";

/// The ledger attached to one mapped player's interval or game-end sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LedgerSample {
    pub tick: u32,
    pub time_s: i64,
    pub player_id: usize,
    pub team: u8,
    pub team_slot: usize,
    /// A required field was unavailable when this is None.
    pub ledger: Option<GoldLedger>,
}

/// One mapped player's team-data totals at a minute boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntervalSnapshot {
    pub tick: u32,
    pub time_s: i64,
    pub player_id: usize,
    pub player_slot: usize,
    pub team: u8,
    pub team_slot: usize,
    pub hero_name: String,
    pub gold: i64,
    pub xp: i64,
    pub lh: i64,
    pub dn: i64,
    pub net_worth: i64,
    pub camps_stacked: Option<i64>,
    pub tower_damage: Option<i64>,
    pub hero_damage: Option<i64>,
    pub ledger: Option<GoldLedger>,
}

impl From<&IntervalSnapshot> for LedgerSample {
    fn from(row: &IntervalSnapshot) -> Self {
        Self {
            tick: row.tick,
            time_s: row.time_s,
            player_id: row.player_id,
            team: row.team,
            team_slot: row.team_slot,
            ledger: row.ledger,
        }
    }
}

/// The final team-data and PlayerResource scalars for one logical player.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct IntervalPlayerStats {
    pub camps_stacked: i64,
    pub creeps_stacked: i64,
    pub obs_placed: i64,
    pub sen_placed: i64,
    pub rune_pickups: i64,
    pub tower_kills: i64,
    pub teamfight_participation: f64,
    pub firstblood_claimed: i64,
}

#[derive(Default)]
struct PlayerSlot {
    team: u8,
    slot: usize,
    resource_row: usize,
    scalars: ResourceScalars,
}

#[derive(Default, Clone, Copy)]
struct ResourceScalars {
    participation: f64,
    first_blood: i64,
}

// A failed CREATE can install a new object with the same index and serial
// without sending a callback. The manager boxes each occupant separately.
#[derive(PartialEq, Eq)]
struct ResourceIdentity {
    index: u32,
    serial: u32,
    address: usize,
}

impl From<&Entity> for ResourceIdentity {
    fn from(entity: &Entity) -> Self {
        Self {
            index: entity.index,
            serial: entity.serial,
            address: std::ptr::from_ref(entity).addr(),
        }
    }
}

struct ResourcePaths {
    team: Option<FieldPath>,
    slot: Option<FieldPath>,
    participation: Option<FieldPath>,
    first_blood: Option<FieldPath>,
}

impl ResourcePaths {
    fn for_row(row: usize, schema: &SendTableSchema, entity: &Entity) -> Self {
        let team_field = |name| {
            resolve(
                entity,
                schema,
                &format!("m_vecPlayerTeamData.{row:04}.{name}"),
            )
        };
        Self {
            team: resolve(
                entity,
                schema,
                &format!("m_vecPlayerData.{row:04}.m_iPlayerTeam"),
            ),
            slot: team_field("m_iTeamSlot"),
            participation: team_field("m_flTeamFightParticipation"),
            first_blood: team_field("m_iFirstBloodClaimed"),
        }
    }

    fn read(&self, entity: &Entity, resource_row: usize) -> Option<PlayerSlot> {
        let team = u8::try_from(read_integer(entity, &self.team)?).ok()?;
        if !matches!(team, TEAM_RADIANT | TEAM_DIRE) {
            return None;
        }
        let slot = usize::try_from(read_integer(entity, &self.slot)?).ok()?;
        Some(PlayerSlot {
            team,
            slot,
            resource_row,
            scalars: self.scalars(entity),
        })
    }

    fn scalars(&self, entity: &Entity) -> ResourceScalars {
        ResourceScalars {
            participation: self
                .participation
                .as_ref()
                .and_then(|path| entity.state.get(path))
                .and_then(as_coordinate)
                .unwrap_or_default(),
            first_blood: read_integer(entity, &self.first_blood).unwrap_or_default(),
        }
    }
}

/// Tracks buyback spends, minute ledgers, and the terminal ledger without assembling results.
#[derive(Default)]
pub(super) struct GoldLedgerCollector {
    pub(super) buybacks: BuybackTracker,
    pub(super) intervals: Vec<IntervalSnapshot>,
    hero_names: HeroNames,
    pub(super) final_ledgers: Vec<LedgerSample>,
    resource: Option<ResourceIdentity>,
    player_paths: Vec<Option<[ResourcePaths; RESOURCE_ROWS]>>,
    team_paths: Vec<Option<TeamPaths>>,
    players: Vec<PlayerSlot>,
    teams: [TeamData; 2],
    zero_candidates: HashMap<i64, Vec<IntervalSnapshot>>,
    last_raw_time_s: Option<i64>,
    pending: Option<(i64, u32)>,
    last_queued_s: Option<i64>,
    last_emitted_s: Option<i64>,
    initial_pending: bool,
    ended: bool,
}

impl GoldLedgerCollector {
    pub(super) fn on_schema(&mut self, schema: &SendTableSchema) {
        self.buybacks.on_schema(schema);
        self.hero_names.on_schema();
        self.resource = None;
        self.player_paths.clear();
        self.team_paths.clear();
        for team in &mut self.teams {
            team.invalidate_entity();
        }
    }

    pub(super) fn matches_buyback_serializer(&self, serializer: SerializerId) -> bool {
        self.buybacks.matches_serializer(serializer)
    }

    #[inline]
    pub(super) fn clear_resource_if_at(&mut self, index: u32) {
        if self
            .resource
            .as_ref()
            .is_some_and(|resource| resource.index == index)
        {
            self.resource = None;
        }
    }

    pub(super) fn on_displaced(&mut self, schema: &SendTableSchema, displaced: &Entity) {
        let Some(team) = data_team(&displaced.class_name) else {
            return;
        };
        let tracked = &mut self.teams[team_index(team)];
        let identity = (displaced.index, displaced.serial);
        if tracked.last_entity() != Some(identity) {
            return;
        }
        let Some((tick, _)) = tracked.take_dirty() else {
            return;
        };
        let Some(serializer) = displaced.serializer else {
            return;
        };
        let idx = serializer.index();
        if idx >= self.team_paths.len() {
            self.team_paths.resize_with(idx + 1, || None);
        }
        let team_paths =
            self.team_paths[idx].get_or_insert_with(|| TeamPaths::for_entity(schema, displaced));
        let values = std::array::from_fn(|slot| team_paths.slots[slot].read(displaced));
        tracked.observe(Some(identity), tick, values, false);
    }

    #[cfg(test)]
    pub(super) fn on_entity(
        &mut self,
        tick: u32,
        manager: &EntityManager,
        entity: &Entity,
        op: EntityOp,
    ) {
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
        let schema = manager.schema();
        self.buybacks
            .on_entity_with_sig(tick, schema, entity, op, path_sig);
        if entity.class_name.as_ref() == RESOURCE {
            self.resource = (!op.has(EntityOp::DELETED)).then(|| entity.into());
            self.players.clear();
            if !op.has(EntityOp::DELETED) {
                self.scan_player_slots(schema, entity);
            }
            return;
        }
        // Release the live binding before another allocation can reuse its
        // address. The last observed scalars still belong to the displaced resource.
        if op.has(EntityOp::CREATED)
            && self
                .resource
                .as_ref()
                .is_some_and(|resource| resource.index == entity.index)
        {
            self.resource = None;
        }
        let Some(team) = data_team(&entity.class_name) else {
            return;
        };
        let tracked = &mut self.teams[team_index(team)];
        if op.has(EntityOp::DELETED) {
            tracked.present = false;
            tracked.invalidate_entity();
            return;
        }
        let identity = (entity.index, entity.serial);
        if let Some(serializer) = entity.serializer {
            let idx = serializer.index();
            if idx >= self.team_paths.len() {
                self.team_paths.resize_with(idx + 1, || None);
            }
            let team_paths =
                self.team_paths[idx].get_or_insert_with(|| TeamPaths::for_entity(schema, entity));
            let updated = entity.state.updated_paths();
            let counters_changed = op != EntityOp::UPDATED
                || updated.is_none_or(|paths| team_paths.watches_counters(paths, path_sig));
            if counters_changed {
                for (slot, slot_paths) in team_paths.slots.iter().enumerate() {
                    slot_paths.update_counters(entity, &mut tracked.counters[slot]);
                }
            }
            let data_team_changed = team_paths.data_team_root.is_none_or(|root| {
                updated.is_none_or(|paths| paths.iter().any(|p| p.first_component() == Some(root)))
            });
            let retain_previous = self.last_emitted_s.is_none();
            if op == EntityOp::UPDATED
                && tracked.present
                && !data_team_changed
                && tracked.last_entity() == Some(identity)
            {
                if tracked.is_dirty() {
                    tracked.mark_dirty(identity, tick);
                    return;
                }
                if tracked.touch(identity, tick, retain_previous) {
                    return;
                }
            }
            if !retain_previous
                && manager
                    .find(entity.index)
                    .is_some_and(|live| std::ptr::eq(live, entity))
            {
                tracked.mark_dirty(identity, tick);
            } else {
                let values = std::array::from_fn(|slot| team_paths.slots[slot].read(entity));
                tracked.observe(Some(identity), tick, values, retain_previous);
            }
        } else {
            tracked.observe(
                None,
                tick,
                FrameValues::default(),
                self.last_emitted_s.is_none(),
            );
        }
    }

    fn scan_player_slots(&mut self, schema: &SendTableSchema, entity: &Entity) {
        let Some(serializer) = entity.serializer else {
            return;
        };
        let idx = serializer.index();
        if idx >= self.player_paths.len() {
            self.player_paths.resize_with(idx + 1, || None);
        }
        let paths = self.player_paths[idx].get_or_insert_with(|| {
            std::array::from_fn(|row| ResourcePaths::for_row(row, schema, entity))
        });
        self.players.extend(
            paths
                .iter()
                .enumerate()
                .filter_map(|(index, row)| row.read(entity, index))
                .take(PLAYERS),
        );
    }

    pub(super) fn team_slots(&self) -> Vec<(u8, usize, usize)> {
        self.players
            .iter()
            .enumerate()
            .map(|(player_id, player)| (player.team, player.slot, player_id))
            .collect()
    }

    pub(super) fn terminal_stats(
        &self,
        manager: Option<&EntityManager>,
    ) -> [IntervalPlayerStats; PLAYERS] {
        // A truncated field update can mutate the retained PlayerResource without
        // completing its callback. Python reads these two scalars at finish.
        let live = self.resource.as_ref().and_then(|identity| {
            let entity = manager?.find(identity.index)?;
            if *identity != ResourceIdentity::from(entity) {
                return None;
            }
            Some((
                entity,
                self.player_paths
                    .get(entity.serializer?.index())?
                    .as_ref()?,
            ))
        });
        std::array::from_fn(|id| {
            let Some(player) = self.players.get(id) else {
                return IntervalPlayerStats::default();
            };
            let [
                camps_stacked,
                creeps_stacked,
                obs_placed,
                sen_placed,
                rune_pickups,
                tower_kills,
            ] = self.teams[team_index(player.team)]
                .counters
                .get(player.slot)
                .copied()
                .unwrap_or_default();
            let scalars = live.map_or(player.scalars, |(entity, paths)| {
                paths[player.resource_row].scalars(entity)
            });
            IntervalPlayerStats {
                camps_stacked,
                creeps_stacked,
                obs_placed,
                sen_placed,
                rune_pickups,
                tower_kills,
                teamfight_participation: scalars.participation,
                firstblood_claimed: scalars.first_blood,
            }
        })
    }

    #[cfg(test)]
    pub(super) fn on_hero_entity(
        &mut self,
        schema: &SendTableSchema,
        names: Option<&StringTable>,
        entity: &Entity,
        op: EntityOp,
    ) {
        let source = names.map_or(EntityNamesSource::None, EntityNamesSource::Table);
        self.hero_names
            .observe_with_sig(schema, source, entity, op, UNCOMPUTED_SIG);
    }

    pub(super) fn on_hero_tables_with_sig(
        &mut self,
        schema: &SendTableSchema,
        tables: &StringTables,
        entity: &Entity,
        op: EntityOp,
        path_sig: u64,
    ) {
        self.hero_names.observe_with_sig(
            schema,
            EntityNamesSource::Tables(tables),
            entity,
            op,
            path_sig,
        );
    }

    pub(super) fn on_tick_start(&mut self, replay: &Replay, net_tick: u32) {
        if self.ended {
            return;
        }
        let time_s = replay.clock.game_time_s;
        if self.last_emitted_s.is_none() {
            self.record_zero_candidate(replay);
            if let Some(time_s) = time_s.filter(|time| *time >= 0) {
                self.emit_zero_candidate(replay, time_s);
            }
        }
        if self.pending.is_none() {
            if let Some(time_s) = time_s.filter(|time| {
                *time >= 0 && time % INTERVAL_S == 0 && Some(*time) != self.last_queued_s
            }) {
                self.last_queued_s = Some(time_s);
                if time_s == 0 && self.last_emitted_s.is_none() {
                    self.try_emit(replay.entity_manager.as_ref(), replay.tick, time_s, true);
                    if self.last_emitted_s == Some(0) {
                        return;
                    }
                }
                self.pending = Some((time_s, net_tick));
            }
        }
        let Some((time_s, queued_tick)) = self.pending else {
            return;
        };
        if net_tick > queued_tick {
            self.try_emit(
                replay.entity_manager.as_ref(),
                replay.tick,
                time_s,
                time_s == 0 && self.last_emitted_s.is_none(),
            );
            if self.last_emitted_s == Some(time_s) {
                self.pending = None;
            }
        }
    }

    fn record_zero_candidate(&mut self, replay: &Replay) {
        let Some(raw) = replay
            .clock
            .tick_start_raw_s
            .filter(|raw| Some(*raw) != self.last_raw_time_s)
        else {
            return;
        };
        self.last_raw_time_s = Some(raw);
        if self.ready() {
            let batch = self.build_batch(replay.tick, 0, false);
            if !batch.is_empty() {
                self.zero_candidates.insert(raw, batch);
            }
            self.zero_candidates
                .retain(|time, _| *time >= raw.saturating_sub(2));
        }
    }

    fn emit_zero_candidate(&mut self, replay: &Replay, game_time_s: i64) {
        let Some(anchor) = replay
            .clock
            .raw_time_s
            .and_then(|raw| raw.checked_sub(game_time_s))
        else {
            return;
        };
        // PlayerResource can still be filling in. An incomplete pre-horn batch
        // cannot replace the boundary read with the current player mapping.
        if let Some(batch) = self
            .zero_candidates
            .get(&anchor)
            .filter(|batch| batch.len() == self.players.len())
        {
            self.intervals.extend_from_slice(batch);
            self.last_queued_s = Some(0);
            self.mark_emitted(0);
        }
    }

    fn ready(&self) -> bool {
        !self.players.is_empty()
            && self
                .players
                .iter()
                .all(|player| self.teams[team_index(player.team)].present)
    }

    fn materialize_dirty_teams(&mut self, manager: Option<&EntityManager>) {
        let Some(manager) = manager else {
            return;
        };
        for (slot_idx, tracked) in self.teams.iter_mut().enumerate() {
            let expected_team = if slot_idx == 0 {
                TEAM_RADIANT
            } else {
                TEAM_DIRE
            };
            let Some((tick, (index, serial))) = tracked.take_dirty() else {
                continue;
            };
            let Some(entity) = manager
                .find(index)
                .filter(|e| e.serial == serial && data_team(&e.class_name) == Some(expected_team))
            else {
                continue;
            };
            let Some(serializer) = entity.serializer else {
                continue;
            };
            let Some(team_paths) = self
                .team_paths
                .get(serializer.index())
                .and_then(Option::as_ref)
            else {
                continue;
            };
            let values = std::array::from_fn(|slot| team_paths.slots[slot].read(entity));
            tracked.observe(Some((index, serial)), tick, values, false);
        }
    }

    fn try_emit(
        &mut self,
        manager: Option<&EntityManager>,
        tick: u32,
        time_s: i64,
        prefer_previous: bool,
    ) {
        if time_s == 0 && self.last_emitted_s.is_none() {
            self.initial_pending = true;
        }
        if !self.ready() {
            return;
        }
        let initial = self.initial_pending && self.last_emitted_s.is_none();
        let boundary = if initial { 0 } else { time_s };
        if boundary % INTERVAL_S != 0 || self.last_emitted_s.is_some_and(|last| boundary <= last) {
            return;
        }
        self.materialize_dirty_teams(manager);
        let batch = self.build_batch(tick, boundary, prefer_previous);
        if !batch.is_empty() {
            self.intervals.extend(batch);
            self.mark_emitted(boundary);
        }
    }

    fn mark_emitted(&mut self, time_s: i64) {
        self.initial_pending = false;
        self.last_emitted_s = Some(time_s);
        for team in &mut self.teams {
            team.discard_previous();
        }
        self.zero_candidates.clear();
    }

    pub(super) fn on_game_end(&mut self, replay: &Replay) {
        self.materialize_dirty_teams(replay.entity_manager.as_ref());
        let end_time_s = replay.clock.combat_log_time_s.or(replay.clock.game_time_s);
        if let Some((last, end)) = self.last_emitted_s.zip(end_time_s) {
            if let Some(next) = last.checked_add(INTERVAL_S) {
                if end
                    .checked_sub(next)
                    .is_some_and(|late| (0..=FINAL_GRACE_S).contains(&late))
                {
                    let batch = self.build_batch(replay.tick, next, false);
                    self.intervals.extend(batch);
                }
            }
        }
        let tick = replay.messages.post_game_tick.unwrap_or(replay.tick);
        let time_s = replay.clock.game_time_s.unwrap_or_default();
        self.final_ledgers = self
            .build_batch(tick, time_s, false)
            .into_iter()
            .filter(|sample| sample.ledger.is_some())
            .map(|sample| LedgerSample::from(&sample))
            .collect();
        self.ended = true;
    }

    fn build_batch(&self, tick: u32, time_s: i64, prefer_previous: bool) -> Vec<IntervalSnapshot> {
        self.players
            .iter()
            .enumerate()
            .filter_map(|(player_id, player)| {
                let values = self.teams[team_index(player.team)].values(prefer_previous)?;
                let slot = values.get(player.slot).copied().unwrap_or_default();
                Some(IntervalSnapshot {
                    tick,
                    time_s,
                    player_id,
                    team: player.team,
                    team_slot: player.slot,
                    player_slot: player.slot + if player.team == TEAM_DIRE { 128 } else { 0 },
                    hero_name: self.hero_names.name(player_id).to_owned(),
                    gold: slot.gold,
                    xp: slot.xp,
                    lh: slot.lh,
                    dn: slot.dn,
                    net_worth: slot.net_worth,
                    camps_stacked: slot.camps_stacked,
                    tower_damage: slot.tower_damage,
                    hero_damage: slot.hero_damage,
                    ledger: slot.ledger,
                })
            })
            .collect()
    }
}

pub(super) fn team_slot_field(slot: usize, field: &str) -> String {
    format!("m_vecDataTeam.{slot:04}.{field}")
}

fn data_team(class: &str) -> Option<u8> {
    match class {
        "CDOTADataRadiant" | "CDOTA_DataRadiant" => Some(TEAM_RADIANT),
        "CDOTADataDire" | "CDOTA_DataDire" => Some(TEAM_DIRE),
        _ => None,
    }
}

fn team_index(team: u8) -> usize {
    usize::from(team == TEAM_DIRE)
}

#[cfg(test)]
mod tests;
