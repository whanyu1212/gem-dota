//! Pure-Rust post-parse pipeline for `gem.parse()`.
//!
//! Runs inside `py.detach()` (GIL-free) after `parse_replay_file` and
//! `EntityCollectors::finish_for_match`, turning raw combat-log entries,
//! dense/minute snapshots, intervals, wards, neutral camps, and objectives
//! into an [`AssembledMatch`] ready for direct PyO3 materialization.

mod assembly;
mod combat;
mod fights;
mod smoke_vision;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use crate::collectors::{
    BuybackSpend, CourierSnapshot, DraftEvent, EntityVisibilityEvent, HeroVisibilityEvent,
    LedgerSample, MatchCollectorRecords, ObjectiveRecords, Rune, WardEvent,
};
use crate::replay::{ChatMessage, NeutralItemFound, Replay};
use crate::state::combat_log::CombatLogEntry;
use crate::world::{StateConfig, StateIndex, StateInputs};

pub use assembly::{
    AssembledBuybackEvent, AssembledCampStack, AssembledGoldLedger, AssembledGoldLedgerSnapshot,
    AssembledNeutralCreep, AssembledObjective, AssembledWardLeftEntry,
};
pub use combat::{AssembledAssistLogEntry, AssembledMaxHeroHit, KillCategories, MaxHeroHitTime};
pub use fights::{
    AssembledFight, AssembledFightPlayer, AssembledOpenDotaTeamfight,
    AssembledOpenDotaTeamfightPlayer,
};
pub use smoke_vision::{
    AssembledSmokeEvent, AssembledSmokeParticipant, AssembledVisionModifierEvent,
    AssembledVisionModifierPairingIssue, VisionModifierCloseEvidence,
    VisionModifierLifecycleStatus, VisionModifierPairingStatus, VisionModifierSemantic,
    VisionModifierTeamSource,
};

use assembly::{
    assign_lane, build_gold_ledger, build_interval_series_and_advantage, build_lane_pos,
    build_minute_series, build_objectives, build_player_buybacks, compute_building_status,
    compute_lane_advantages, credit_camp_stacks, populate_player_wards,
    radiant_adv_from_minute_series, resolve_neutral_creeps,
};
use combat::{
    backfill_pre_horn_times, build_purchase_aggregates, categorize_kills, collect_buyback_log,
    credit_non_hero_kills, first_blood_death_index, interleave_and_aggregate, killed_counts,
    populate_assists_log, radiant_win_from_ancient, resolve_max_hero_hit, retime_rune_pickups,
    round_positive_seconds, tick_game_seconds,
};
use fights::{
    FightSnapshot, SnapshotLookup, detect_fights, detect_opendota_teamfights_from_intervals,
};
use smoke_vision::{NpcSnapshotIndex, SmokeExtractor, VisionModifierExtractor};

const LANE_WINDOW_S: i64 = 600;
const LANE_GOLD_BASELINE: f64 = 4948.0;

/// One minute/dense snapshot of a player's learned ability levels `(tick, [(ability, level)])`.
pub type AbilityLevelSnapshot = (u32, Vec<(Arc<str>, i64)>);

