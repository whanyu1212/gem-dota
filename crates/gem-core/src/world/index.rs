//! Compact Rust-owned world-state index with strictly causal (`<= tick`) queries.

mod export;
pub use export::{ExportBatch, ExportColumn};
use std::fmt;
use std::sync::Arc;

use crate::collectors::{
    ActiveModifier, BuildingHistory, BuildingState, Cooldown, CourierHistory, CourierInventory,
    CourierSnapshot, CourierStatus, CreepHistory, CreepState, GlyphHistory, GlyphState, HeroFacing,
    HeroInventory, HeroTimer, HeroVisibilityEvent, InventoryHistory, Movement, MovementHistory,
    PlayerSnapshot, Rune, Teleport, UnitHistory, UnitState, VisibilityState, WardEvent, WardType,
};
use crate::collectors::{HeroVitals, SummonSightings, VitalsHistory, projectiles};
use crate::state::game_clock::{ClockError, GameClock, ParseTimestampError, parse_timestamp};

use super::config::{StateConfig, StateLayers};

const PLAYERS: usize = 10;

/// Failure resolving a timestamp or game-time query on a [`StateIndex`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateQueryError {
    Timestamp(ParseTimestampError),
    Clock(ClockError),
    UnresolvedTime,
    TickOutOfRange(i64),
}

impl fmt::Display for StateQueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Timestamp(err) => err.fmt(f),
            Self::Clock(err) => err.fmt(f),
            Self::UnresolvedTime => f.write_str(
                "cannot resolve game time to a replay tick (game start not observed or blocked by an unended pause)",
            ),
            Self::TickOutOfRange(tick) => {
                write!(f, "resolved replay tick {tick} is outside valid u32 range")
            }
        }
    }
}

impl std::error::Error for StateQueryError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Timestamp(err) => Some(err),
            Self::Clock(err) => Some(err),
            Self::UnresolvedTime | Self::TickOutOfRange(_) => None,
        }
    }
}

impl From<ParseTimestampError> for StateQueryError {
    fn from(err: ParseTimestampError) -> Self {
        Self::Timestamp(err)
    }
}

impl From<ClockError> for StateQueryError {
    fn from(err: ClockError) -> Self {
        Self::Clock(err)
    }
}

/// Reconstructed state of one canonical player hero at a query tick.
#[derive(Debug, Clone, PartialEq)]
pub struct HeroState {
    pub player_id: usize,
    pub hero_name: Arc<str>,
    pub team: i64,
    pub level: i64,
    pub xp: i64,
    pub gold: i64,
    pub net_worth: i64,
    pub total_earned_gold: i64,
    pub total_earned_xp: i64,
    pub last_hits: i64,
    pub denies: i64,
    pub hp: i64,
    pub max_hp: i64,
    pub mana: f64,
    pub max_mana: f64,
    pub position: Option<(f64, f64)>,
    pub life_state: i64,
    pub alive: bool,
    pub radiant_visibility: VisibilityState,
    pub dire_visibility: VisibilityState,
    pub ability_levels: Vec<(Arc<str>, i64)>,
    /// Tick of the last observed inventory change and the resulting contents.
    pub inventory: Option<(u32, HeroInventory)>,
    /// Latest packet-level cooldown readings for learned abilities and held items.
    pub cooldowns: Vec<Cooldown>,
    /// Last observed live instances, independent of the dense sample cadence.
    pub active_modifiers: Option<Vec<ActiveModifier>>,
    /// Unique observed teleport modifier with a nominal countdown at this tick.
    pub teleport: Option<Teleport>,
    pub facing: Option<HeroFacing>,
    pub respawn: Option<HeroTimer>,
    pub buyback_cooldown: Option<HeroTimer>,
    pub sample_tick: u32,
    pub sample_age_ticks: u32,
    pub movement: Option<Movement>,
}

/// Reconstructed state of one active ward at a query tick.
///
/// Only strictly causal facts observed at or before the query tick are exposed;
/// future kill or expiry ticks are deliberately omitted.
#[derive(Debug, Clone, PartialEq)]
pub struct WardState {
    pub placed_tick: u32,
    pub ward_type: WardType,
    pub team: i64,
    pub player_id: i64,
    /// Hero resolved from the owner at placement, or empty if unknown.
    pub placer: Arc<str>,
    pub position: Option<(f64, f64)>,
    pub age_ticks: u32,
}

