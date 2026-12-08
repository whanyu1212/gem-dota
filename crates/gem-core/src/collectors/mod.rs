//! Native entity collectors. Event timing follows the pinned Manta and Clarity
//! lifecycle callbacks and OpenDota's tick-start polling in Parse.java.

mod advantage;
mod courier;
mod draft;
mod fields;
mod gold_ledger;
mod neutral_camps;
mod objectives;
mod players;
mod postgame;
mod runes;
mod visibility;
mod wards;

use crate::replay::{ChatEvent, EntityReplayState, Replay, ReplayObserver};
use crate::schema::SendTableSchema;
use crate::state::{
    combat_log::CombatLogEntry,
    entities::{Entity, EntityManager, EntityOp},
    game_clock::GameClockTracker,
};

pub use advantage::AdvantageSample;
pub use courier::{CourierCollector, CourierSnapshot};
pub use draft::{DraftCollector, DraftEvent};
use gold_ledger::GoldLedgerCollector;
pub use gold_ledger::{
    BuybackSpend, GoldLedger, IntervalPlayerStats, IntervalSnapshot, LedgerSample,
};
use neutral_camps::NeutralCampCollector;
pub use neutral_camps::{CampStack, NeutralCampRecords, NeutralCreep, NeutralSpawner, StackCredit};
use objectives::ObjectiveCollector;
pub use objectives::{
    AegisEvent, BannerPlant, BarracksKill, CourierDeath, ObjectiveRecords, RoshanKill, ShrineKill,
    TormentorKill, TowerKill,
};
use players::PlayerCollector;
pub use players::{
    CombatNameUpdate, CounterRise, IntervalSample, LaneSample, PlayerRecords, PlayerSnapshot,
    ScoreboardRow, StartingItem, TerminalHero, od_cell_index,
};
pub use postgame::{BuildingStatus, PermanentBuffFlags, PostgameRecords};
pub use runes::{Rune, RuneCollector, RuneOutcome};
use visibility::VisibilityCollector;
pub use visibility::{
    EntityVisibilityEvent, HeroVisibilityEvent, VisibilityRecords, VisibilityState,
};
use wards::WardCollector;
pub use wards::{WardEvent, WardObservation, WardType};

/// Raw collector records to be assembled by the result layer.
pub struct CollectedRecords {
    pub draft: Vec<DraftEvent>,
    pub courier: Vec<CourierSnapshot>,
    pub runes: Vec<Rune>,
    pub buybacks: Vec<BuybackSpend>,
    pub gold_minutes: Vec<LedgerSample>,
    pub gold_final: Vec<LedgerSample>,
    pub intervals: Vec<IntervalSnapshot>,
    pub interval_players: [IntervalPlayerStats; 10],
    pub interval_team_slots: Vec<(u8, usize, usize)>,
    pub interval_advantage: Vec<AdvantageSample>,
    pub postgame: PostgameRecords,
    pub wards: Vec<WardObservation>,
    pub ward_events: Vec<WardEvent>,
    pub neutral_camps: NeutralCampRecords,
    pub objectives: ObjectiveRecords,
    pub visibility: VisibilityRecords,
    pub players: PlayerRecords,
}

/// Lean collector output for `parse_match`, omitting fields assembly recomputes or ignores.
pub struct MatchCollectorRecords {
    pub draft: Vec<DraftEvent>,
    pub courier: Vec<CourierSnapshot>,
    pub runes: Vec<Rune>,
    pub buybacks: Vec<BuybackSpend>,
    pub gold_final: Vec<LedgerSample>,
    pub intervals: Vec<IntervalSnapshot>,
    pub interval_players: [IntervalPlayerStats; 10],
    pub interval_team_slots: Vec<(u8, usize, usize)>,
    pub ward_events: Vec<WardEvent>,
    pub neutral_creeps: Vec<NeutralCreep>,
    pub camp_stacks: Vec<CampStack>,
    pub stack_credits: Vec<StackCredit>,
    pub objectives: ObjectiveRecords,
    pub visibility: VisibilityRecords,
    pub players: PlayerRecords,
}