/// Fully assembled per-player output ready for PyO3 materialization.
#[derive(Debug, Default)]
pub struct AssembledPlayer {
    pub player_id: usize,
    pub hero_name: String,
    pub team: i64,
    pub times: Vec<u32>,
    pub gold_t: Vec<i64>,
    pub total_earned_gold_t: Vec<i64>,
    pub net_worth_t: Vec<i64>,
    pub lh_t: Vec<i64>,
    pub dn_t: Vec<i64>,
    pub xp_t: Vec<i64>,
    pub total_earned_xp_t: Vec<i64>,
    pub hp_t: Vec<i64>,
    pub max_hp_t: Vec<i64>,
    pub mana_t: Vec<f64>,
    pub max_mana_t: Vec<f64>,
    pub times_min: Vec<u32>,
    pub game_times_min: Vec<i64>,
    pub gold_t_min: Vec<i64>,
    pub total_earned_gold_t_min: Vec<i64>,
    pub total_earned_xp_t_min: Vec<i64>,
    pub net_worth_t_min: Vec<i64>,
    pub lh_t_min: Vec<i64>,
    pub dn_t_min: Vec<i64>,
    pub xp_t_min: Vec<i64>,
    pub tower_damage_t_min: Vec<i64>,
    pub camps_stacked_t_min: Vec<i64>,
    pub total_hero_damage_t_min: Vec<i64>,
    pub total_hero_healing_t_min: Vec<i64>,
    pub total_deaths_t_min: Vec<i64>,
    pub total_stuns_t_min: Vec<f64>,
    pub position_log: Vec<(u32, f64, f64)>,
    pub ability_snapshots: Vec<AbilityLevelSnapshot>,
    pub final_items: Vec<(usize, Arc<str>)>,
    pub level: i64,
    pub obs_log_indices: Vec<usize>,
    pub sen_log_indices: Vec<usize>,
    pub obs_left_log: Vec<AssembledWardLeftEntry>,
    pub sen_left_log: Vec<AssembledWardLeftEntry>,
    pub obs: HashMap<String, HashMap<String, i64>>,
    pub sen: HashMap<String, HashMap<String, i64>>,
    pub damage: HashMap<String, i64>,
    pub damage_taken: HashMap<String, i64>,
    pub damage_by_type: HashMap<String, i64>,
    pub damage_taken_by_type: HashMap<String, i64>,
    pub damage_inflictor: HashMap<String, i64>,
    pub damage_inflictor_received: HashMap<String, i64>,
    pub damage_targets: HashMap<String, HashMap<String, i64>>,
    pub ability_targets: HashMap<String, HashMap<String, i64>>,
    pub hero_hits: HashMap<String, i64>,
    pub max_hero_hit: Option<AssembledMaxHeroHit>,
    pub healing: HashMap<String, i64>,
    pub ability_uses: HashMap<String, i64>,
    pub item_uses: HashMap<String, i64>,
    pub gold_reasons: HashMap<String, i64>,
    pub xp_reasons: HashMap<String, i64>,
    pub kills_log_indices: Vec<usize>,
    pub purchase_log_indices: Vec<usize>,
    pub runes_log_indices: Vec<usize>,
    pub buyback_log_indices: Vec<usize>,
    pub buybacks: Vec<AssembledBuybackEvent>,
    pub assists_log: Vec<AssembledAssistLogEntry>,
    pub multi_kills: HashMap<String, i64>,
    pub kill_streaks: HashMap<String, i64>,
    pub killed_by: HashMap<String, i64>,
    pub lane_pos: BTreeMap<i64, BTreeMap<i64, i64>>,
    pub stuns_dealt: f64,
    pub kills: i64,
    pub deaths: i64,
    pub assists: i64,
    pub lane: i64,
    pub lane_role: i64,
    pub is_roaming: bool,
    pub lane_last_hits: i64,
    pub lane_denies: i64,
    pub lane_total_gold: i64,
    pub lane_total_xp: i64,
    pub lane_efficiency_pct: i64,
    pub lane_gold_adv: Option<i64>,
    pub lane_xp_adv: Option<i64>,
    pub net_worth: i64,
    pub gold: i64,
    pub gold_spent: i64,
    pub gold_ledger: Option<AssembledGoldLedger>,
    pub last_hits: i64,
    pub denies: i64,
    pub camps_stacked: i64,
    pub creeps_stacked: i64,
    pub obs_placed: i64,
    pub sen_placed: i64,
    pub rune_pickups: i64,
    pub tower_kills: i64,
    pub buyback_count: i64,
    pub is_radiant: bool,
    pub win: i64,
    pub hero_damage: i64,
    pub tower_damage: i64,
    pub hero_healing: i64,
    pub killed: HashMap<String, i64>,
    pub kill_categories: KillCategories,
    pub life_state_dead: i64,
    pub firstblood_claimed: i64,
    pub raw_teamfight_participation: f64,
    pub purchase: HashMap<String, i64>,
    pub purchase_time: HashMap<String, i64>,
    pub first_purchase_time: HashMap<String, i64>,
    pub purchase_tpscroll: i64,
    pub purchase_ward_observer: i64,
    pub purchase_ward_sentry: i64,
    pub observer_uses: i64,
    pub sentry_uses: i64,
    pub observers_placed: i64,
}

