//! Gold-ledger capture from team-data entities at the interval and game-end boundaries.
//! The timing follows OpenDota's Parse.java tick-start polling. The ledger and
//! buyback fields themselves are validated against replays as in gem's Python extractors.

mod buybacks;

use std::collections::HashMap;

use crate::replay::Replay;
use crate::schema::{FieldPath, SendTableSchema, SerializerId};
use crate::state::entities::{Entity, EntityManager, EntityOp};

use super::fields::{read_integer, resolve};
pub use buybacks::BuybackSpend;
use buybacks::BuybackTracker;

const SLOTS: usize = 5;
const TEAM_RADIANT: u8 = 2;
const TEAM_DIRE: u8 = 3;
const PLAYERS: usize = 10;
const RESOURCE_ROWS: usize = 30;
const INTERVAL_S: i64 = 60;
const FINAL_GRACE_S: i64 = 15;
const RESOURCE: &str = "CDOTA_PlayerResource";

const REQUIRED_FIELDS: [&str; 19] = [
    "m_iHeroKillGold",
    "m_iCreepKillGold",
    "m_iNeutralKillGold",
    "m_iIncomeGold",
    "m_iBuildingGold",
    "m_iRoshanGold",
    "m_iBountyGold",
    "m_iWardKillGold",
    "m_iCourierGold",
    "m_iAbilityGold",
    "m_iComebackGold",
    "m_iCreepDenyGold",
    "m_iOtherGold",
    "m_iSharedGold",
    "m_iGoldSpentOnItems",
    "m_iGoldSpentOnConsumables",
    "m_iGoldSpentOnSupport",
    "m_iGoldSpentOnBuybacks",
    "m_iGoldLostToDeath",
];
const OPTIONAL_FIELDS: [&str; 4] = [
    "m_iSummonKillGold",
    "m_iMidasGold",
    "m_iExperimentalGold",
    "m_iExperimental2Gold",
];

/// A complete raw ledger in the field order of Python's interval collector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GoldLedger {
    pub required: [i64; REQUIRED_FIELDS.len()],
    pub optional: [Option<i64>; OPTIONAL_FIELDS.len()],
}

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

type FrameValues = [Option<GoldLedger>; SLOTS];
type ResourcePaths = [[Option<FieldPath>; 2]; RESOURCE_ROWS];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PlayerSlot {
    team: u8,
    slot: usize,
}

struct SlotPaths {
    required: [Option<FieldPath>; REQUIRED_FIELDS.len()],
    optional: [Option<FieldPath>; OPTIONAL_FIELDS.len()],
}

impl SlotPaths {
    fn for_slot(slot: usize, schema: &SendTableSchema, entity: &Entity) -> Self {
        let field = |name| resolve(entity, schema, &team_slot_field(slot, name));
        Self {
            required: REQUIRED_FIELDS.map(field),
            optional: OPTIONAL_FIELDS.map(field),
        }
    }

    fn read(&self, entity: &Entity) -> Option<GoldLedger> {
        let mut required = [0; REQUIRED_FIELDS.len()];
        for (value, path) in required.iter_mut().zip(&self.required) {
            *value = read_integer(entity, path)?;
        }
        Some(GoldLedger {
            required,
            optional: self
                .optional
                .each_ref()
                .map(|path| read_integer(entity, path)),
        })
    }
}

struct TeamFrame {
    tick: u32,
    values: FrameValues,
}

#[derive(Default)]
struct TeamData {
    present: bool,
    current: Option<TeamFrame>,
    previous: Option<TeamFrame>,
}

impl TeamData {
    fn observe(&mut self, tick: u32, values: FrameValues, retain_previous: bool) {
        self.present = true;
        let old = self.current.replace(TeamFrame { tick, values });
        if retain_previous {
            if let Some(old) = old.filter(|frame| frame.tick != tick) {
                self.previous = Some(old);
            }
        }
    }

    fn values(&self, prefer_previous: bool) -> Option<&FrameValues> {
        if !self.present {
            return None;
        }
        let frame = if prefer_previous {
            self.previous.as_ref().or(self.current.as_ref())
        } else {
            self.current.as_ref()
        };
        frame.map(|frame| &frame.values)
    }
}