/// Reconstructed state of one active map rune at a query tick.
#[derive(Debug, Clone, PartialEq)]
pub struct RuneState {
    pub spawn_tick: u32,
    pub rune_type: i64,
    pub position: Option<(f64, f64)>,
    pub age_ticks: u32,
}

/// Reconstructed state of one courier at a query tick.
#[derive(Debug, Clone, PartialEq)]
pub struct CourierState {
    pub team: i64,
    pub state: i64,
    pub flying: bool,
    pub position: Option<(f64, f64)>,
    pub sample_tick: u32,
    pub sample_age_ticks: u32,
    pub movement: Option<Movement>,
    pub handle: Option<u32>,
    pub status: Option<(u32, CourierStatus)>,
    pub inventory: Option<(u32, CourierInventory)>,
}

impl CourierState {
    fn from_sample(c: CourierSnapshot, tick: u32, history: Option<&CourierHistory>) -> Self {
        Self {
            team: c.team,
            state: c.state,
            flying: c.flying,
            position: c.x.zip(c.y),
            sample_tick: c.tick,
            sample_age_ticks: tick - c.tick,
            movement: None,
            handle: history.map(|h| h.handle),
            status: history.and_then(|h| h.status_at(tick)),
            inventory: history.and_then(|h| h.inventory_at(tick)),
        }
    }
}

/// Point-in-time match snapshot materialized on demand from [`StateIndex`].
#[derive(Debug, Clone, PartialEq)]
pub struct WorldState {
    pub tick: u32,
    pub game_time_s: Option<f64>,
    pub game_time_str: String,
    pub layers: StateLayers,
    pub heroes: Vec<HeroState>,
    pub wards: Vec<WardState>,
    pub runes: Vec<RuneState>,
    pub couriers: Vec<CourierState>,
    pub units: Vec<UnitState>,
    pub creeps: Vec<CreepState>,
    pub projectiles: Option<projectiles::ProjectileState>,
    pub buildings: Vec<BuildingState>,
    pub glyphs: Vec<GlyphState>,
}

#[derive(Debug, Clone)]
struct AbilityLevelsEntry {
    tick: u32,
    levels: Vec<(Arc<str>, i64)>,
}

#[derive(Debug, Clone)]
struct HeroTimeline {
    player_id: usize,
    ticks: Vec<u32>,
    hero_name: Vec<Arc<str>>,
    team: Vec<i64>,
    level: Vec<i64>,
    xp: Vec<i64>,
    gold: Vec<i64>,
    net_worth: Vec<i64>,
    total_earned_gold: Vec<i64>,
    total_earned_xp: Vec<i64>,
    last_hits: Vec<i64>,
    denies: Vec<i64>,
    hp: Vec<i64>,
    max_hp: Vec<i64>,
    mana: Vec<f64>,
    max_mana: Vec<f64>,
    position: Vec<Option<(f64, f64)>>,
    life_state: Vec<i64>,
    inventory: InventoryHistory,
    /// Change-only ability level deltas in strictly increasing tick order.
    ability_levels: Vec<AbilityLevelsEntry>,
    /// Causal hero visibility transitions in strictly increasing tick order.
    visibility: Vec<(u32, VisibilityState, VisibilityState)>,
}

impl HeroTimeline {
    fn new(player_id: usize) -> Self {
        Self {
            player_id,
            ticks: Vec::new(),
            hero_name: Vec::new(),
            team: Vec::new(),
            level: Vec::new(),
            xp: Vec::new(),
            gold: Vec::new(),
            net_worth: Vec::new(),
            total_earned_gold: Vec::new(),
            total_earned_xp: Vec::new(),
            last_hits: Vec::new(),
            denies: Vec::new(),
            hp: Vec::new(),
            max_hp: Vec::new(),
            mana: Vec::new(),
            max_mana: Vec::new(),
            position: Vec::new(),
            life_state: Vec::new(),
            inventory: InventoryHistory::default(),
            ability_levels: Vec::new(),
            visibility: Vec::new(),
        }
    }

