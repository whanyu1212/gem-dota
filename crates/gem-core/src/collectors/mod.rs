//! Native entity collectors. Event timing follows the pinned Manta and Clarity
//! lifecycle callbacks and OpenDota's tick-start polling in Parse.java.

mod courier;
mod draft;
mod fields;
mod gold_ledger;
mod neutral_camps;
mod objectives;
mod players;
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

pub use courier::{CourierCollector, CourierSnapshot};
pub use draft::{DraftCollector, DraftEvent};
use gold_ledger::GoldLedgerCollector;
pub use gold_ledger::{BuybackSpend, GoldLedger, LedgerSample};
use neutral_camps::NeutralCampCollector;
pub use neutral_camps::{CampStack, NeutralCampRecords, NeutralCreep, NeutralSpawner, StackCredit};
use objectives::ObjectiveCollector;
pub use objectives::{
    AegisEvent, BannerPlant, BarracksKill, CourierDeath, ObjectiveRecords, RoshanKill, ShrineKill,
    TormentorKill, TowerKill,
};
use players::PlayerCollector;
pub use players::{
    CounterRise, IntervalSample, LaneSample, PlayerRecords, PlayerSnapshot, ScoreboardRow,
    StartingItem, TerminalHero, od_cell_index,
};
pub use runes::{Rune, RuneCollector, RuneOutcome};
use visibility::VisibilityCollector;
pub use visibility::{
    EntityVisibilityEvent, HeroVisibilityEvent, VisibilityRecords, VisibilityState,
};
use wards::WardCollector;
pub use wards::{WardObservation, WardType};

/// Raw collector records to be assembled by the result layer.
pub struct CollectedRecords {
    pub draft: Vec<DraftEvent>,
    pub courier: Vec<CourierSnapshot>,
    pub runes: Vec<Rune>,
    pub buybacks: Vec<BuybackSpend>,
    pub gold_minutes: Vec<LedgerSample>,
    pub gold_final: Vec<LedgerSample>,
    pub wards: Vec<WardObservation>,
    pub neutral_camps: NeutralCampRecords,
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

    /// Finalizes draft names and matches captured runes against the replay's chat events.
    pub fn finish(self, replay: &Replay) -> CollectedRecords {
        CollectedRecords {
            draft: self.draft.finish(),
            courier: self.courier.finish(),
            runes: self.runes.finish(&replay.messages.chat_events),
            buybacks: self.gold_ledger.buybacks.spends,
            gold_minutes: self.gold_ledger.minutes,
            gold_final: self.gold_ledger.final_ledgers,
            wards: self.wards.observations,
            neutral_camps: self
                .neutral_camps
                .map_or_else(NeutralCampRecords::default, NeutralCampCollector::finish),
            objectives: self.objectives.finish(),
            visibility: self.visibility.finish(),
            players: self.players.finish(),
        }
    }
}

impl ReplayObserver for EntityCollectors {
    fn on_schema(&mut self, schema: &SendTableSchema) {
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
        self.on_entity_with_state(state.tick, state.clock, state.manager, entity, op);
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
        self.draft
            .on_entity(tick, clock.clock.game_start_tick, manager, entity, op);
        self.courier.on_entity(tick, manager, entity, op);
        self.runes.on_entity(tick, manager, entity, op);
        self.gold_ledger.on_entity(tick, manager, entity, op);
        self.wards.on_entity(tick, manager.schema(), entity, op);
        self.objectives.on_entity(tick, manager, entity, op);
        self.visibility.on_entity(tick, manager, entity, op);
        if let Some(neutral_camps) = &mut self.neutral_camps {
            neutral_camps.on_entity(tick, manager.schema(), entity, op);
        }
    }

    fn on_tick_start(&mut self, replay: &Replay, net_tick: u32) {
        self.gold_ledger.on_tick_start(replay, net_tick);
        if let Some(state) = replay.entity_state() {
            self.players.on_tick_start(state);
        }
    }

    fn on_combat_log(&mut self, entry: &CombatLogEntry) {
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
