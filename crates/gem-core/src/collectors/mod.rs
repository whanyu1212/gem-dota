//! Native entity collectors. Event timing follows the pinned Manta and Clarity
//! lifecycle callbacks and OpenDota's tick-start polling in Parse.java.

mod advantage;
mod buildings;
mod changes;
mod courier;
mod draft;
mod fields;
mod gold_ledger;
mod modifiers;
mod movement;
mod neutral_camps;
mod objectives;
mod players;
mod postgame;
pub mod projectiles;
mod runes;
#[cfg(test)]
mod test_entities;
mod units;
pub(crate) use units::team::History as SummonSightings;
mod visibility;
mod vitals;
pub use vitals::HeroVitals;
pub(crate) use vitals::VitalsHistory;
mod wards;

use crate::replay::{ChatEvent, EntityReplayState, Replay, ReplayObserver};
use crate::schema::SendTableSchema;
use crate::state::{
    combat_log::CombatLogEntry,
    entities::{Entity, EntityManager, EntityOp},
    game_clock::GameClockTracker,
    string_table::{StringTable, TableEntry},
};
use fields::{UNCOMPUTED_SIG, paths_sig_mask};

pub use advantage::AdvantageSample;
use buildings::BuildingTracker;
pub use buildings::{BuildingHistory, BuildingKind, BuildingState, GlyphHistory, GlyphState};
use courier::CourierTracker;
pub use courier::{
    CourierCollector, CourierHistory, CourierInventory, CourierSnapshot, CourierStatus,
};
pub use draft::{DraftCollector, DraftEvent};
use gold_ledger::GoldLedgerCollector;
pub use gold_ledger::{
    BuybackSpend, GoldLedger, IntervalPlayerStats, IntervalSnapshot, LedgerSample,
};
use movement::MovementTracker;
pub use movement::{Movement, MovementHistory};
use neutral_camps::NeutralCampCollector;
pub use neutral_camps::{CampStack, NeutralCampRecords, NeutralCreep, NeutralSpawner, StackCredit};
use objectives::ObjectiveCollector;
pub use objectives::{
    AegisEvent, BannerPlant, BarracksKill, CourierDeath, ObjectiveRecords, RoshanKill, ShrineKill,
    TormentorKill, TowerKill,
};
use players::PlayerCollector;
pub use players::{
    ActiveModifier, CombatNameUpdate, Cooldown, CooldownKind, CounterRise, HeroFacing,
    HeroInventory, HeroTimer, IntervalSample, InventoryHistory, InventoryItem, LaneSample,
    PlayerRecords, PlayerSnapshot, ScoreboardRow, StartingItem, Teleport, TerminalHero,
    od_cell_index,
};
pub use postgame::{BuildingStatus, PermanentBuffFlags, PostgameRecords};
pub use runes::{Rune, RuneCollector, RuneOutcome};
use units::UnitTracker;
pub use units::{
    CreepHistory, CreepIdentity, CreepKind, CreepState, UnitHistory, UnitKind, UnitState,
    UnitStatus, UpgradeTier,
};
use visibility::{CanonicalHeroes, VisibilityCollector};
pub use visibility::{
    EntityVisibilityEvent, HeroVisibilityEvent, VisibilityRecords, VisibilityState,
};
use wards::WardCollector;
pub use wards::{WardEvent, WardObservation, WardType};