    fn build_from_sorted(
        player_id: usize,
        snapshots: Vec<&PlayerSnapshot>,
        vis: Vec<&HeroVisibilityEvent>,
    ) -> Self {
        let mut timeline = Self::new(player_id);
        for snap in snapshots {
            timeline.push_sorted_snapshot(snap);
        }
        for ev in vis {
            timeline.push_sorted_visibility(ev);
        }
        timeline
    }

    fn overwrite_at(&mut self, idx: usize, snap: &PlayerSnapshot, pos: Option<(f64, f64)>) {
        if !snap.npc_name.is_empty() {
            self.hero_name[idx] = Arc::clone(&snap.npc_name);
        }
        self.team[idx] = snap.team;
        self.level[idx] = snap.level;
        self.xp[idx] = snap.xp;
        self.gold[idx] = snap.gold;
        self.net_worth[idx] = snap.net_worth;
        self.total_earned_gold[idx] = snap.total_earned_gold;
        self.total_earned_xp[idx] = snap.total_earned_xp;
        self.last_hits[idx] = snap.lh;
        self.denies[idx] = snap.dn;
        self.hp[idx] = snap.hp;
        self.max_hp[idx] = snap.max_hp;
        self.mana[idx] = snap.mana;
        self.max_mana[idx] = snap.max_mana;
        self.position[idx] = pos;
        self.life_state[idx] = snap.life_state;
    }

    fn push_sorted_snapshot(&mut self, snap: &PlayerSnapshot) {
        let pos = snap.x.zip(snap.y);
        if self.ticks.last() == Some(&snap.tick) {
            let last = self.ticks.len() - 1;
            self.overwrite_at(last, snap, pos);
            self.push_sorted_ability_levels(snap.tick, &snap.ability_levels);
            return;
        }

        let causal_name = if !snap.npc_name.is_empty() {
            Arc::clone(&snap.npc_name)
        } else if let Some(prev) = self.hero_name.last() {
            Arc::clone(prev)
        } else {
            Arc::from("")
        };

        self.ticks.push(snap.tick);
        self.hero_name.push(causal_name);
        self.team.push(snap.team);
        self.level.push(snap.level);
        self.xp.push(snap.xp);
        self.gold.push(snap.gold);
        self.net_worth.push(snap.net_worth);
        self.total_earned_gold.push(snap.total_earned_gold);
        self.total_earned_xp.push(snap.total_earned_xp);
        self.last_hits.push(snap.lh);
        self.denies.push(snap.dn);
        self.hp.push(snap.hp);
        self.max_hp.push(snap.max_hp);
        self.mana.push(snap.mana);
        self.max_mana.push(snap.max_mana);
        self.position.push(pos);
        self.life_state.push(snap.life_state);
        self.push_sorted_ability_levels(snap.tick, &snap.ability_levels);
    }

    fn push_sorted_ability_levels(&mut self, tick: u32, levels: &[(Arc<str>, i64)]) {
        if levels.is_empty() {
            return;
        }
        if let Some(last) = self.ability_levels.last_mut() {
            if last.tick == tick {
                last.levels = levels.to_vec();
                return;
            }
            if last.levels.as_slice() == levels {
                return;
            }
        }
        self.ability_levels.push(AbilityLevelsEntry {
            tick,
            levels: levels.to_vec(),
        });
    }

    fn push_sorted_visibility(&mut self, ev: &HeroVisibilityEvent) {
        if let Some((last_tick, last_rad, last_dire)) = self.visibility.last_mut()
            && *last_tick == ev.tick
        {
            *last_rad = ev.radiant_state;
            *last_dire = ev.dire_state;
            return;
        }
        self.visibility
            .push((ev.tick, ev.radiant_state, ev.dire_state));
    }