/// Complete post-parsed match payload produced inside `py.detach()`.
pub struct AssembledMatch {
    pub radiant_win: Option<bool>,
    pub first_blood_time: i64,
    pub radiant_score: i64,
    pub dire_score: i64,
    pub tower_status_radiant: u32,
    pub tower_status_dire: u32,
    pub barracks_status_radiant: u32,
    pub barracks_status_dire: u32,
    pub game_times_min: Vec<i64>,
    pub radiant_gold_adv: Vec<i64>,
    pub radiant_xp_adv: Vec<i64>,
    pub players: [AssembledPlayer; 10],
    pub combat_log: Vec<CombatLogEntry>,
    pub objectives_raw: ObjectiveRecords,
    pub objectives: Vec<AssembledObjective>,
    pub wards: Vec<WardEvent>,
    pub runes: Vec<Rune>,
    pub chat: Vec<ChatMessage>,
    pub courier_snapshots: Vec<CourierSnapshot>,
    pub draft: Vec<DraftEvent>,
    pub neutral_items: Vec<NeutralItemFound>,
    pub neutral_creeps: Vec<AssembledNeutralCreep>,
    pub camp_stacks: Vec<AssembledCampStack>,
    pub smoke_events: Vec<AssembledSmokeEvent>,
    pub vision_modifiers: Vec<AssembledVisionModifierEvent>,
    pub vision_modifier_pairing_issues: Vec<AssembledVisionModifierPairingIssue>,
    pub hero_visibility_events: Vec<HeroVisibilityEvent>,
    pub entity_visibility_events: Vec<EntityVisibilityEvent>,
    pub fights: Vec<AssembledFight>,
    pub opendota_teamfights: Vec<AssembledOpenDotaTeamfight>,
    pub state_index: Option<StateIndex>,
}

/// Execute the full post-parse pipeline in safe Rust, consuming `records` and
/// draining replay message buffers.
pub fn assemble_match(
    replay: &mut Replay,
    records: MatchCollectorRecords,
    camp_centres: &[(i64, f64, f64)],
    ancients: &HashSet<String>,
) -> AssembledMatch {
    assemble_match_with_state(replay, records, camp_centres, ancients, None)
}