const MASK_DRAFT: u16 = 1 << 0;
const MASK_COURIER: u16 = 1 << 1;
const MASK_RUNE: u16 = 1 << 2;
const MASK_GOLD_LEDGER: u16 = 1 << 3;
const MASK_OBJECTIVES: u16 = 1 << 4;
const MASK_VISIBILITY: u16 = 1 << 5;
const MASK_NEUTRAL_CAMPS: u16 = 1 << 6;
const MASK_WARDS: u16 = 1 << 7;
const MASK_HERO: u16 = 1 << 8;
const MASK_PLAYERS: u16 = 1 << 9;
const MASK_ALL: u16 = (1 << 10) - 1;

/// Collects match records from entity, combat log, and chat callbacks in one replay.
pub struct EntityCollectors {
    draft: DraftCollector,
    courier: CourierCollector,
    runes: RuneCollector,
    gold_ledger: GoldLedgerCollector,
    wards: WardCollector,
    neutral_camps: Option<NeutralCampCollector>,
    objectives: ObjectiveCollector,
    visibility: VisibilityCollector,
    players: PlayerCollector,
    /// Per-serializer bitmask built in `on_schema` to skip uninterested collectors.
    dispatch: Vec<u16>,
}

impl EntityCollectors {
    /// Uses the host's hero catalog and sets the courier sample gap in replay ticks.
    pub fn new(catalog: impl IntoIterator<Item = (i32, String)>, courier_interval: u32) -> Self {
        Self {
            draft: DraftCollector::new(catalog),
            courier: CourierCollector::new(courier_interval),
            runes: RuneCollector::default(),
            gold_ledger: GoldLedgerCollector::default(),
            wards: WardCollector::default(),
            neutral_camps: None,
            objectives: ObjectiveCollector::default(),
            visibility: VisibilityCollector::default(),
            players: PlayerCollector::default(),
            dispatch: Vec::new(),
        }
    }

    /// Enables neutral camp collection using the host's (ID, world X, world Y) catalog.
    #[must_use]
    pub fn with_neutral_camps(mut self, centres: Vec<(i64, f64, f64)>) -> Self {
        self.neutral_camps = Some(NeutralCampCollector::new(centres));
        self
    }

    /// Finalizes matching and derives interval and postgame records for result assembly.
    pub fn finish(self, replay: &Replay) -> CollectedRecords {
        let interval_players = self
            .gold_ledger
            .terminal_stats(replay.entity_manager.as_ref());
        let interval_team_slots = self.gold_ledger.team_slots();
        let intervals = self.gold_ledger.intervals;
        let interval_advantage = advantage::from_intervals(&intervals);
        let gold_minutes = intervals.iter().map(LedgerSample::from).collect();
        let objectives = self.objectives.finish();
        let details = replay
            .messages
            .match_details
            .as_ref()
            .map(|record| &record.decoded);
        let postgame = postgame::postgame_records(&objectives, details);

        let (wards, ward_events) = self.wards.finish();
        CollectedRecords {
            draft: self.draft.finish(),
            courier: self.courier.finish(),
            runes: self.runes.finish(&replay.messages.chat_events),
            buybacks: self.gold_ledger.buybacks.spends,
            gold_minutes,
            gold_final: self.gold_ledger.final_ledgers,
            intervals,
            interval_players,
            interval_team_slots,
            interval_advantage,
            postgame,
            wards,
            ward_events,
            neutral_camps: self
                .neutral_camps
                .map_or_else(NeutralCampRecords::default, NeutralCampCollector::finish),
            objectives,
            visibility: self.visibility.finish(),
            players: self.players.finish(),
        }
    }