    fn at_tick(&self, tick: u32, engine_s: Option<f64>) -> Option<HeroState> {
        let idx = self.ticks.partition_point(|&t| t <= tick);
        if idx == 0 {
            return None;
        }
        let i = idx - 1;
        let sample_tick = self.ticks[i];

        let vis_idx = self.visibility.partition_point(|(t, _, _)| *t <= tick);
        let (radiant_visibility, dire_visibility) = if vis_idx == 0 {
            (VisibilityState::Unknown, VisibilityState::Unknown)
        } else {
            let (_, r, d) = self.visibility[vis_idx - 1];
            (r, d)
        };

        let ab_idx = self.ability_levels.partition_point(|e| e.tick <= tick);
        let ability_levels = if ab_idx == 0 {
            Vec::new()
        } else {
            self.ability_levels[ab_idx - 1].levels.clone()
        };

        let life_state = self.life_state[i];
        let (facing, respawn, buyback_cooldown) =
            self.inventory
                .status
                .at_tick(tick, &self.hero_name[i], engine_s);
        let modifiers = &self.inventory.modifiers;
        let active_modifiers = modifiers.at_tick(tick, &self.hero_name[i]);
        let teleport = active_modifiers
            .as_deref()
            .and_then(|rows| modifiers.teleport_at(tick, rows, engine_s));
        Some(HeroState {
            facing,
            respawn,
            buyback_cooldown,
            player_id: self.player_id,
            hero_name: Arc::clone(&self.hero_name[i]),
            team: self.team[i],
            level: self.level[i],
            xp: self.xp[i],
            gold: self.gold[i],
            net_worth: self.net_worth[i],
            total_earned_gold: self.total_earned_gold[i],
            total_earned_xp: self.total_earned_xp[i],
            last_hits: self.last_hits[i],
            denies: self.denies[i],
            hp: self.hp[i],
            max_hp: self.max_hp[i],
            mana: self.mana[i],
            max_mana: self.max_mana[i],
            position: self.position[i],
            life_state,
            alive: life_state == 0,
            radiant_visibility,
            dire_visibility,
            ability_levels,
            inventory: self.inventory.at_tick(tick, &self.hero_name[i]),
            active_modifiers,
            teleport,
            cooldowns: self.inventory.cooldowns.at_tick(tick, &self.hero_name[i]),
            sample_tick,
            sample_age_ticks: tick - sample_tick,
            movement: None,
        })
    }
}

#[derive(Debug, Clone)]
struct WardRecord {
    placed_tick: u32,
    end_tick: Option<u32>,
    ward_type: WardType,
    team: i64,
    player_id: i64,
    placer: Arc<str>,
    position: Option<(f64, f64)>,
}

#[derive(Debug, Clone, Copy)]
struct RuneRecord {
    spawn_tick: u32,
    end_tick: Option<u32>,
    rune_type: i64,
    position: Option<(f64, f64)>,
}

#[derive(Debug, Clone, Copy)]
struct CourierFrame {
    tick: u32,
    start: usize,
    end: usize,
}

/// Borrowed collector timelines consumed to build a [`StateIndex`].
#[derive(Debug, Clone, Copy, Default)]
pub struct StateInputs<'a> {
    pub snapshots: &'a [PlayerSnapshot],
    pub minute_snapshots: &'a [PlayerSnapshot],
    pub hero_visibility: &'a [HeroVisibilityEvent],
    pub wards: &'a [WardEvent],
    pub runes: &'a [Rune],
    pub couriers: &'a [CourierSnapshot],
}

/// Compact, immutable Rust index supporting fast causal (`<= tick`) world-state queries.
#[derive(Debug, Clone)]
pub struct StateIndex {
    config: StateConfig,
    clock: GameClock,
    timer_anchor_tick: Option<u32>,
    heroes: Vec<HeroTimeline>,
    wards: Vec<WardRecord>,
    runes: Vec<RuneRecord>,
    movement: Option<Box<MovementHistory>>,
    summon_sightings: Option<SummonSightings>,
    vitals: Option<Box<VitalsHistory>>,
    units: Vec<UnitHistory>,
    creeps: Option<CreepHistory>,
    projectiles: Option<Box<projectiles::History>>,
    buildings: Vec<BuildingHistory>,
    glyphs: Option<GlyphHistory>,
    courier_histories: Option<Vec<CourierHistory>>,
    courier_frames: Vec<CourierFrame>,
    courier_entries: Vec<CourierSnapshot>,
}

impl StateIndex {
    pub(crate) fn with_summon_sightings(mut self, history: Option<SummonSightings>) -> Self {
        self.summon_sightings = history;
        self
    }

    /// Anonymous (team, visible since) rows for summons requiring live unit-name evidence.
    #[must_use]
    pub fn visible_summons(&self, team: u8, tick: u32) -> Vec<(u8, u32)> {
        self.summon_sightings
            .as_ref()
            .map_or_else(Vec::new, |h| h.at(team, tick))
    }

