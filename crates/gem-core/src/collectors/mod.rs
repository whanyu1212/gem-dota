//! Native entity collectors. Event timing follows the pinned Manta and Clarity
//! lifecycle callbacks and OpenDota's tick-start polling in Parse.java.

mod courier;
mod draft;
mod fields;
mod gold_ledger;
mod runes;

use crate::replay::{Replay, ReplayObserver};
use crate::schema::SendTableSchema;
use crate::state::{
    entities::{Entity, EntityManager, EntityOp},
    game_clock::GameClockTracker,
};

pub use courier::{CourierCollector, CourierSnapshot};
pub use draft::{DraftCollector, DraftEvent};
use gold_ledger::GoldLedgerCollector;
pub use gold_ledger::{BuybackSpend, GoldLedger, LedgerSample};
pub use runes::{Rune, RuneCollector, RuneOutcome};

/// Raw collector records to be assembled by the result layer.
pub struct CollectedRecords {
    pub draft: Vec<DraftEvent>,
    pub courier: Vec<CourierSnapshot>,
    pub runes: Vec<Rune>,
    pub buybacks: Vec<BuybackSpend>,
    pub gold_minutes: Vec<LedgerSample>,
    pub gold_final: Vec<LedgerSample>,
}

/// Collects draft, courier, rune, and gold-ledger records during one replay.
pub struct EntityCollectors {
    draft: DraftCollector,
    courier: CourierCollector,
    runes: RuneCollector,
    gold_ledger: GoldLedgerCollector,
}

impl EntityCollectors {
    /// Uses the host's hero catalog and sets the courier sample gap in replay ticks.
    pub fn new(catalog: impl IntoIterator<Item = (i32, String)>, courier_interval: u32) -> Self {
        Self {
            draft: DraftCollector::new(catalog),
            courier: CourierCollector::new(courier_interval),
            runes: RuneCollector::default(),
            gold_ledger: GoldLedgerCollector::default(),
        }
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
        }
    }
}

impl ReplayObserver for EntityCollectors {
    fn on_schema(&mut self, schema: &SendTableSchema) {
        self.draft.on_schema(schema);
        self.gold_ledger.on_schema(schema);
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
    }

    fn on_tick_start(&mut self, replay: &Replay, net_tick: u32) {
        self.gold_ledger.on_tick_start(replay, net_tick);
    }

    fn on_game_end(&mut self, replay: &Replay) {
        self.gold_ledger.on_game_end(replay);
    }
}