/// Execute the full post-parse pipeline, optionally building a [`StateIndex`]
/// for point-in-time `match.at()` queries.
pub fn assemble_match_with_state(
    replay: &mut Replay,
    records: MatchCollectorRecords,
    camp_centres: &[(i64, f64, f64)],
    ancients: &HashSet<String>,
    state_config: Option<StateConfig>,
) -> AssembledMatch {
    let raw_combat_log = std::mem::take(&mut replay.messages.combat_log);
    let smoke_game_times = std::mem::take(&mut replay.messages.smoke_game_times);
    let chat = std::mem::take(&mut replay.messages.chat);
    let chat_events = std::mem::take(&mut replay.messages.chat_events);
    let neutral_items = std::mem::take(&mut replay.messages.neutral_items);

    let MatchCollectorRecords {
        draft,
        courier,
        movement,
        summon_sightings,
        vitals,
        unit_histories,
        creeps,
        projectiles,
        building_histories,
        glyph_history,
        courier_histories,
        runes,
        buybacks,
        gold_final,
        intervals,
        interval_players,
        interval_team_slots,
        ward_events,
        neutral_creeps,
        camp_stacks,
        stack_credits,
        objectives: obj_records,
        visibility,
        players: player_records,
    } = records;

    // 0. Build opt-in world-state index before consuming dense/minute snapshots.
    let state_index = state_config.map(|config| {
        StateIndex::build(
            config,
            replay.clock.clock.clone(),
            StateInputs {
                snapshots: &player_records.snapshots,
                minute_snapshots: &player_records.minute_snapshots,
                hero_visibility: &visibility.hero_events,
                wards: &ward_events,
                runes: &runes,
                couriers: if courier_histories.is_some() {
                    &[]
                } else {
                    &courier
                },
            },
        )
        .with_timer_anchor(replay.clock.timer_anchor_tick)
        .with_inventories(player_records.inventories)
        .with_couriers(courier_histories)
        .with_movement(movement)
        .with_summon_sightings(summon_sightings)
        .with_vitals(vitals)
        .with_units(unit_histories)
        .with_creeps(creeps)
        .with_projectiles(projectiles)
        .with_buildings(building_histories)
        .with_glyphs(glyph_history)
    });

    // 1. Build NPC snapshot index for smoke/vision before consuming dense snapshots.
    let npc_index = NpcSnapshotIndex::build(&player_records.snapshots);

    // 2. Interleave starting items, apply combat name updates, run CombatAggregator
    //    + SmokeExtractor + VisionModifierExtractor on pre-backfill entries.
    let mut smoke_ext = SmokeExtractor::default();
    let mut vision_ext = VisionModifierExtractor::default();
    let (mut all_entries, mut combat_agg, combat_names) = interleave_and_aggregate(
        raw_combat_log,
        player_records.starting_items,
        player_records.combat_name_updates,
        smoke_game_times,
        &mut smoke_ext,
        &mut vision_ext,
    );

    // Finalize smoke and vision BEFORE pre-horn combat-log backfill, matching
    // _native_parse.py's call order (smoke.finalize / vision.finalize evaluate
    // before build_parsed_match runs _backfill_pre_horn_combat_log_times).
    let smoke_events = smoke_ext.finalize(&npc_index);
    let final_game_time_s = replay.clock.duration_s.or(replay.clock.combat_log_time_s);
    let (vision_modifiers, vision_modifier_pairing_issues) =
        vision_ext.finalize(&npc_index, final_game_time_s);
    drop(npc_index);

    // 3. Resolve radiant_win (3rd tier: ancient DEATH fallback).
    let radiant_win = replay
        .match_identity
        .radiant_win
        .or_else(|| radiant_win_from_ancient(&all_entries));

    // 4. Backfill pre-horn combat-log game_time_s.
    let clock = &replay.clock.clock;
    let combat_log_start_s = replay
        .clock
        .combat_log_start_s
        .or(replay.clock.opendota_start_s)
        .or_else(|| clock.game_start_time_s.map(round_positive_seconds));
    backfill_pre_horn_times(&mut all_entries, combat_log_start_s);

    // 5. Populate buyback_log from all_entries.
    collect_buyback_log(&all_entries, &mut combat_agg);

    // 6. Interval series and advantage curves.
    let (interval_min_series, interval_adv) = build_interval_series_and_advantage(&intervals);

    // 7. First blood death entry & fallback first_blood_time.
    let first_blood_idx = first_blood_death_index(&all_entries, &chat_events);
    let first_blood_time = match first_blood_idx {
        Some(idx) => {
            let fb = &all_entries[idx];
            if let Some(gt) = fb.game_time_s {
                gt
            } else if clock.game_start_tick.is_some() {
                tick_game_seconds(fb.tick, clock).max(0)
            } else {
                0
            }
        }
        None => 0,
    };

    // 8. Build per-player team_slots map (first wins, matching setdefault) and
    //    group buyback spends & final ledgers by logical player_id.
    let mut team_slots: HashMap<(u8, usize), usize> = HashMap::new();
    for (team, team_slot, pid) in interval_team_slots {
        team_slots.entry((team, team_slot)).or_insert(pid);
    }

    let mut buyback_spends_by_player: [Vec<&BuybackSpend>; 10] =
        std::array::from_fn(|_| Vec::new());
    for spend in &buybacks {
        if let Some(&pid) = team_slots.get(&(spend.team, spend.team_slot)) {
            if pid < 10 {
                buyback_spends_by_player[pid].push(spend);
            }
        }
    }

    let mut final_ledgers: [Option<&LedgerSample>; 10] = [None; 10];
    for sample in &gold_final {
        if sample.ledger.is_some() && sample.player_id < 10 {
            final_ledgers[sample.player_id] = Some(sample);
        }
    }

    // 9. Single pass over dense snapshots and minute snapshots to build per-player
    //    time series, position_log, ability snapshots, final_items, level, identity,
    //    dead_seconds fallback, lane_samples fallback, and compact FightSnapshots.
    let minute_series =
        build_minute_series(&player_records.minute_snapshots, clock.game_start_tick);
    let mut players: [AssembledPlayer; 10] = std::array::from_fn(|player_id| AssembledPlayer {
        player_id,
        ..AssembledPlayer::default()
    });

    let mut fight_snaps: [Vec<FightSnapshot>; 10] = std::array::from_fn(|_| Vec::new());
    let mut has_named_identity = [false; 10];
    let mut fallback_identity: [Option<(String, i64)>; 10] = std::array::from_fn(|_| None);
    let mut dead_seconds_fallback: [HashSet<i64>; 10] = std::array::from_fn(|_| HashSet::new());
    let mut lane_samples_by_player: [Vec<(i64, f64, f64)>; 10] =
        std::array::from_fn(|_| Vec::new());
    let has_tick_lane_samples = !player_records.lane_samples.is_empty();
    let has_interval_samples = !player_records.interval_samples.is_empty();

    if has_tick_lane_samples {
        for s in &player_records.lane_samples {
            if s.player_id < 10 {
                lane_samples_by_player[s.player_id].push((s.game_time_s, s.x, s.y));
            }
        }
    }

    for snap in player_records.snapshots {
        let pid = snap.player_id;
        if pid >= 10 {
            continue;
        }
        let pp = &mut players[pid];
        pp.times.push(snap.tick);
        pp.gold_t.push(snap.gold);
        pp.total_earned_gold_t.push(snap.total_earned_gold);
        pp.net_worth_t.push(snap.net_worth);
        pp.lh_t.push(snap.lh);
        pp.dn_t.push(snap.dn);
        pp.xp_t.push(snap.xp);
        pp.total_earned_xp_t.push(snap.total_earned_xp);
        pp.hp_t.push(snap.hp);
        pp.max_hp_t.push(snap.max_hp);
        pp.mana_t.push(snap.mana);
        pp.max_mana_t.push(snap.max_mana);

        if let (Some(x), Some(y)) = (snap.x, snap.y) {
            pp.position_log.push((snap.tick, x, y));
            if !has_tick_lane_samples {
                if let Ok(Some(sec)) = clock.game_seconds_at(i64::from(snap.tick)) {
                    if sec <= LANE_WINDOW_S {
                        lane_samples_by_player[pid].push((sec, x, y));
                    }
                }
            }
        }

        if !snap.npc_name.is_empty() {
            pp.hero_name = snap.npc_name.to_string();
            pp.team = snap.team;
            has_named_identity[pid] = true;
        } else if !has_named_identity[pid] {
            fallback_identity[pid] = Some((snap.npc_name.to_string(), snap.team));
        }

        if !has_interval_samples && snap.life_state != 0 {
            let sec = snap
                .game_time_s
                .unwrap_or_else(|| i64::from(snap.tick / 30));
            dead_seconds_fallback[pid].insert(sec);
        }

        if !snap.ability_levels.is_empty() {
            pp.ability_snapshots.push((snap.tick, snap.ability_levels));
        }

        pp.final_items = snap.items;
        pp.level = snap.level;

        fight_snaps[pid].push(FightSnapshot {
            tick: snap.tick,
            x: snap.x,
            y: snap.y,
            total_earned_xp: snap.total_earned_xp,
        });
    }

    for pid in 0..10 {
        if !has_named_identity[pid] {
            if let Some((hero, team)) = fallback_identity[pid].take() {
                players[pid].hero_name = hero;
                players[pid].team = team;
            }
        }
        players[pid]
            .ability_snapshots
            .sort_by_key(|(tick, _)| *tick);
    }

    let mut scoreboard_by_pid: [Option<(i64, i64, i64)>; 10] = [None; 10];
    for row in player_records.scoreboard {
        if row.player_id < 10 {
            scoreboard_by_pid[row.player_id] = Some((row.kills, row.deaths, row.assists));
        }
    }

    let mut interval_dead_counts = [0i64; 10];
    if has_interval_samples {
        for s in &player_records.interval_samples {
            if s.player_id < 10 && matches!(s.life_state, Some(1 | 2)) {
                interval_dead_counts[s.player_id] += 1;
            }
        }
    }

    // 10. Populate per-player series, combat aggregates, lane stats, terminal scalars.
    let mut combat_players_iter = combat_agg.players.into_iter();
    let mut minute_iter = minute_series.into_iter();
    for pid in 0..10 {
        let agg = combat_players_iter.next().unwrap();
        let mts = minute_iter.next().unwrap();
        let pp = &mut players[pid];

        let interval_ts = interval_min_series.get(&pid);
        if let Some(its) = interval_ts {
            pp.times_min = its.ticks.clone();
            pp.game_times_min = its.times.clone();
            pp.gold_t_min = its.gold_t.clone();
            pp.total_earned_gold_t_min = its.gold_t.clone();
            pp.total_earned_xp_t_min = its.xp_t.clone();
            pp.net_worth_t_min = its.net_worth_t.clone();
            pp.lh_t_min = its.lh_t.clone();
            pp.dn_t_min = its.dn_t.clone();
            pp.xp_t_min = its.xp_t.clone();
            pp.camps_stacked_t_min = its.camps_stacked_t.clone();
            pp.tower_damage_t_min = its.tower_damage_t.clone();
            pp.total_hero_damage_t_min = if !its.hero_damage_t.is_empty() {
                its.hero_damage_t.clone()
            } else {
                mts.total_hero_damage_t
            };
        } else {
            pp.times_min = mts.ticks;
            pp.game_times_min = mts.game_times_s;
            pp.gold_t_min = mts.total_earned_gold_t.clone();
            pp.total_earned_gold_t_min = mts.total_earned_gold_t;
            pp.total_earned_xp_t_min = mts.total_earned_xp_t;
            pp.net_worth_t_min = mts.net_worth_t;
            pp.lh_t_min = mts.lh_t;
            pp.dn_t_min = mts.dn_t;
            pp.xp_t_min = mts.xp_t;
            pp.total_hero_damage_t_min = mts.total_hero_damage_t;
        }
        pp.total_hero_healing_t_min = mts.total_hero_healing_t;
        pp.total_deaths_t_min = mts.total_deaths_t;
        pp.total_stuns_t_min = mts.total_stuns_t;

        if combat_agg.touched[pid] {
            pp.damage = agg.damage;
            pp.damage_taken = agg.damage_taken;
            pp.damage_by_type = agg.damage_by_type;
            pp.damage_taken_by_type = agg.damage_taken_by_type;
            pp.damage_inflictor = agg.damage_inflictor;
            pp.damage_inflictor_received = agg.damage_inflictor_received;
            pp.damage_targets = agg.damage_targets;
            pp.ability_targets = agg.ability_targets;
            pp.hero_hits = agg.hero_hits;
            pp.max_hero_hit = resolve_max_hero_hit(agg.max_hero_hit, &all_entries, clock);
            pp.healing = agg.healing;
            pp.ability_uses = agg.ability_uses;
            pp.observer_uses = agg
                .item_uses
                .get("item_ward_observer")
                .copied()
                .unwrap_or(0);
            pp.sentry_uses = agg.item_uses.get("item_ward_sentry").copied().unwrap_or(0);
            pp.item_uses = agg.item_uses;
            pp.gold_reasons = agg.gold_reasons;
            pp.xp_reasons = agg.xp_reasons;
            pp.kills_log_indices = agg.kills_log;
            pp.multi_kills = agg.multi_kills;
            pp.kill_streaks = agg.kill_streaks;
            pp.killed_by = agg.killed_by;

            let purchase_aggs = build_purchase_aggregates(&agg.purchase_log, &all_entries, clock);
            pp.purchase_log_indices = purchase_aggs.filtered_log;
            pp.purchase = purchase_aggs.purchase;
            pp.purchase_time = purchase_aggs.purchase_time;
            pp.first_purchase_time = purchase_aggs.first_purchase_time;
            pp.purchase_tpscroll = purchase_aggs.purchase_tpscroll;
            pp.purchase_ward_observer = purchase_aggs.purchase_ward_observer;
            pp.purchase_ward_sentry = purchase_aggs.purchase_ward_sentry;

            pp.runes_log_indices = agg.runes_log;
            pp.buybacks = build_player_buybacks(
                pid,
                &agg.buyback_log,
                &all_entries,
                &pp.times,
                &pp.net_worth_t,
                &buyback_spends_by_player[pid],
            );
            pp.buyback_log_indices = agg.buyback_log;
            pp.stuns_dealt = agg.stuns_dealt;
            pp.hero_damage = agg.hero_damage;
            pp.tower_damage = agg.tower_damage;
            pp.hero_healing = agg.hero_healing;
        }

        // Compute killed + specialty kill categories BEFORE _credit_non_hero_kills
        // (matching assembly.py: non-hero kills append to kills_log only).
        pp.killed = killed_counts(&pp.kills_log_indices, &all_entries);
        pp.kill_categories = categorize_kills(&pp.killed, ancients);

        if let Some((k, d, a)) = scoreboard_by_pid[pid] {
            pp.kills = k;
            pp.deaths = d;
            pp.assists = a;
        }

        pp.lane_pos = build_lane_pos(&lane_samples_by_player[pid]);
        let lane_team = if matches!(pp.team, 2 | 3) {
            pp.team
        } else if pid >= 5 {
            3
        } else {
            2
        };
        let (lane, lane_role, is_roaming) = assign_lane(&pp.lane_pos, lane_team);
        pp.lane = lane;
        pp.lane_role = lane_role;
        pp.is_roaming = is_roaming;

        if pp.lh_t_min.len() > 10 {
            pp.lane_last_hits = pp.lh_t_min[10];
        }
        if pp.dn_t_min.len() > 10 {
            pp.lane_denies = pp.dn_t_min[10];
        }
        if pp.total_earned_gold_t_min.len() > 10 {
            pp.lane_total_gold = pp.total_earned_gold_t_min[10];
        }
        if pp.total_earned_xp_t_min.len() > 10 {
            pp.lane_total_xp = pp.total_earned_xp_t_min[10];
        }

        if let Some(&nw) = pp.net_worth_t.last() {
            pp.net_worth = nw;
        }
        if let Some(&g) = pp.gold_t.last() {
            pp.gold = g;
        }
        pp.gold_ledger = build_gold_ledger(interval_ts, final_ledgers[pid]);
        if let Some(final_snap) = pp.gold_ledger.as_ref().and_then(|l| l.final_snapshot) {
            // Index 14 = spent_on_items, index 15 = spent_on_consumables (see team_data.rs).
            pp.gold_spent = final_snap.ledger.required[14] + final_snap.ledger.required[15];
        }
        if let Some(&lh) = pp.lh_t.last() {
            pp.last_hits = lh;
        }
        if let Some(&dn) = pp.dn_t.last() {
            pp.denies = dn;
        }

        pp.life_state_dead = if has_interval_samples {
            interval_dead_counts[pid]
        } else {
            dead_seconds_fallback[pid].len() as i64
        };

        let stats = interval_players[pid];
        pp.camps_stacked = stats.camps_stacked;
        pp.creeps_stacked = stats.creeps_stacked;
        pp.obs_placed = stats.obs_placed;
        pp.sen_placed = stats.sen_placed;
        pp.rune_pickups = stats.rune_pickups;
        pp.tower_kills = stats.tower_kills;
        pp.firstblood_claimed = stats.firstblood_claimed;
        pp.raw_teamfight_participation = stats.teamfight_participation;

        pp.buyback_count = pp.buyback_log_indices.len() as i64;
        pp.is_radiant = pp.team == 2;
        pp.win = i64::from(radiant_win.is_some_and(|w| pp.is_radiant == w));

        if pp.lane_total_gold > 0 {
            pp.lane_efficiency_pct =
                ((pp.lane_total_gold as f64) / LANE_GOLD_BASELINE * 100.0) as i64;
        }
    }

    // 11. Non-hero kills, assists log, neutral camps.
    let player_teams: [i64; 10] = std::array::from_fn(|i| players[i].team);
    let player_heroes: [String; 10] = std::array::from_fn(|i| players[i].hero_name.clone());
    let mut kills_logs: [Vec<usize>; 10] =
        std::array::from_fn(|i| std::mem::take(&mut players[i].kills_log_indices));
    credit_non_hero_kills(
        &mut kills_logs,
        &player_teams,
        &all_entries,
        &combat_names,
        &player_records.kill_ticks,
        &player_records.death_ticks,
    );
    for i in 0..10 {
        players[i].kills_log_indices = std::mem::take(&mut kills_logs[i]);
    }

    let assists_logs = populate_assists_log(
        &player_heroes,
        &player_teams,
        &all_entries,
        &combat_names,
        &player_records.assist_ticks,
        &player_records.death_ticks,
        player_records.resource_indices,
        clock,
    );
    for (i, log) in assists_logs.into_iter().enumerate() {
        players[i].assists_log = log;
    }

    let resolved_creeps = resolve_neutral_creeps(neutral_creeps, &all_entries, &combat_names);
    let credited_stacks = {
        let pos_refs: [&[(u32, f64, f64)]; 10] =
            std::array::from_fn(|i| players[i].position_log.as_slice());
        credit_camp_stacks(
            camp_stacks,
            &stack_credits,
            &team_slots,
            &pos_refs,
            camp_centres,
        )
    };

    // 12. Lane advantages.
    compute_lane_advantages(&mut players);

    // 13. Wards per player.
    populate_player_wards(&ward_events, &mut players, clock);

    // 14. Retime rune pickups + unified objectives + building status.
    let opendota_start_s = if !chat_events.is_empty() {
        if let Some(start_s) = replay.clock.opendota_start_s {
            retime_rune_pickups(&mut all_entries, &chat_events, start_s);
            Some(start_s)
        } else {
            None
        }
    } else {
        None
    };

    let objectives = build_objectives(
        &obj_records,
        &combat_names,
        first_blood_idx,
        &player_teams,
        clock,
        &chat_events,
        opendota_start_s,
        &all_entries,
    );

    let (tower_status_radiant, tower_status_dire, barracks_status_radiant, barracks_status_dire) =
        compute_building_status(&obj_records.tower_kills, &obj_records.barracks_kills);

    // 15. Advantage curves (intervals or minute-series fallback).
    let advantage = interval_adv.or_else(|| radiant_adv_from_minute_series(&players));
    let (game_times_min, radiant_gold_adv, radiant_xp_adv) = match advantage {
        Some(adv) => (adv.game_times_min, adv.radiant_gold_adv, adv.radiant_xp_adv),
        None => (Vec::new(), Vec::new(), Vec::new()),
    };

    // 16. Fights + OpenDota teamfights.
    let mut hero_to_slot: HashMap<String, usize> = HashMap::new();
    let mut slot_to_team: HashMap<usize, i64> = HashMap::new();
    for pp in &players {
        if !pp.hero_name.is_empty() {
            hero_to_slot.insert(pp.hero_name.clone(), pp.player_id);
        }
        if pp.team != 0 {
            slot_to_team.insert(pp.player_id, pp.team);
        }
    }

    let snapshot_lookups: [SnapshotLookup; 10] = fight_snaps.map(SnapshotLookup::new);
    let fights = detect_fights(
        &all_entries,
        &hero_to_slot,
        &snapshot_lookups,
        &slot_to_team,
    );

    let aegis_pickups_s: Vec<(i64, usize)> = objectives
        .iter()
        .filter_map(|obj| {
            if matches!(
                obj.obj_type,
                "CHAT_MESSAGE_AEGIS" | "CHAT_MESSAGE_AEGIS_STOLEN"
            ) {
                obj.slot
                    .and_then(|s| usize::try_from(s).ok())
                    .map(|s| (obj.time, s))
            } else {
                None
            }
        })
        .collect();
    let opendota_teamfights = detect_opendota_teamfights_from_intervals(
        &all_entries,
        &hero_to_slot,
        clock,
        &player_records.interval_samples,
        &aegis_pickups_s,
    );

    // 17. Fallback team scores (overlaid by match_details in Python when present).
    let radiant_score = players
        .iter()
        .filter(|pp| pp.team == 2)
        .map(|pp| pp.kills)
        .sum();
    let dire_score = players
        .iter()
        .filter(|pp| pp.team == 3)
        .map(|pp| pp.kills)
        .sum();

    AssembledMatch {
        radiant_win,
        first_blood_time,
        radiant_score,
        dire_score,
        tower_status_radiant,
        tower_status_dire,
        barracks_status_radiant,
        barracks_status_dire,
        game_times_min,
        radiant_gold_adv,
        radiant_xp_adv,
        players,
        combat_log: all_entries,
        objectives_raw: obj_records,
        objectives,
        wards: ward_events,
        runes,
        chat,
        courier_snapshots: courier,
        draft,
        neutral_items,
        neutral_creeps: resolved_creeps,
        camp_stacks: credited_stacks,
        smoke_events,
        vision_modifiers,
        vision_modifier_pairing_issues,
        hero_visibility_events: visibility.hero_events,
        entity_visibility_events: visibility.entity_events,
        fights,
        opendota_teamfights,
        state_index,
    }
}