/// Raw collector records to be assembled by the result layer.
pub struct CollectedRecords {
    pub draft: Vec<DraftEvent>,
    pub courier: Vec<CourierSnapshot>,
    pub glyph_history: Option<GlyphHistory>,
    pub movement: Option<Box<MovementHistory>>,
    pub creeps: Option<CreepHistory>,
    pub projectiles: Option<Box<projectiles::History>>,
    pub unit_histories: Option<Vec<UnitHistory>>,
    pub building_histories: Option<Vec<BuildingHistory>>,
    pub courier_histories: Option<Vec<CourierHistory>>,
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
    pub(crate) summon_sightings: Option<SummonSightings>,
    pub(crate) vitals: Option<Box<VitalsHistory>>,
    pub draft: Vec<DraftEvent>,
    pub courier: Vec<CourierSnapshot>,
    pub glyph_history: Option<GlyphHistory>,
    pub movement: Option<Box<MovementHistory>>,
    pub creeps: Option<CreepHistory>,
    pub projectiles: Option<Box<projectiles::History>>,
    pub unit_histories: Option<Vec<UnitHistory>>,
    pub building_histories: Option<Vec<BuildingHistory>>,
    pub courier_histories: Option<Vec<CourierHistory>>,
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
const MASK_CONTROLLER: u16 = 1 << 10;
const MASK_RESOURCE: u16 = 1 << 11;
const MASK_ALL: u16 = (1 << 12) - 1;

#[derive(Debug, Clone, Copy, Default)]
struct DispatchEntry {
    mask: u16,
    update_sig: u64,
}

/// Collects match records from entity, combat log, and chat callbacks in one replay.
pub struct EntityCollectors {
    canonical: CanonicalHeroes,
    draft: DraftCollector,
    courier: CourierCollector,
    modifier_batch: Option<Box<modifiers::ModifierBatch>>,
    movement: Option<Box<MovementTracker>>,
    summon_sightings: Option<Box<units::team::Tracker>>,
    vitals: Option<Box<vitals::Tracker>>,
    projectiles: Option<Box<projectiles::Tracker>>,
    unit_tracker: Option<Box<UnitTracker>>,
    building_tracker: Option<Box<BuildingTracker>>,
    courier_tracker: Option<Box<CourierTracker>>,
    runes: RuneCollector,
    gold_ledger: GoldLedgerCollector,
    wards: WardCollector,
    neutral_camps: Option<NeutralCampCollector>,
    objectives: ObjectiveCollector,
    visibility: VisibilityCollector,
    players: PlayerCollector,
    /// Per-serializer bitmask built in `on_schema` to skip uninterested collectors.
    dispatch: Vec<DispatchEntry>,
}

impl EntityCollectors {
    /// Uses the host's hero catalog and sets the courier sample gap in replay ticks.
    pub fn new(catalog: impl IntoIterator<Item = (i32, String)>, courier_interval: u32) -> Self {
        Self {
            canonical: CanonicalHeroes::default(),
            draft: DraftCollector::new(catalog),
            courier: CourierCollector::new(courier_interval),
            modifier_batch: None,
            movement: None,
            summon_sightings: None,
            vitals: None,
            projectiles: None,
            unit_tracker: None,
            building_tracker: None,
            courier_tracker: None,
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

    /// Collects historical hero inventory, cooldowns, status and modifiers at packet boundaries.
    #[must_use]
    pub fn with_hero_inventory(mut self) -> Self {
        self.modifier_batch.get_or_insert_with(Box::default);
        self.players.enable_inventory();
        self
    }

    /// Enable the histories needed for the requested world state.
    #[must_use]
    pub fn with_state(mut self, config: crate::world::StateConfig) -> Self {
        use crate::world::StateLayers;

        if config.layers.contains(StateLayers::HEROES) {
            self = self.with_hero_inventory();
            self.summon_sightings = Some(Box::default());
        }
        let units = config.layers.contains(StateLayers::UNITS);
        let creeps = config.layers.contains(StateLayers::CREEPS);
        if units || creeps {
            self.modifier_batch.get_or_insert_with(Box::default);
            self.unit_tracker
                .get_or_insert_with(Box::default)
                .enable(units, creeps);
        }
        if config.layers.contains(StateLayers::BUILDINGS) {
            self = self.with_building_state();
        }
        if config.layers.contains(StateLayers::COURIERS) {
            self = self.with_courier_state();
        }
        if config.layers.contains(StateLayers::PROJECTILES) {
            self.projectiles = Some(Box::new(projectiles::Tracker::new(
                config.estimate_tracking(),
            )));
        }
        self.vitals = config.capture_vitals().then(Box::default);
        self.movement = config
            .movement_hz()
            .map(|hz| Box::new(MovementTracker::new(hz, config.layers)));
        self
    }

    /// Collect supported living units independently of hero state.
    #[must_use]
    pub fn with_unit_state(mut self) -> Self {
        self.modifier_batch.get_or_insert_with(Box::default);
        self.unit_tracker
            .get_or_insert_with(Box::default)
            .enable(true, false);
        self
    }

    /// Collect packet-level map buildings independently of the hero layer.
    #[must_use]
    pub fn with_building_state(mut self) -> Self {
        self.modifier_batch.get_or_insert_with(Box::default);
        self.building_tracker = Some(Box::default());
        self
    }

    /// Collect packet-level courier history independently of hero state.
    #[must_use]
    pub fn with_courier_state(mut self) -> Self {
        self.courier_tracker = Some(Box::default());
        self
    }

    /// Enables neutral camp collection using the host's (ID, world X, world Y) catalog.
    #[must_use]
    pub fn with_neutral_camps(mut self, centres: Vec<(i64, f64, f64)>) -> Self {
        self.neutral_camps = Some(NeutralCampCollector::new(centres));
        self
    }

    /// Finalizes matching and derives interval and postgame records for result assembly.
    pub fn finish(mut self, replay: &Replay) -> CollectedRecords {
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
        let (building_histories, glyph_history) = self
            .building_tracker
            .map(|t| (t.histories, t.glyphs.history))
            .unzip();
        CollectedRecords {
            draft: self.draft.finish(),
            courier: self.courier.finish(),
            glyph_history,
            movement: self.movement.map(|t| t.history),
            projectiles: self.projectiles.map(|t| Box::new(t.finish(replay))),
            creeps: self
                .unit_tracker
                .as_mut()
                .and_then(|t| t.finish_creeps(replay.tick)),
            unit_histories: self.unit_tracker.and_then(|t| t.finish_units()),
            building_histories,
            courier_histories: self.courier_tracker.map(|t| t.histories),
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
    pub fn finish_for_match(mut self, replay: &Replay) -> MatchCollectorRecords {
        let interval_players = self
            .gold_ledger
            .terminal_stats(replay.entity_manager.as_ref());
        let interval_team_slots = self.gold_ledger.team_slots();
        let (_, ward_events) = self.wards.finish();
        let neutral_camps = self
            .neutral_camps
            .map_or_else(NeutralCampRecords::default, NeutralCampCollector::finish);
        let (building_histories, glyph_history) = self
            .building_tracker
            .map(|t| (t.histories, t.glyphs.history))
            .unzip();
        MatchCollectorRecords {
            summon_sightings: self.summon_sightings.map(|t| t.finish(replay.tick)),
            vitals: self.vitals.map(|tracker| tracker.finish(replay.tick)),
            draft: self.draft.finish(),
            courier: self.courier.finish(),
            glyph_history,
            movement: self.movement.map(|t| t.history),
            projectiles: self.projectiles.map(|t| Box::new(t.finish(replay))),
            creeps: self
                .unit_tracker
                .as_mut()
                .and_then(|t| t.finish_creeps(replay.tick)),
            unit_histories: self.unit_tracker.and_then(|t| t.finish_units()),
            building_histories,
            courier_histories: self.courier_tracker.map(|t| t.histories),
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
    fn begin_entity(&mut self, entity: &Entity, op: EntityOp) -> DispatchEntry {
        if op.has(EntityOp::ENTERED)
            && let Some(tracker) = &mut self.summon_sightings
        {
            tracker.on_enter(entity);
        }
        if let Some(tracker) = &mut self.building_tracker {
            tracker.on_entity(entity, op);
        }
        if let Some(tracker) = &mut self.unit_tracker {
            tracker.on_entity(entity, op);
        }
        let entry = entity
            .serializer
            .and_then(|id| self.dispatch.get(id.index()).copied())
            .unwrap_or(DispatchEntry {
                mask: MASK_ALL,
                update_sig: u64::MAX,
            });
        if let Some(tracker) = &mut self.courier_tracker {
            tracker.on_entity(entity, op, entry.mask & MASK_COURIER != 0);
        }
        // Items and abilities can have no other subscribers and be skipped by the dispatcher.
        self.players
            .inventory_change(entity, op, entry.mask & MASK_HERO != 0);
        entry
    }

    fn build_dispatch(&mut self, schema: &SendTableSchema) {
        self.dispatch.clear();
        self.dispatch
            .resize(schema.serializers().len(), DispatchEntry::default());
        for &id in schema.roots() {
            let name = schema.serializers()[id.index()].name.as_ref();
            let mut mask = 0u16;
            match name {
                "CDOTAGamerulesProxy" => mask |= MASK_DRAFT | MASK_PLAYERS,
                "CDOTA_PlayerResource" => {
                    mask |= MASK_DRAFT
                        | MASK_GOLD_LEDGER
                        | MASK_VISIBILITY
                        | MASK_PLAYERS
                        | MASK_RESOURCE;
                }
                "CDOTAPlayerController" => {
                    mask |= MASK_VISIBILITY | MASK_PLAYERS | MASK_CONTROLLER;
                }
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
            let update_sig = if mask == 0 {
                0
            } else if mask & !(MASK_VISIBILITY | MASK_NEUTRAL_CAMPS) == 0 {
                let vis_sig = if mask & MASK_VISIBILITY != 0 {
                    self.visibility.npc_update_sig(id)
                } else {
                    Some(0)
                };
                let creep_sig = if mask & MASK_NEUTRAL_CAMPS != 0 {
                    self.neutral_camps
                        .as_ref()
                        .and_then(|nc| nc.creep_update_sig(id))
                } else {
                    Some(0)
                };
                vis_sig.zip(creep_sig).map_or(u64::MAX, |(v, c)| v | c)
            } else {
                u64::MAX
            };
            self.dispatch[id.index()] = DispatchEntry { mask, update_sig };
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_entity(
        &mut self,
        mask: u16,
        tick: u32,
        clock: &GameClockTracker,
        manager: &EntityManager,
        entity: &Entity,
        op: EntityOp,
        path_sig: u64,
    ) {
        if mask & MASK_DRAFT != 0 {
            self.draft.on_entity_with_sig(
                tick,
                clock.clock.game_start_tick,
                manager,
                entity,
                op,
                path_sig,
            );
        }
        if mask & MASK_COURIER != 0 {
            self.courier
                .on_entity_with_sig(tick, manager, entity, op, path_sig);
        }
        if mask & MASK_RUNE != 0 {
            self.runes.on_entity(tick, manager, entity, op);
        }
        if mask & MASK_GOLD_LEDGER != 0 {
            self.gold_ledger
                .on_entity_with_sig(tick, manager, entity, op, path_sig);
        } else if op.has(EntityOp::CREATED) {
            self.gold_ledger.clear_resource_if_at(entity.index);
        }
        if mask & MASK_OBJECTIVES != 0 {
            self.objectives.on_entity(tick, manager, entity, op);
        }
        if mask & MASK_VISIBILITY != 0 {
            self.visibility
                .on_entity_with_sig(tick, entity, op, path_sig);
        }
        if mask & MASK_NEUTRAL_CAMPS != 0 {
            if let Some(neutral_camps) = &mut self.neutral_camps {
                neutral_camps.on_entity_with_sig(tick, manager.schema(), entity, op, path_sig);
            }
        }
    }
}

impl ReplayObserver for EntityCollectors {
    fn on_schema(&mut self, schema: &SendTableSchema) {
        if let Some(batch) = &mut self.modifier_batch {
            batch.writes.clear();
        }
        if let Some(tracker) = &mut self.building_tracker {
            tracker.on_schema(schema);
        }
        if let Some(tracker) = &mut self.unit_tracker {
            tracker.on_schema(schema);
        }
        if let Some(tracker) = &mut self.movement {
            tracker.on_schema(schema);
        }
        if let Some(tracker) = &mut self.vitals {
            tracker.on_schema(schema);
        }
        if let Some(tracker) = &mut self.summon_sightings {
            tracker.on_schema(schema);
        }
        self.canonical.on_schema(schema);
        self.courier.on_schema();
        if let Some(tracker) = &mut self.projectiles {
            tracker.on_schema();
        }
        if let Some(tracker) = &mut self.courier_tracker {
            tracker.on_schema(schema);
        }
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
        if let Some(tracker) = &mut self.building_tracker {
            if op.has(EntityOp::LEFT) {
                tracker.on_departure(state, entity);
            } else if let Some(previous) = displaced.as_deref().filter(|e| e.active) {
                tracker.on_departure(state, previous);
            }
        }
        if let Some(tracker) = &mut self.movement {
            if op.has(EntityOp::LEFT) {
                tracker.on_departure(state.tick, entity);
            } else if let Some(previous) = displaced.as_deref() {
                tracker.on_departure(state.tick, previous);
            }
        }
        if let Some(tracker) = &mut self.vitals {
            tracker.on_entity(entity, op);
        }
        if displaced.is_some()
            && let Some(tracker) = &mut self.unit_tracker
        {
            tracker.on_displacement();
        }
        let entry = self.begin_entity(entity, op);
        let path_sig = if op == EntityOp::UPDATED && entry.mask != 0 {
            entity
                .state
                .updated_paths()
                .map_or(UNCOMPUTED_SIG, paths_sig_mask)
        } else {
            UNCOMPUTED_SIG
        };
        if op == EntityOp::UPDATED && displaced.is_none() && self.players.sampling_started() {
            if entry.mask == 0 {
                return;
            }
            if entry.update_sig != u64::MAX
                && path_sig != UNCOMPUTED_SIG
                && (path_sig & entry.update_sig) == 0
            {
                return;
            }
        } else {
            if let Some(displaced) = displaced.as_deref() {
                self.gold_ledger
                    .on_displaced(state.manager.schema(), displaced);
            }
            self.players
                .observe_start_or_displace(state, entity, displaced, &self.canonical);
        }
        let mask = entry.mask;
        if mask == 0 {
            if op.has(EntityOp::CREATED) {
                self.gold_ledger.clear_resource_if_at(entity.index);
            }
            return;
        }
        let exact = mask != MASK_ALL;
        let controller_slot = if mask & MASK_CONTROLLER != 0
            && (exact || entity.class_name.as_ref() == "CDOTAPlayerController")
        {
            let (slot, changed) = self.canonical.observe_controller_with_sig(
                state.manager.schema(),
                entity,
                op,
                path_sig,
            );
            if changed {
                self.visibility.mark_dirty();
            }
            slot
        } else if mask & MASK_RESOURCE != 0
            && (exact || entity.class_name.as_ref() == "CDOTA_PlayerResource")
        {
            self.canonical.observe_resource(entity, op);
            self.visibility.mark_dirty();
            None
        } else {
            None
        };
        self.collect_entity(
            mask,
            state.tick,
            state.clock,
            state.manager,
            entity,
            op,
            path_sig,
        );
        if mask & MASK_WARDS != 0 {
            self.wards.on_entity_with_sig(
                state.tick,
                state.manager,
                Some(state.string_tables),
                entity,
                op,
                path_sig,
            );
        }
        if mask & MASK_HERO != 0
            && (exact || entity.class_name.starts_with(visibility::HERO_PREFIX))
        {
            self.gold_ledger.on_hero_tables_with_sig(
                state.manager.schema(),
                state.string_tables,
                entity,
                op,
                path_sig,
            );
        }
        if mask & MASK_PLAYERS != 0 {
            self.players.on_entity_with_sig(
                state,
                &self.canonical,
                controller_slot,
                entity,
                op,
                path_sig,
            );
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
        let mask = self.begin_entity(entity, op).mask;
        if mask == 0 {
            if op.has(EntityOp::CREATED) {
                self.gold_ledger.clear_resource_if_at(entity.index);
            }
            return;
        }
        let exact = mask != MASK_ALL;
        if mask & MASK_CONTROLLER != 0
            && (exact || entity.class_name.as_ref() == "CDOTAPlayerController")
        {
            let (_, changed) = self
                .canonical
                .observe_controller(manager.schema(), entity, op);
            if changed {
                self.visibility.mark_dirty();
            }
        } else if mask & MASK_RESOURCE != 0
            && (exact || entity.class_name.as_ref() == "CDOTA_PlayerResource")
        {
            self.canonical.observe_resource(entity, op);
            self.visibility.mark_dirty();
        }
        self.collect_entity(mask, tick, clock, manager, entity, op, UNCOMPUTED_SIG);
        if mask & MASK_WARDS != 0 {
            self.wards.on_entity(tick, manager, None, entity, op);
        }
    }

    fn on_tick_start(&mut self, replay: &Replay, net_tick: u32) {
        self.gold_ledger.on_tick_start(replay, net_tick);
        if let Some(state) = replay.entity_state() {
            self.players.on_tick_start(state, &self.canonical);
        }
    }

    fn on_combat_log(&mut self, entry: &CombatLogEntry) {
        self.wards.on_combat_log(entry);
        self.objectives.on_combat_log(entry);
        self.players.on_combat_log(entry);
    }

    fn on_chat_event(&mut self, event: &ChatEvent) {
        if let Some(tracker) = &mut self.building_tracker {
            tracker.on_chat_event(event);
        }
        self.objectives.on_chat_event(event);
    }

    fn on_string_table_update(&mut self, epoch: u64, table: &StringTable, changes: &[TableEntry]) {
        if let Some(batch) = &mut self.modifier_batch {
            batch.queue(epoch, table, changes);
        }
    }

    fn wants_inner_message(&self, id: u32) -> bool {
        self.projectiles.is_some() && projectiles::accepts(id)
    }

    fn on_inner_payload(
        &mut self,
        replay: &Replay,
        id: u32,
        data: &[u8],
    ) -> Result<(), crate::replay::ReplayError> {
        if let Some(tracker) = &mut self.projectiles {
            tracker.observe(replay, id, data).map_err(|source| {
                crate::replay::ReplayError::Protobuf {
                    layer: "inner",
                    type_id: id,
                    source,
                }
            })?;
        }
        Ok(())
    }

    fn on_packet_end(&mut self, replay: &Replay) {
        if let Some(tracker) = &mut self.projectiles {
            tracker.packet_end(replay);
        }
        self.visibility.on_packet_end(replay, &self.canonical);
        if let Some(tracker) = &mut self.summon_sightings {
            tracker.on_packet_end(replay, &self.visibility);
        }
        if let Some(tracker) = &mut self.vitals {
            tracker.on_packet_end(replay, &self.canonical, &self.visibility);
        }
        if let Some(batch) = &mut self.modifier_batch {
            batch.finish(&replay.string_tables);
            if let Some(tracker) = &mut self.unit_tracker
                && let Some(state) = replay.entity_state()
            {
                tracker.on_packet_end(state, &self.canonical, batch);
            }
            if let Some(tracker) = &mut self.building_tracker
                && let Some(state) = replay.entity_state()
            {
                tracker.on_packet_end(state, batch);
            }
            self.players
                .observe_inventory(replay, &self.canonical, batch);
            batch.writes.clear();
        }
        if let Some(tracker) = &mut self.courier_tracker
            && let Some(state) = replay.entity_state()
        {
            tracker.on_packet_end(state, self.courier.sampled_at(state.tick));
        }
        if let Some(tracker) = &mut self.movement
            && let Some(state) = replay.entity_state()
        {
            tracker.on_packet_end(
                state,
                &self.canonical,
                self.players.inventories(),
                self.courier_tracker.as_deref(),
            );
        }
    }

    fn on_game_end(&mut self, replay: &Replay) {
        self.gold_ledger.on_game_end(replay);
        self.players
            .on_game_end(replay.entity_state(), &self.canonical);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{
        CDemoSendTables, CsvcMsgFlattenedSerializer, ProtoFlattenedSerializerFieldT,
        ProtoFlattenedSerializerT,
    };
    use crate::schema::{FieldPath, FieldState, FieldValue, parse_send_tables};
    use crate::state::string_table::StringTables;
    use prost::Message;

    fn resource_schema() -> SendTableSchema {
        let symbols = [
            "CDOTA_PlayerResource",
            "m_vecPlayerData",
            "PlayerData*",
            "m_vecPlayerTeamData",
            "PlayerTeamData*",
            "PlayerData",
            "m_iPlayerTeam",
            "int32",
            "PlayerTeamData",
            "m_iTeamSlot",
            "m_iKills",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let field = |name, ty, nested| ProtoFlattenedSerializerFieldT {
            var_name_sym: Some(name),
            var_type_sym: Some(ty),
            field_serializer_name_sym: nested,
            ..Default::default()
        };
        let flat = CsvcMsgFlattenedSerializer {
            symbols,
            serializers: vec![
                ProtoFlattenedSerializerT {
                    serializer_name_sym: Some(0),
                    fields_index: vec![0, 1],
                    ..Default::default()
                },
                ProtoFlattenedSerializerT {
                    serializer_name_sym: Some(5),
                    fields_index: vec![2],
                    ..Default::default()
                },
                ProtoFlattenedSerializerT {
                    serializer_name_sym: Some(8),
                    fields_index: vec![3, 4],
                    ..Default::default()
                },
            ],
            fields: vec![
                field(1, 2, Some(5)),
                field(3, 4, Some(8)),
                field(6, 7, None),
                field(9, 7, None),
                field(10, 7, None),
            ],
            ..Default::default()
        };
        let tables = CDemoSendTables {
            data: Some(flat.encode_length_delimited_to_vec()),
        };
        parse_send_tables(&tables.encode_to_vec(), 7000, &[]).unwrap()
    }

    #[test]
    fn scoreboard_resets_when_player_resource_remaps_rows() {
        let manager = EntityManager::new(resource_schema());
        let schema = manager.schema();
        let tables = StringTables::default();
        let clock = GameClockTracker::default();
        let mut collectors = EntityCollectors::new(std::iter::empty::<(i32, String)>(), 30);
        collectors.on_schema(schema);

        let mut resource = Entity {
            index: 1,
            serial: 1,
            class_id: 0,
            class_name: "CDOTA_PlayerResource".into(),
            serializer: schema.serializer_id("CDOTA_PlayerResource"),
            active: true,
            state: FieldState::new(),
        };
        let set_i32 = |entity: &mut Entity, path: &[i32], value: i64| {
            entity
                .state
                .set(
                    &FieldPath::try_from(path).unwrap(),
                    FieldValue::Signed(value),
                )
                .unwrap();
        };
        for row in 0..10 {
            set_i32(&mut resource, &[0, row, 0], if row < 5 { 2 } else { 3 });
            set_i32(&mut resource, &[1, row, 0], i64::from(row % 5));
        }
        set_i32(&mut resource, &[1, 0, 1], 2);

        let state = EntityReplayState {
            tick: 10,
            clock: &clock,
            manager: &manager,
            string_tables: &tables,
        };
        collectors.on_entity_in_replay(state, &resource, EntityOp::CREATED_ENTERED, None);

        // Shift rows up by 1 (row 0 becomes spectator team 1) with new row 1 kills = 5.
        set_i32(&mut resource, &[0, 0, 0], 1);
        for row in 1..=10 {
            set_i32(&mut resource, &[0, row, 0], if row <= 5 { 2 } else { 3 });
            set_i32(&mut resource, &[1, row, 0], i64::from((row - 1) % 5));
        }
        set_i32(&mut resource, &[1, 1, 1], 5);
        let state = EntityReplayState {
            tick: 20,
            clock: &clock,
            manager: &manager,
            string_tables: &tables,
        };
        collectors.on_entity_in_replay(state, &resource, EntityOp::UPDATED, None);
        assert!(collectors.players.finish_for_match().kill_ticks.is_empty());
    }
}