/// Tracks buyback spends, minute ledgers, and the terminal ledger without assembling results.
#[derive(Default)]
pub(super) struct GoldLedgerCollector {
    pub(super) buybacks: BuybackTracker,
    pub(super) minutes: Vec<LedgerSample>,
    pub(super) final_ledgers: Vec<LedgerSample>,
    player_paths: HashMap<SerializerId, ResourcePaths>,
    team_paths: HashMap<SerializerId, [SlotPaths; SLOTS]>,
    players: Vec<PlayerSlot>,
    teams: [TeamData; 2],
    zero_candidates: HashMap<i64, Vec<LedgerSample>>,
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
        self.player_paths.clear();
        self.team_paths.clear();
    }

    pub(super) fn on_entity(
        &mut self,
        tick: u32,
        manager: &EntityManager,
        entity: &Entity,
        op: EntityOp,
    ) {
        let schema = manager.schema();
        self.buybacks.on_entity(tick, schema, entity, op);
        if self.ended {
            return;
        }
        if entity.class_name.as_ref() == RESOURCE {
            self.players.clear();
            if !op.has(EntityOp::DELETED) {
                self.scan_player_slots(schema, entity);
            }
            return;
        }
        let Some(team) = data_team(&entity.class_name) else {
            return;
        };
        let tracked = &mut self.teams[team_index(team)];
        if op.has(EntityOp::DELETED) {
            tracked.present = false;
            return;
        }
        let values = entity.serializer.map_or([None; SLOTS], |serializer| {
            let paths = self.team_paths.entry(serializer).or_insert_with(|| {
                std::array::from_fn(|slot| SlotPaths::for_slot(slot, schema, entity))
            });
            paths.each_ref().map(|slot| slot.read(entity))
        });
        tracked.observe(tick, values, self.last_emitted_s.is_none());
    }

    fn scan_player_slots(&mut self, schema: &SendTableSchema, entity: &Entity) {
        let Some(serializer) = entity.serializer else {
            return;
        };
        let paths = self.player_paths.entry(serializer).or_insert_with(|| {
            std::array::from_fn(|row| {
                [
                    resolve(
                        entity,
                        schema,
                        &format!("m_vecPlayerData.{row:04}.m_iPlayerTeam"),
                    ),
                    resolve(
                        entity,
                        schema,
                        &format!("m_vecPlayerTeamData.{row:04}.m_iTeamSlot"),
                    ),
                ]
            })
        });
        let players = paths
            .iter()
            .filter_map(|paths| {
                let team = u8::try_from(read_integer(entity, &paths[0])?).ok()?;
                let slot = usize::try_from(read_integer(entity, &paths[1])?).ok()?;
                matches!(team, TEAM_RADIANT | TEAM_DIRE).then_some(PlayerSlot { team, slot })
            })
            .take(PLAYERS);
        self.players.extend(players);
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
                    self.try_emit(replay.tick, time_s, true);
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
            self.minutes.extend(batch.iter().copied());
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

    fn try_emit(&mut self, tick: u32, time_s: i64, prefer_previous: bool) {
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
        let batch = self.build_batch(tick, boundary, prefer_previous);
        if !batch.is_empty() {
            self.minutes.extend(batch);
            self.mark_emitted(boundary);
        }
    }

    fn mark_emitted(&mut self, time_s: i64) {
        self.initial_pending = false;
        self.last_emitted_s = Some(time_s);
        for team in &mut self.teams {
            team.previous = None;
        }
        self.zero_candidates.clear();
    }

    pub(super) fn on_game_end(&mut self, replay: &Replay) {
        let end_time_s = replay.clock.combat_log_time_s.or(replay.clock.game_time_s);
        if let Some((last, end)) = self.last_emitted_s.zip(end_time_s) {
            if let Some(next) = last.checked_add(INTERVAL_S) {
                if end
                    .checked_sub(next)
                    .is_some_and(|late| (0..=FINAL_GRACE_S).contains(&late))
                {
                    let batch = self.build_batch(replay.tick, next, false);
                    self.minutes.extend(batch);
                }
            }
        }
        let tick = replay.messages.post_game_tick.unwrap_or(replay.tick);
        let time_s = replay.clock.game_time_s.unwrap_or_default();
        self.final_ledgers = self
            .build_batch(tick, time_s, false)
            .into_iter()
            .filter(|sample| sample.ledger.is_some())
            .collect();
        self.ended = true;
    }

    fn build_batch(&self, tick: u32, time_s: i64, prefer_previous: bool) -> Vec<LedgerSample> {
        self.players
            .iter()
            .enumerate()
            .filter_map(|(player_id, player)| {
                let values = self.teams[team_index(player.team)].values(prefer_previous)?;
                Some(LedgerSample {
                    tick,
                    time_s,
                    player_id,
                    team: player.team,
                    team_slot: player.slot,
                    ledger: values.get(player.slot).copied().flatten(),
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
mod tests {
    use super::*;

    fn team_frame(collector: &mut GoldLedgerCollector, tick: u32, gold: i64) {
        let mut values = [None; SLOTS];
        values[0] = Some(GoldLedger {
            required: [gold; REQUIRED_FIELDS.len()],
            optional: [None; OPTIONAL_FIELDS.len()],
        });
        collector.teams[0].observe(tick, values, collector.last_emitted_s.is_none());
    }

    #[test]
    fn defers_zero_until_mapped() {
        let mut collector = GoldLedgerCollector::default();
        let mut replay = Replay::default();
        replay.tick = 10;
        replay.clock.game_time_s = Some(0);
        team_frame(&mut collector, 8, 80);
        collector.on_tick_start(&replay, 100);
        team_frame(&mut collector, 10, 100);
        collector.players.push(PlayerSlot {
            team: TEAM_RADIANT,
            slot: 0,
        });
        assert!(collector.minutes.is_empty());

        replay.tick = 12;
        replay.clock.game_time_s = Some(1);
        collector.on_tick_start(&replay, 101);
        let [minute_zero] = collector.minutes.as_slice() else {
            panic!("expected the queued minute-zero record");
        };
        assert_eq!(
            (
                minute_zero.tick,
                minute_zero.time_s,
                minute_zero.ledger.unwrap().required[0]
            ),
            (12, 0, 80)
        );

        replay.tick = 111;
        replay.clock.combat_log_time_s = Some(76);
        collector.on_game_end(&replay);
        assert_eq!(collector.minutes.len(), 1);
        assert_eq!(collector.final_ledgers[0].ledger.unwrap().required[0], 100);
    }

    #[test]
    fn samples_horn_and_later_boundaries() {
        let mut collector = GoldLedgerCollector::default();
        collector.players.push(PlayerSlot {
            team: TEAM_RADIANT,
            slot: 0,
        });
        let mut replay = Replay::default();
        replay.tick = 10;
        replay.clock.tick_start_raw_s = Some(1000);
        team_frame(&mut collector, 9, 10);
        collector.on_tick_start(&replay, 100);
        team_frame(&mut collector, 10, 11);

        replay.tick = 12;
        replay.clock.tick_start_raw_s = Some(1001);
        replay.clock.raw_time_s = Some(1001);
        replay.clock.game_time_s = Some(1);
        collector.on_tick_start(&replay, 102);

        replay.tick = 20;
        replay.clock.game_time_s = Some(60);
        collector.on_tick_start(&replay, 105);
        team_frame(&mut collector, 20, 20);
        collector.on_tick_start(&replay, 105);
        assert_eq!(collector.minutes.len(), 1);

        replay.tick = 22;
        collector.on_tick_start(&replay, 106);
        assert_eq!(
            collector
                .minutes
                .iter()
                .map(|sample| {
                    (
                        sample.tick,
                        sample.time_s,
                        sample.ledger.unwrap().required[0],
                    )
                })
                .collect::<Vec<_>>(),
            [(10, 0, 10), (22, 60, 20)]
        );

        replay.tick = 40;
        replay.clock.game_time_s = Some(124);
        replay.clock.combat_log_time_s = Some(125);
        replay.messages.post_game_tick = Some(40);
        team_frame(&mut collector, 40, 30);
        collector.on_game_end(&replay);
        assert_eq!(collector.minutes.last().unwrap().time_s, 120);
        assert_eq!(
            collector
                .final_ledgers
                .iter()
                .map(|sample| {
                    (
                        sample.tick,
                        sample.time_s,
                        sample.ledger.unwrap().required[0],
                    )
                })
                .collect::<Vec<_>>(),
            [(40, 124, 30)]
        );
    }
}