    /// Finalizes only the collector records consumed by Python match assembly.
    pub fn finish_for_match(self, replay: &Replay) -> MatchCollectorRecords {
        let interval_players = self
            .gold_ledger
            .terminal_stats(replay.entity_manager.as_ref());
        let interval_team_slots = self.gold_ledger.team_slots();
        let (_, ward_events) = self.wards.finish();
        let neutral_camps = self
            .neutral_camps
            .map_or_else(NeutralCampRecords::default, NeutralCampCollector::finish);
        MatchCollectorRecords {
            draft: self.draft.finish(),
            courier: self.courier.finish(),
            runes: self.runes.finish(&replay.messages.chat_events),
            buybacks: self.gold_ledger.buybacks.spends,
            gold_final: self.gold_ledger.final_ledgers,
            intervals: self.gold_ledger.intervals,
            interval_players,
            interval_team_slots,
            ward_events,
            neutral_creeps: neutral_camps.creeps,
            camp_stacks: neutral_camps.stacks,
            stack_credits: neutral_camps.credits,
            objectives: self.objectives.finish(),
            visibility: self.visibility.finish(),
            players: self.players.finish_for_match(),
        }
    }

    #[inline]
    fn entity_mask(&self, entity: &Entity) -> u16 {
        entity
            .serializer
            .and_then(|id| self.dispatch.get(id.index()).copied())
            .unwrap_or(MASK_ALL)
    }

    fn build_dispatch(&mut self, schema: &SendTableSchema) {
        self.dispatch.clear();
        self.dispatch.resize(schema.serializers().len(), 0);
        for &id in schema.roots() {
            let name = schema.serializers()[id.index()].name.as_ref();
            let mut mask = 0u16;
            match name {
                "CDOTAGamerulesProxy" => mask |= MASK_DRAFT | MASK_PLAYERS,
                "CDOTA_PlayerResource" => {
                    mask |= MASK_DRAFT | MASK_GOLD_LEDGER | MASK_VISIBILITY | MASK_PLAYERS;
                }
                "CDOTAPlayerController" => mask |= MASK_VISIBILITY | MASK_PLAYERS,
                "CDOTA_DataRadiant" | "CDOTADataRadiant" | "CDOTA_DataDire" | "CDOTADataDire" => {
                    mask |= MASK_GOLD_LEDGER | MASK_VISIBILITY | MASK_PLAYERS;
                }
                "CDOTA_Item_Rune" => mask |= MASK_RUNE,
                "CDOTA_Unit_Roshans_Banner"
                | "CDOTA_Unit_Miniboss"
                | "CDOTA_Item_Aegis"
                | "CDOTA_Item_Cheese"
                | "CDOTA_Item_RefresherOrb_Shard"
                | "CDOTA_Item_Roshans_Banner" => mask |= MASK_OBJECTIVES,
                "CDOTA_NPC_Observer_Ward" | "CDOTA_NPC_Observer_Ward_TrueSight" => {
                    mask |= MASK_WARDS;
                }
                "CDOTA_NeutralSpawner" => mask |= MASK_NEUTRAL_CAMPS,
                _ => {}
            }
            if name.starts_with("CDOTA_Unit_Courier") {
                mask |= MASK_COURIER;
            }
            if name.starts_with(visibility::HERO_PREFIX) {
                mask |= MASK_HERO | MASK_WARDS | MASK_PLAYERS;
            }
            if self.gold_ledger.matches_buyback_serializer(id) {
                mask |= MASK_GOLD_LEDGER;
            }
            if self.visibility.is_npc_serializer(id) {
                mask |= MASK_VISIBILITY;
            }
            if self
                .neutral_camps
                .as_ref()
                .is_some_and(|nc| nc.matches_serializer(id))
            {
                mask |= MASK_NEUTRAL_CAMPS;
            }
            self.dispatch[id.index()] = mask;
        }
    }