    pub(crate) fn with_vitals(mut self, history: Option<Box<VitalsHistory>>) -> Self {
        if self.config.capture_vitals() {
            self.vitals = history;
        }
        self
    }

    /// Read only the opposing team's eligible writes through this tick.
    #[must_use]
    pub fn enemy_vitals(&self, team: u8, player: usize, tick: u32) -> Option<HeroVitals> {
        self.vitals.as_ref()?.at(team, player, tick)
    }

    /// Attach movement only when the index opted in.
    #[must_use]
    pub fn with_movement(mut self, history: Option<Box<MovementHistory>>) -> Self {
        if self.config.movement_hz().is_some() {
            self.movement = history;
        }
        self
    }

    pub(crate) fn with_projectiles(mut self, history: Option<Box<projectiles::History>>) -> Self {
        if self.config.layers.contains(StateLayers::PROJECTILES) {
            self.projectiles = history;
        }
        self
    }

    /// Attach the optional lane and siege creep interval index.
    #[must_use]
    pub fn with_creeps(mut self, history: Option<CreepHistory>) -> Self {
        if self.config.layers.contains(StateLayers::CREEPS) {
            self.creeps = history;
        }
        self
    }

    /// Attach sparse unit lives when the units layer was selected.
    #[must_use]
    pub fn with_units(mut self, histories: Option<Vec<UnitHistory>>) -> Self {
        if self.config.layers.contains(StateLayers::UNITS) {
            self.units = histories.unwrap_or_default();
        }
        self
    }

    /// Builds a [`StateIndex`] from collected replay timelines for the layers enabled in `config`.
    ///
    /// Both dense and minute player snapshots are merged in tick order so minute
    /// boundaries (including `00:00`) have no sampling gap.
    #[must_use]
    pub fn build(config: StateConfig, clock: GameClock, inputs: StateInputs<'_>) -> Self {
        let layers = config.layers;

        let heroes = if layers.contains(StateLayers::HEROES) {
            let mut by_player: [Vec<&PlayerSnapshot>; PLAYERS] =
                std::array::from_fn(|_| Vec::new());
            for snap in inputs
                .snapshots
                .iter()
                .chain(inputs.minute_snapshots.iter())
            {
                if snap.player_id < PLAYERS {
                    by_player[snap.player_id].push(snap);
                }
            }
            let mut vis_by_player: [Vec<&HeroVisibilityEvent>; PLAYERS] =
                std::array::from_fn(|_| Vec::new());
            for ev in inputs.hero_visibility {
                if ev.player_id < PLAYERS {
                    vis_by_player[ev.player_id].push(ev);
                }
            }
            by_player
                .into_iter()
                .zip(vis_by_player)
                .enumerate()
                .map(|(player_id, (mut snaps, mut vis))| {
                    snaps.sort_by_key(|s| s.tick);
                    vis.sort_by_key(|ev| ev.tick);
                    HeroTimeline::build_from_sorted(player_id, snaps, vis)
                })
                .collect()
        } else {
            Vec::new()
        };

        let wards = if layers.contains(StateLayers::WARDS) {
            let mut records: Vec<WardRecord> = inputs
                .wards
                .iter()
                .map(|w| {
                    let end_tick = match (w.killed_tick, w.expires_tick) {
                        (Some(k), Some(e)) => Some(k.min(e)),
                        (a, b) => a.or(b),
                    };
                    WardRecord {
                        placed_tick: w.tick,
                        end_tick,
                        ward_type: w.ward_type,
                        team: w.team,
                        player_id: w.player_id,
                        placer: Arc::from(if w.placer_backfilled {
                            ""
                        } else {
                            w.placer.as_str()
                        }),
                        position: w.x.zip(w.y),
                    }
                })
                .collect();
            records.sort_by_key(|w| w.placed_tick);
            records
        } else {
            Vec::new()
        };

        let runes = if layers.contains(StateLayers::RUNES) {
            let mut records: Vec<RuneRecord> = inputs
                .runes
                .iter()
                .map(|r| RuneRecord {
                    spawn_tick: r.spawn_tick,
                    end_tick: r.end_tick,
                    rune_type: r.rune_type,
                    position: r.x.zip(r.y),
                })
                .collect();
            records.sort_by_key(|r| r.spawn_tick);
            records
        } else {
            Vec::new()
        };

        let (courier_frames, courier_entries) = if layers.contains(StateLayers::COURIERS) {
            let mut entries = inputs.couriers.to_vec();
            entries.sort_by_key(|c| c.tick);
            let mut frames = Vec::new();
            let mut start = 0;
            while start < entries.len() {
                let tick = entries[start].tick;
                let mut end = start + 1;
                while end < entries.len() && entries[end].tick == tick {
                    end += 1;
                }
                frames.push(CourierFrame { tick, start, end });
                start = end;
            }
            (frames, entries)
        } else {
            (Vec::new(), Vec::new())
        };

        Self {
            config,
            clock,
            timer_anchor_tick: None,
            heroes,
            wards,
            runes,
            movement: None,
            summon_sightings: None,
            vitals: None,
            units: Vec::new(),
            creeps: None,
            projectiles: None,
            buildings: Vec::new(),
            glyphs: None,
            courier_histories: None,
            courier_frames,
            courier_entries,
        }
    }

