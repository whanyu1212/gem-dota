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

    fn collect_entity(
        &mut self,
        tick: u32,
        clock: &GameClockTracker,
        manager: &EntityManager,
        entity: &Entity,
        op: EntityOp,
    ) {
        self.draft
            .on_entity(tick, clock.clock.game_start_tick, manager, entity, op);
        self.courier.on_entity(tick, manager, entity, op);
        self.runes.on_entity(tick, manager, entity, op);
        self.gold_ledger.on_entity(tick, manager, entity, op);
        self.objectives.on_entity(tick, manager, entity, op);
        self.visibility.on_entity(tick, manager, entity, op);
        if let Some(neutral_camps) = &mut self.neutral_camps {
            neutral_camps.on_entity(tick, manager.schema(), entity, op);
        }
    }
}

impl ReplayObserver for EntityCollectors {
    fn on_schema(&mut self, schema: &SendTableSchema) {
        self.wards.on_schema();
        self.draft.on_schema(schema);
        self.gold_ledger.on_schema(schema);
        self.objectives.on_schema(schema);
        self.visibility.on_schema(schema);
        self.players.on_schema(schema);
        if let Some(neutral_camps) = &mut self.neutral_camps {
            neutral_camps.on_schema(schema);
        }
    }

    fn on_entity_in_replay(
        &mut self,
        state: EntityReplayState<'_>,
        entity: &Entity,
        op: EntityOp,
        displaced: Option<Box<Entity>>,
    ) {
        self.collect_entity(state.tick, state.clock, state.manager, entity, op);
        self.wards.on_entity(
            state.tick,
            state.manager,
            Some(state.string_tables),
            entity,
            op,
        );
        if entity.class_name.starts_with(visibility::HERO_PREFIX) {
            self.gold_ledger.on_hero_entity(
                state.manager.schema(),
                state.string_tables.by_name("EntityNames"),
                entity,
                op,
            );
        }
        self.players.on_entity(state, entity, op, displaced);
    }

    fn on_entity_with_state(
        &mut self,
        tick: u32,
        clock: &GameClockTracker,
        manager: &EntityManager,
        entity: &Entity,
        op: EntityOp,
    ) {
        self.collect_entity(tick, clock, manager, entity, op);
        self.wards.on_entity(tick, manager, None, entity, op);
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