    fn collect_entity(
        &mut self,
        mask: u16,
        tick: u32,
        clock: &GameClockTracker,
        manager: &EntityManager,
        entity: &Entity,
        op: EntityOp,
    ) {
        if mask & MASK_DRAFT != 0 {
            self.draft
                .on_entity(tick, clock.clock.game_start_tick, manager, entity, op);
        }
        if mask & MASK_COURIER != 0 {
            self.courier.on_entity(tick, manager, entity, op);
        }
        if mask & MASK_RUNE != 0 {
            self.runes.on_entity(tick, manager, entity, op);
        }
        if mask & MASK_GOLD_LEDGER != 0 {
            self.gold_ledger.on_entity(tick, manager, entity, op);
        } else if op.has(EntityOp::CREATED) {
            self.gold_ledger.clear_resource_if_at(entity.index);
        }
        if mask & MASK_OBJECTIVES != 0 {
            self.objectives.on_entity(tick, manager, entity, op);
        }
        if mask & MASK_VISIBILITY != 0 {
            self.visibility.on_entity(tick, manager, entity, op);
        }
        if mask & MASK_NEUTRAL_CAMPS != 0 {
            if let Some(neutral_camps) = &mut self.neutral_camps {
                neutral_camps.on_entity(tick, manager.schema(), entity, op);
            }
        }
    }
}

impl ReplayObserver for EntityCollectors {
    fn on_schema(&mut self, schema: &SendTableSchema) {
        self.courier.on_schema();
        self.wards.on_schema();
        self.draft.on_schema(schema);
        self.gold_ledger.on_schema(schema);
        self.objectives.on_schema(schema);
        self.visibility.on_schema(schema);
        self.players.on_schema(schema);
        if let Some(neutral_camps) = &mut self.neutral_camps {
            neutral_camps.on_schema(schema);
        }
        self.build_dispatch(schema);
    }

    fn on_entity_in_replay(
        &mut self,
        state: EntityReplayState<'_>,
        entity: &Entity,
        op: EntityOp,
        displaced: Option<Box<Entity>>,
    ) {
        let mask = self.entity_mask(entity);
        if mask == 0 {
            if op.has(EntityOp::CREATED) {
                self.gold_ledger.clear_resource_if_at(entity.index);
            }
            self.players
                .observe_start_or_displace(state, entity, displaced);
            return;
        }
        self.collect_entity(mask, state.tick, state.clock, state.manager, entity, op);
        if mask & MASK_WARDS != 0 {
            self.wards.on_entity(
                state.tick,
                state.manager,
                Some(state.string_tables),
                entity,
                op,
            );
        }
        if mask & MASK_HERO != 0 && entity.class_name.starts_with(visibility::HERO_PREFIX) {
            self.gold_ledger.on_hero_entity(
                state.manager.schema(),
                state.string_tables.by_name("EntityNames"),
                entity,
                op,
            );
        }
        if mask & MASK_PLAYERS != 0 {
            self.players.on_entity(state, entity, op, displaced);
        } else {
            self.players
                .observe_start_or_displace(state, entity, displaced);
        }
    }

    fn on_entity_with_state(
        &mut self,
        tick: u32,
        clock: &GameClockTracker,
        manager: &EntityManager,
        entity: &Entity,
        op: EntityOp,
    ) {
        let mask = self.entity_mask(entity);
        if mask == 0 {
            if op.has(EntityOp::CREATED) {
                self.gold_ledger.clear_resource_if_at(entity.index);
            }
            return;
        }
        self.collect_entity(mask, tick, clock, manager, entity, op);
        if mask & MASK_WARDS != 0 {
            self.wards.on_entity(tick, manager, None, entity, op);
        }
    }

    fn on_tick_start(&mut self, replay: &Replay, net_tick: u32) {
        self.gold_ledger.on_tick_start(replay, net_tick);
        if let Some(state) = replay.entity_state() {
            self.players.on_tick_start(state);
        }
    }

    fn on_combat_log(&mut self, entry: &CombatLogEntry) {
        self.wards.on_combat_log(entry);
        self.objectives.on_combat_log(entry);
        self.players.on_combat_log(entry);
    }

    fn on_chat_event(&mut self, event: &ChatEvent) {
        self.objectives.on_chat_event(event);
    }

    fn on_packet_end(&mut self, replay: &Replay) {
        self.visibility.on_packet_end(replay);
    }

    fn on_game_end(&mut self, replay: &Replay) {
        self.gold_ledger.on_game_end(replay);
        self.players.on_game_end(replay.entity_state());
    }
}