    pub(crate) fn with_glyphs(mut self, glyphs: Option<GlyphHistory>) -> Self {
        if self.config.layers.contains(StateLayers::BUILDINGS) {
            self.glyphs = glyphs;
        }
        self
    }

    /// Move packet histories into an index with building tracking enabled.
    #[must_use]
    pub fn with_buildings(mut self, histories: Option<Vec<BuildingHistory>>) -> Self {
        if self.config.layers.contains(StateLayers::BUILDINGS) {
            self.buildings = histories.unwrap_or_default();
        }
        self
    }

    /// Use full courier lifetimes instead of anonymous sampled frames.
    #[must_use]
    pub fn with_couriers(mut self, histories: Option<Vec<CourierHistory>>) -> Self {
        if self.config.layers.contains(StateLayers::COURIERS) {
            self.courier_histories = histories;
        }
        self
    }

    pub(crate) fn with_timer_anchor(mut self, tick: Option<u32>) -> Self {
        self.timer_anchor_tick = tick;
        self
    }

    /// Move the optional packet histories into their corresponding hero timelines.
    #[must_use]
    pub fn with_inventories(mut self, histories: Option<Box<[InventoryHistory; PLAYERS]>>) -> Self {
        if let Some(histories) = histories {
            for (hero, history) in self.heroes.iter_mut().zip(*histories) {
                hero.inventory = history;
            }
        }
        self
    }

    /// Returns the configuration used to build this index.
    #[must_use]
    pub const fn config(&self) -> StateConfig {
        self.config
    }

    /// Returns the enabled layer bitmask.
    #[must_use]
    pub const fn layers(&self) -> StateLayers {
        self.config.layers
    }

    /// Returns the pause-aware game clock captured with this index.
    #[must_use]
    pub const fn clock(&self) -> &GameClock {
        &self.clock
    }

    /// Read the latest living hero movement sample in an inclusive window.
    ///
    /// The caller supplies a visible interval and its (entity index, serial).
    /// This primitive checks the movement binding and sample time only. It
    /// returns the observed packet tick and XY without the hidden change tick.
    #[must_use]
    pub fn hero_observation(
        &self,
        player: usize,
        identity: (u32, u32),
        visible_from: u32,
        through: u32,
    ) -> Option<(u32, (f32, f32))> {
        self.movement
            .as_ref()?
            .hero_observation(player, identity, visible_from, through)
    }

    /// Reconstructs world state at `tick` using strictly causal (`<= tick`) observations.
    #[must_use]
    pub fn at_tick(&self, tick: u32) -> WorldState {
        let tick_i64 = i64::from(tick);
        let game_time_s = self.clock.game_time_at(tick_i64);
        let game_time_str = self
            .clock
            .format_tick(tick_i64)
            .unwrap_or_else(|_| "--:--".to_owned());

        // The network offset becomes known at the horn. Never use a future
        // anchor to count down a deadline earlier in the recording.
        let engine_s = self
            .timer_anchor_tick
            .filter(|&start| start <= tick)
            .and_then(|_| self.clock.game_start_time_s.zip(game_time_s))
            .map(|(start, time)| start + time)
            .filter(|t| t.is_finite());
        let heroes = self
            .heroes
            .iter()
            .filter_map(|timeline| {
                let mut hero = timeline.at_tick(tick, engine_s)?;
                hero.movement = self
                    .movement
                    .as_ref()
                    .and_then(|m| m.hero_at(hero.player_id, &hero.hero_name, tick));
                Some(hero)
            })
            .collect();

        let ward_upper = self.wards.partition_point(|w| w.placed_tick <= tick);
        let wards = self.wards[..ward_upper]
            .iter()
            .filter(|w| w.end_tick.is_none_or(|end| tick < end))
            .map(|w| WardState {
                placed_tick: w.placed_tick,
                ward_type: w.ward_type,
                team: w.team,
                player_id: w.player_id,
                placer: Arc::clone(&w.placer),
                position: w.position,
                age_ticks: tick - w.placed_tick,
            })
            .collect();

        let rune_upper = self.runes.partition_point(|r| r.spawn_tick <= tick);
        let runes = self.runes[..rune_upper]
            .iter()
            .filter(|r| r.end_tick.is_none_or(|end| tick < end))
            .map(|r| RuneState {
                spawn_tick: r.spawn_tick,
                rune_type: r.rune_type,
                position: r.position,
                age_ticks: tick - r.spawn_tick,
            })
            .collect();

        let courier_idx = self.courier_frames.partition_point(|f| f.tick <= tick);
        let couriers = if let Some(histories) = &self.courier_histories {
            histories
                .iter()
                .enumerate()
                .filter_map(|(i, h)| {
                    let mut courier = CourierState::from_sample(h.sample_at(tick)?, tick, Some(h));
                    courier.movement = self.movement.as_ref().and_then(|m| m.courier_at(i, tick));
                    Some(courier)
                })
                .collect()
        } else if courier_idx == 0 {
            Vec::new()
        } else {
            let frame = self.courier_frames[courier_idx - 1];
            self.courier_entries[frame.start..frame.end]
                .iter()
                .map(|&c| CourierState::from_sample(c, tick, None))
                .collect()
        };

        WorldState {
            tick,
            game_time_s,
            game_time_str,
            layers: self.config.layers,
            heroes,
            wards,
            runes,
            couriers,
            glyphs: self
                .glyphs
                .as_ref()
                .map(|g| g.at_tick(tick))
                .unwrap_or_default(),
            projectiles: self
                .projectiles
                .as_ref()
                .map(|p| p.at(tick, self.config.estimate_tracking())),
            creeps: self
                .creeps
                .as_ref()
                .map_or_else(Vec::new, |c| c.at_tick(tick)),
            units: self.units.iter().filter_map(|u| u.at_tick(tick)).collect(),
            buildings: self
                .buildings
                .iter()
                .filter_map(|b| b.at_tick(tick))
                .collect(),
        }
    }

    /// Resolves `game_time_s` (seconds relative to horn) via the pause-aware clock and queries state.
    ///
    /// # Errors
    /// Returns [`StateQueryError`] when the game clock cannot resolve `game_time_s` to a valid tick.
    pub fn at_seconds(&self, game_time_s: f64) -> Result<WorldState, StateQueryError> {
        Ok(self.at_tick(self.resolve_seconds(game_time_s)?))
    }

    /// Resolve game seconds without materializing a spectator snapshot.
    ///
    /// # Errors
    /// Returns [`StateQueryError`] for invalid times or ticks outside the replay tick range.
    pub fn resolve_seconds(&self, game_time_s: f64) -> Result<u32, StateQueryError> {
        let tick = self
            .clock
            .tick_at(game_time_s)?
            .ok_or(StateQueryError::UnresolvedTime)?;
        u32::try_from(tick).map_err(|_| StateQueryError::TickOutOfRange(tick))
    }

    /// Parses a signed `MM:SS` (or `MM:SS.frac`) timestamp and queries state at that time.
    ///
    /// # Errors
    /// Returns [`StateQueryError`] when the timestamp is malformed or cannot resolve to a tick.
    pub fn at_timestamp(&self, text: &str) -> Result<WorldState, StateQueryError> {
        Ok(self.at_tick(self.resolve_timestamp(text)?))
    }

    /// Resolve a signed game timestamp without materializing a spectator snapshot.
    ///
    /// # Errors
    /// Returns [`StateQueryError`] for malformed or unresolvable timestamps.
    pub fn resolve_timestamp(&self, text: &str) -> Result<u32, StateQueryError> {
        self.resolve_seconds(parse_timestamp(text)?)
    }
}
