//! Match-level and per-player assembly helpers: intervals, advantage curves,
//! lane heatmaps & assignments, buybacks, gold ledgers, ward logs & maps,
//! objectives + chat-event tick alignment, building status, and neutral camps.
//!
//! Mirrors `src/gem/results/assembly.py`, `src/gem/extractors/lane.py`,
//! `src/gem/extractors/neutral_camps.py`, and `src/gem/results/derived.py`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use crate::collectors::{
    BarracksKill, BuybackSpend, CampStack, GoldLedger, IntervalSnapshot, LedgerSample,
    NeutralCreep, ObjectiveRecords, PlayerSnapshot, StackCredit, TowerKill, WardEvent, WardType,
    od_cell_index,
};
use crate::proto::DotaChatMessage;
use crate::replay::ChatEvent;
use crate::state::combat_log::{CombatLogEntry, CombatLogType};
use crate::state::game_clock::GameClock;

use super::combat::{
    CHAT_MATCH_WINDOW_TICKS, CombatHeroNames, entry_game_seconds, tick_game_seconds,
};

const WORLD_UNITS_PER_CELL: f64 = 128.0;
const MINUTE_TICKS: f64 = 1800.0;
const BUYBACK_SPEND_WINDOW_TICKS: i64 = 2;
const BUYBACK_BASE_COST: i64 = 200;
const BUYBACK_NET_WORTH_DIVISOR: i64 = 13;
const STACKER_WINDOW_START_TICKS: i64 = 10 * 30;
const STACKER_WINDOW_END_TICKS: i64 = 3 * 30;
const STACKER_MAX_DISTANCE: f64 = 1500.0;

const LANE_BOT: i64 = 1;
const LANE_MID: i64 = 2;
const LANE_TOP: i64 = 3;
const LANE_RADIANT_JUNGLE: i64 = 4;
const LANE_DIRE_JUNGLE: i64 = 5;

const ROLE_SAFE: i64 = 1;
const ROLE_MID: i64 = 2;
const ROLE_OFF: i64 = 3;
const ROLE_JUNGLE: i64 = 4;

const ROAMING_SHARE: f64 = 0.45;
const GRID_ORIGIN: i64 = 64;
const GRID_SIZE: i64 = 128;

/// Convert logical player id (`0..10`) to OpenDota `player_slot` (`0..4`, `128..132`).
#[must_use]
pub(crate) const fn player_id_to_player_slot(player_id: usize) -> i64 {
    if player_id < 5 {
        player_id as i64
    } else {
        128 + (player_id as i64 - 5)
    }
}

// ---------------------------------------------------------------------------
// Player minute series (from minute_snapshots) and interval series
// ---------------------------------------------------------------------------

#[derive(Default)]
pub(crate) struct MinuteSeries {
    pub(crate) ticks: Vec<u32>,
    pub(crate) game_times_s: Vec<i64>,
    pub(crate) total_earned_gold_t: Vec<i64>,
    pub(crate) total_earned_xp_t: Vec<i64>,
    pub(crate) net_worth_t: Vec<i64>,
    pub(crate) lh_t: Vec<i64>,
    pub(crate) dn_t: Vec<i64>,
    pub(crate) xp_t: Vec<i64>,
    pub(crate) total_hero_damage_t: Vec<i64>,
    pub(crate) total_hero_healing_t: Vec<i64>,
    pub(crate) total_deaths_t: Vec<i64>,
    pub(crate) total_stuns_t: Vec<f64>,
}

pub(crate) fn build_minute_series(
    minute_snapshots: &[PlayerSnapshot],
    game_start_tick: Option<u32>,
) -> [MinuteSeries; 10] {
    let mut seen: [BTreeMap<i64, usize>; 10] = std::array::from_fn(|_| BTreeMap::new());
    let mut per_player_count = [0i64; 10];

    for (idx, snap) in minute_snapshots.iter().enumerate() {
        let pid = snap.player_id;
        if pid >= 10 {
            continue;
        }
        let i = per_player_count[pid];
        per_player_count[pid] += 1;
        let minute = if let Some(gt) = snap.game_time_s.filter(|&t| t >= 0) {
            gt / 60
        } else if let Some(start_tick) = game_start_tick {
            (i64::from(snap.tick) - i64::from(start_tick)).div_euclid(1800)
        } else {
            i
        };
        seen[pid].insert(minute, idx);
    }

    std::array::from_fn(|pid| {
        let mut out = MinuteSeries::default();
        let n = seen[pid].len();
        out.ticks.reserve(n);
        out.game_times_s.reserve(n);
        out.total_earned_gold_t.reserve(n);
        out.total_earned_xp_t.reserve(n);
        out.net_worth_t.reserve(n);
        out.lh_t.reserve(n);
        out.dn_t.reserve(n);
        out.xp_t.reserve(n);
        out.total_hero_damage_t.reserve(n);
        out.total_hero_healing_t.reserve(n);
        out.total_deaths_t.reserve(n);
        out.total_stuns_t.reserve(n);

        for &idx in seen[pid].values() {
            let snap = &minute_snapshots[idx];
            out.ticks.push(snap.tick);
            let gt = if let Some(t) = snap.game_time_s.filter(|&t| t >= 0) {
                (t / 60) * 60
            } else if let Some(start_tick) = game_start_tick {
                ((i64::from(snap.tick) - i64::from(start_tick)).div_euclid(1800)).max(0) * 60
            } else {
                (out.game_times_s.len() as i64) * 60
            };
            out.game_times_s.push(gt);
            out.total_earned_gold_t.push(snap.total_earned_gold);
            out.total_earned_xp_t.push(snap.total_earned_xp);
            out.net_worth_t.push(snap.net_worth);
            out.lh_t.push(snap.lh);
            out.dn_t.push(snap.dn);
            out.xp_t.push(snap.xp);
            out.total_hero_damage_t.push(snap.total_hero_damage);
            out.total_hero_healing_t.push(snap.total_hero_healing);
            out.total_deaths_t.push(snap.total_deaths);
            out.total_stuns_t.push(snap.total_stuns);
        }
        out
    })
}

pub(crate) struct IntervalPlayerSeries {
    pub(crate) ticks: Vec<u32>,
    pub(crate) times: Vec<i64>,
    pub(crate) gold_t: Vec<i64>,
    pub(crate) xp_t: Vec<i64>,
    pub(crate) lh_t: Vec<i64>,
    pub(crate) dn_t: Vec<i64>,
    pub(crate) net_worth_t: Vec<i64>,
    pub(crate) camps_stacked_t: Vec<i64>,
    pub(crate) tower_damage_t: Vec<i64>,
    pub(crate) hero_damage_t: Vec<i64>,
    pub(crate) ledger: Vec<Option<GoldLedger>>,
}

pub(crate) struct IntervalAdvantage {
    pub(crate) game_times_min: Vec<i64>,
    pub(crate) radiant_gold_adv: Vec<i64>,
    pub(crate) radiant_xp_adv: Vec<i64>,
}

fn complete_counter_series(values: Vec<Option<i64>>) -> Vec<i64> {
    if values.iter().any(Option::is_none) {
        return Vec::new();
    }
    values.into_iter().flatten().collect()
}

/// Extract complete interval batches once and produce both per-player minute
/// series and match-level Radiant advantage curves.
pub(crate) fn build_interval_series_and_advantage(
    snapshots: &[IntervalSnapshot],
) -> (
    HashMap<usize, IntervalPlayerSeries>,
    Option<IntervalAdvantage>,
) {
    if snapshots.is_empty() {
        return (HashMap::new(), None);
    }

    let expected_players: BTreeSet<usize> = snapshots
        .iter()
        .filter(|s| matches!(s.team, 2 | 3) && s.player_id < 10)
        .map(|s| s.player_id)
        .collect();
    if expected_players.is_empty() {
        return (HashMap::new(), None);
    }

    let mut by_time: BTreeMap<i64, HashMap<usize, &IntervalSnapshot>> = BTreeMap::new();
    for snap in snapshots {
        if snap.time_s < 0 || !matches!(snap.team, 2 | 3) {
            continue;
        }
        by_time
            .entry(snap.time_s)
            .or_default()
            .insert(snap.player_id, snap);
    }

    let batches: Vec<(i64, HashMap<usize, &IntervalSnapshot>)> = by_time
        .into_iter()
        .filter(|(_, by_player)| {
            by_player.len() == expected_players.len()
                && expected_players
                    .iter()
                    .all(|pid| by_player.contains_key(pid))
        })
        .collect();

    if batches.is_empty() {
        return (HashMap::new(), None);
    }

    let n = batches.len();
    let player_ids: Vec<usize> = expected_players.into_iter().collect();

    let mut game_times_min = Vec::with_capacity(n);
    let mut radiant_gold_adv = Vec::with_capacity(n);
    let mut radiant_xp_adv = Vec::with_capacity(n);

    let mut ticks_by_p: HashMap<usize, Vec<u32>> = HashMap::new();
    let mut times_by_p: HashMap<usize, Vec<i64>> = HashMap::new();
    let mut gold_by_p: HashMap<usize, Vec<i64>> = HashMap::new();
    let mut xp_by_p: HashMap<usize, Vec<i64>> = HashMap::new();
    let mut lh_by_p: HashMap<usize, Vec<i64>> = HashMap::new();
    let mut dn_by_p: HashMap<usize, Vec<i64>> = HashMap::new();
    let mut nw_by_p: HashMap<usize, Vec<i64>> = HashMap::new();
    let mut camps_by_p: HashMap<usize, Vec<Option<i64>>> = HashMap::new();
    let mut tower_by_p: HashMap<usize, Vec<Option<i64>>> = HashMap::new();
    let mut hero_by_p: HashMap<usize, Vec<Option<i64>>> = HashMap::new();
    let mut ledger_by_p: HashMap<usize, Vec<Option<GoldLedger>>> = HashMap::new();

    for &pid in &player_ids {
        ticks_by_p.insert(pid, Vec::with_capacity(n));
        times_by_p.insert(pid, Vec::with_capacity(n));
        gold_by_p.insert(pid, Vec::with_capacity(n));
        xp_by_p.insert(pid, Vec::with_capacity(n));
        lh_by_p.insert(pid, Vec::with_capacity(n));
        dn_by_p.insert(pid, Vec::with_capacity(n));
        nw_by_p.insert(pid, Vec::with_capacity(n));
        camps_by_p.insert(pid, Vec::with_capacity(n));
        tower_by_p.insert(pid, Vec::with_capacity(n));
        hero_by_p.insert(pid, Vec::with_capacity(n));
        ledger_by_p.insert(pid, Vec::with_capacity(n));
    }

    for (time_s, by_player) in batches {
        game_times_min.push(time_s);
        let mut gold_adv = 0i64;
        let mut xp_adv = 0i64;
        for &pid in &player_ids {
            let snap = by_player[&pid];
            let sign = if snap.team == 2 { 1 } else { -1 };
            gold_adv += sign * snap.gold;
            xp_adv += sign * snap.xp;

            ticks_by_p.get_mut(&pid).unwrap().push(snap.tick);
            times_by_p.get_mut(&pid).unwrap().push(snap.time_s);
            gold_by_p.get_mut(&pid).unwrap().push(snap.gold);
            xp_by_p.get_mut(&pid).unwrap().push(snap.xp);
            lh_by_p.get_mut(&pid).unwrap().push(snap.lh);
            dn_by_p.get_mut(&pid).unwrap().push(snap.dn);
            nw_by_p.get_mut(&pid).unwrap().push(snap.net_worth);
            camps_by_p.get_mut(&pid).unwrap().push(snap.camps_stacked);
            tower_by_p.get_mut(&pid).unwrap().push(snap.tower_damage);
            hero_by_p.get_mut(&pid).unwrap().push(snap.hero_damage);
            ledger_by_p.get_mut(&pid).unwrap().push(snap.ledger);
        }
        radiant_gold_adv.push(gold_adv);
        radiant_xp_adv.push(xp_adv);
    }

    let mut series = HashMap::with_capacity(player_ids.len());
    for pid in player_ids {
        series.insert(
            pid,
            IntervalPlayerSeries {
                ticks: ticks_by_p.remove(&pid).unwrap(),
                times: times_by_p.remove(&pid).unwrap(),
                gold_t: gold_by_p.remove(&pid).unwrap(),
                xp_t: xp_by_p.remove(&pid).unwrap(),
                lh_t: lh_by_p.remove(&pid).unwrap(),
                dn_t: dn_by_p.remove(&pid).unwrap(),
                net_worth_t: nw_by_p.remove(&pid).unwrap(),
                camps_stacked_t: complete_counter_series(camps_by_p.remove(&pid).unwrap()),
                tower_damage_t: complete_counter_series(tower_by_p.remove(&pid).unwrap()),
                hero_damage_t: complete_counter_series(hero_by_p.remove(&pid).unwrap()),
                ledger: ledger_by_p.remove(&pid).unwrap(),
            },
        );
    }

    (
        series,
        Some(IntervalAdvantage {
            game_times_min,
            radiant_gold_adv,
            radiant_xp_adv,
        }),
    )
}

/// Fallback advantage curves from dense per-player minute series.
pub(crate) fn radiant_adv_from_minute_series(
    players: &[super::AssembledPlayer; 10],
) -> Option<IntervalAdvantage> {
    let active: Vec<&super::AssembledPlayer> = players
        .iter()
        .filter(|pp| !pp.total_earned_gold_t_min.is_empty() && !pp.total_earned_xp_t_min.is_empty())
        .collect();
    if active.is_empty() {
        return None;
    }

    let origin = active
        .iter()
        .filter(|pp| pp.game_times_min.is_empty() && !pp.times_min.is_empty())
        .map(|pp| i64::from(pp.times_min[0]))
        .min()
        .unwrap_or(0);

    type MinuteBuckets = HashMap<usize, (i64, i64)>;
    let mut per_player: Vec<(i64, MinuteBuckets)> = Vec::with_capacity(active.len());
    let mut last_minute = 0usize;

    for pp in active {
        let sign = if pp.team == 2 { 1 } else { -1 };
        let mut by_minute: HashMap<usize, (i64, i64)> = HashMap::new();
        if !pp.game_times_min.is_empty() {
            let n = pp
                .game_times_min
                .len()
                .min(pp.total_earned_gold_t_min.len())
                .min(pp.total_earned_xp_t_min.len());
            for i in 0..n {
                let minute = (pp.game_times_min[i].div_euclid(60)).max(0) as usize;
                by_minute.insert(
                    minute,
                    (pp.total_earned_gold_t_min[i], pp.total_earned_xp_t_min[i]),
                );
                last_minute = last_minute.max(minute);
            }
        } else if !pp.times_min.is_empty() {
            let n = pp
                .times_min
                .len()
                .min(pp.total_earned_gold_t_min.len())
                .min(pp.total_earned_xp_t_min.len());
            for i in 0..n {
                let minute = (((i64::from(pp.times_min[i]) - origin) as f64) / MINUTE_TICKS)
                    .round_ties_even()
                    .max(0.0) as usize;
                by_minute.insert(
                    minute,
                    (pp.total_earned_gold_t_min[i], pp.total_earned_xp_t_min[i]),
                );
                last_minute = last_minute.max(minute);
            }
        } else {
            let n = pp
                .total_earned_gold_t_min
                .len()
                .min(pp.total_earned_xp_t_min.len());
            for i in 0..n {
                by_minute.insert(
                    i,
                    (pp.total_earned_gold_t_min[i], pp.total_earned_xp_t_min[i]),
                );
                last_minute = last_minute.max(i);
            }
        }
        per_player.push((sign, by_minute));
    }

    let n_minutes = last_minute.checked_add(1)?;
    // Guard against corrupted timestamps (e.g. m_fGameTime = 1e15) triggering OOM abort.
    if n_minutes > 100_000 {
        return None;
    }
    let mut radiant_gold_adv = vec![0i64; n_minutes];
    let mut radiant_xp_adv = vec![0i64; n_minutes];
    for (sign, by_minute) in per_player {
        let mut carry_gold = 0i64;
        let mut carry_xp = 0i64;
        for minute in 0..n_minutes {
            if let Some(&(g, x)) = by_minute.get(&minute) {
                carry_gold = g;
                carry_xp = x;
            }
            radiant_gold_adv[minute] += sign * carry_gold;
            radiant_xp_adv[minute] += sign * carry_xp;
        }
    }
    let game_times_min = (0..n_minutes).map(|m| (m as i64) * 60).collect();
    Some(IntervalAdvantage {
        game_times_min,
        radiant_gold_adv,
        radiant_xp_adv,
    })
}

// ---------------------------------------------------------------------------
// Gold ledger & buybacks
// ---------------------------------------------------------------------------

/// One gold ledger reading (`GoldLedgerSnapshot`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AssembledGoldLedgerSnapshot {
    pub tick: u32,
    pub game_time_s: i64,
    pub ledger: GoldLedger,
}

/// Player gold ledger (`GoldLedger`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssembledGoldLedger {
    pub final_snapshot: Option<AssembledGoldLedgerSnapshot>,
    pub per_minute: Vec<AssembledGoldLedgerSnapshot>,
}

pub(crate) fn build_gold_ledger(
    interval_ts: Option<&IntervalPlayerSeries>,
    final_sample: Option<&LedgerSample>,
) -> Option<AssembledGoldLedger> {
    let mut per_minute = Vec::new();
    if let Some(ts) = interval_ts {
        if !ts.ledger.is_empty() && ts.ledger.iter().all(Option::is_some) {
            per_minute.reserve(ts.ledger.len());
            for ((&tick, &game_time_s), opt_ledger) in
                ts.ticks.iter().zip(ts.times.iter()).zip(ts.ledger.iter())
            {
                if let Some(ledger) = *opt_ledger {
                    per_minute.push(AssembledGoldLedgerSnapshot {
                        tick,
                        game_time_s,
                        ledger,
                    });
                }
            }
        }
    }
    let final_snapshot = final_sample.and_then(|s| {
        s.ledger.map(|ledger| AssembledGoldLedgerSnapshot {
            tick: s.tick,
            game_time_s: s.time_s,
            ledger,
        })
    });
    if final_snapshot.is_none() && per_minute.is_empty() {
        return None;
    }
    Some(AssembledGoldLedger {
        final_snapshot,
        per_minute,
    })
}

/// Structured buyback event (`BuybackEvent`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AssembledBuybackEvent {
    pub tick: u32,
    pub player_slot: usize,
    pub cost: i128,
    pub net_worth: i64,
    pub cost_exact: bool,
    pub reliable_gold: Option<i128>,
    pub unreliable_gold: Option<i128>,
}

fn net_worth_at(times: &[u32], net_worth_t: &[i64], tick: u32) -> i64 {
    if times.is_empty() || net_worth_t.is_empty() {
        return 0;
    }
    let tick_i = i64::from(tick);
    let mut best_idx = 0usize;
    let mut best_dist = (i64::from(times[0]) - tick_i).abs();
    for (i, &t) in times.iter().enumerate().skip(1) {
        let d = (i64::from(t) - tick_i).abs();
        if d < best_dist {
            best_dist = d;
            best_idx = i;
        }
    }
    net_worth_t[best_idx]
}

fn buyback_cost_estimate(net_worth: i64) -> i128 {
    i128::from(BUYBACK_BASE_COST + net_worth.max(0) / BUYBACK_NET_WORTH_DIVISOR)
}

pub(crate) fn build_player_buybacks(
    player_id: usize,
    buyback_log: &[usize],
    entries: &[CombatLogEntry],
    times: &[u32],
    net_worth_t: &[i64],
    spends: &[&BuybackSpend],
) -> Vec<AssembledBuybackEvent> {
    let mut used = vec![false; spends.len()];
    let mut out = Vec::with_capacity(buyback_log.len());

    for &entry_idx in buyback_log {
        let tick = entries[entry_idx].tick;
        let tick_i = i64::from(tick);
        let nw = net_worth_at(times, net_worth_t, tick);

        let mut best: Option<(i64, usize)> = None;
        for (i, spend) in spends.iter().enumerate() {
            if used[i] {
                continue;
            }
            let dist = (i64::from(spend.tick) - tick_i).abs();
            if dist <= BUYBACK_SPEND_WINDOW_TICKS && best.is_none_or(|(bd, _)| dist < bd) {
                best = Some((dist, i));
            }
        }

        if let Some((_, i)) = best {
            used[i] = true;
            let spend = spends[i];
            out.push(AssembledBuybackEvent {
                tick,
                player_slot: player_id,
                cost: spend.cost,
                net_worth: nw,
                cost_exact: true,
                reliable_gold: spend.reliable_gold,
                unreliable_gold: spend.unreliable_gold,
            });
        } else {
            out.push(AssembledBuybackEvent {
                tick,
                player_slot: player_id,
                cost: buyback_cost_estimate(nw),
                net_worth: nw,
                cost_exact: false,
                reliable_gold: None,
                unreliable_gold: None,
            });
        }
    }

    out
}

// ---------------------------------------------------------------------------
// Lane heatmap & lane assignment
// ---------------------------------------------------------------------------

pub(crate) fn build_lane_pos(samples: &[(i64, f64, f64)]) -> BTreeMap<i64, BTreeMap<i64, i64>> {
    let mut lane_pos: BTreeMap<i64, BTreeMap<i64, i64>> = BTreeMap::new();
    for &(seconds, x, y) in samples {
        let expanded = seconds >= 0;
        let cx = od_cell_index(x, expanded);
        let cy = od_cell_index(y, expanded);
        *lane_pos.entry(cx).or_default().entry(cy).or_insert(0) += 1;
    }
    lane_pos
}

fn lane_for_cell(x: i64, y: i64) -> Option<i64> {
    let col = x - GRID_ORIGIN;
    let row = GRID_SIZE - (y - GRID_ORIGIN);
    if !(0..GRID_SIZE).contains(&row) || !(0..GRID_SIZE).contains(&col) {
        return None;
    }
    if (row - (GRID_SIZE - 1 - col)).abs() < 8 {
        return Some(LANE_MID);
    }
    if col < 27 || row < 27 {
        return Some(LANE_TOP);
    }
    if col >= 100 || row >= 100 {
        return Some(LANE_BOT);
    }
    if row < 50 {
        return Some(LANE_DIRE_JUNGLE);
    }
    if row >= 77 {
        return Some(LANE_RADIANT_JUNGLE);
    }
    Some(LANE_MID)
}

pub(crate) fn assign_lane(
    lane_pos: &BTreeMap<i64, BTreeMap<i64, i64>>,
    team: i64,
) -> (i64, i64, bool) {
    let mut counts = [0i64; 6];
    let mut total = 0i64;
    let mut mode = 0i64;
    let mut mode_count = 0i64;

    for (&x, col) in lane_pos {
        for (&y, &cnt) in col {
            let Some(lane) = lane_for_cell(x, y) else {
                continue;
            };
            let idx = lane as usize;
            for _ in 0..cnt {
                total += 1;
                counts[idx] += 1;
                if counts[idx] > mode_count {
                    mode = lane;
                    mode_count = counts[idx];
                }
            }
        }
    }

    if total == 0 {
        return (0, 0, false);
    }
    let radiant = team == 2;
    let role = match mode {
        LANE_BOT => {
            if radiant {
                ROLE_SAFE
            } else {
                ROLE_OFF
            }
        }
        LANE_MID => ROLE_MID,
        LANE_TOP => {
            if radiant {
                ROLE_OFF
            } else {
                ROLE_SAFE
            }
        }
        LANE_RADIANT_JUNGLE | LANE_DIRE_JUNGLE => ROLE_JUNGLE,
        _ => 0,
    };
    let is_roaming = (mode_count as f64) / (total as f64) < ROAMING_SHARE;
    (mode, role, is_roaming)
}

pub(crate) fn compute_lane_advantages(players: &mut [super::AssembledPlayer; 10]) {
    for role in [1i64, 2, 3] {
        let mut radiant: Vec<usize> = (0..10)
            .filter(|&i| players[i].team == 2 && players[i].lane_role == role)
            .collect();
        radiant.sort_by(|&a, &b| players[b].lane_total_gold.cmp(&players[a].lane_total_gold));

        let mut dire: Vec<usize> = (0..10)
            .filter(|&i| players[i].team == 3 && players[i].lane_role == role)
            .collect();
        dire.sort_by(|&a, &b| players[b].lane_total_gold.cmp(&players[a].lane_total_gold));

        for (r, d) in radiant.into_iter().zip(dire) {
            let rg = players[r].lane_total_gold;
            let rx = players[r].lane_total_xp;
            let dg = players[d].lane_total_gold;
            let dx = players[d].lane_total_xp;
            players[r].lane_gold_adv = Some(rg - dg);
            players[r].lane_xp_adv = Some(rx - dx);
            players[d].lane_gold_adv = Some(dg - rg);
            players[d].lane_xp_adv = Some(dx - rx);
        }
    }
}

// ---------------------------------------------------------------------------
// Ward per-player logs & cell maps
// ---------------------------------------------------------------------------

/// OpenDota-shaped `obs_left_log` / `sen_left_log` entry.
#[derive(Debug, Clone, PartialEq)]
pub struct AssembledWardLeftEntry {
    pub time: i64,
    pub entry_type: &'static str,
    pub key: Option<String>,
    pub slot: usize,
    pub player_slot: i64,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub attackername: Option<String>,
}

pub(crate) fn populate_player_wards(
    wards: &[WardEvent],
    players: &mut [super::AssembledPlayer; 10],
    clock: &GameClock,
) {
    let mut left_events: Vec<(u32, usize)> = wards
        .iter()
        .enumerate()
        .filter_map(|(i, w)| w.killed_tick.or(w.expires_tick).map(|t| (t, i)))
        .collect();
    left_events.sort_unstable();

    for (left_tick, idx) in left_events {
        let ward = &wards[idx];
        let left_id = ward.left_player_id.unwrap_or(ward.player_id);
        let Ok(pid) = usize::try_from(left_id) else {
            continue;
        };
        if pid >= 10 {
            continue;
        }
        let key = match (ward.x, ward.y) {
            (Some(x), Some(y)) => Some(format!(
                "[{},{}]",
                od_cell_index(x, true),
                od_cell_index(y, true)
            )),
            _ => None,
        };
        let attacker = ward.left_attacker.as_deref().unwrap_or(&ward.killer);
        let entry = AssembledWardLeftEntry {
            time: tick_game_seconds(left_tick, clock),
            entry_type: if ward.ward_type == WardType::Observer {
                "obs_left_log"
            } else {
                "sen_left_log"
            },
            key,
            slot: pid,
            player_slot: player_id_to_player_slot(pid),
            x: ward.x.map(|v| v / WORLD_UNITS_PER_CELL),
            y: ward.y.map(|v| v / WORLD_UNITS_PER_CELL),
            attackername: (!attacker.is_empty()).then(|| attacker.to_owned()),
        };
        if ward.ward_type == WardType::Observer {
            players[pid].obs_left_log.push(entry);
        } else {
            players[pid].sen_left_log.push(entry);
        }
    }

    for (idx, ward) in wards.iter().enumerate() {
        let Ok(pid) = usize::try_from(ward.player_id) else {
            continue;
        };
        if pid >= 10 {
            continue;
        }
        let pp = &mut players[pid];
        let coord_map = if ward.ward_type == WardType::Observer {
            pp.obs_log_indices.push(idx);
            &mut pp.obs
        } else {
            pp.sen_log_indices.push(idx);
            &mut pp.sen
        };
        if let (Some(x), Some(y)) = (ward.x, ward.y) {
            let xk = od_cell_index(x, true).to_string();
            let yk = od_cell_index(y, true).to_string();
            *coord_map.entry(xk).or_default().entry(yk).or_insert(0) += 1;
        }
    }

    for pp in players.iter_mut() {
        pp.observers_placed = pp.obs_log_indices.len() as i64;
    }
}

// ---------------------------------------------------------------------------
// Objectives & chat-event alignment
// ---------------------------------------------------------------------------

/// One entry in OpenDota's unified `objectives` timeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssembledObjective {
    pub time: i64,
    pub obj_type: &'static str,
    pub key: Option<String>,
    pub unit: Option<String>,
    pub slot: Option<i64>,
    pub player_slot: Option<i64>,
    pub team: Option<i64>,
    pub killer: Option<i64>,
    pub value: Option<u32>,
    pub victim_player_slot: Option<i64>,
}

const BUILDING_NAME_PARTS: [&str; 4] = ["_tower", "_rax_", "_healers", "_fort"];

fn align_ticks(first: &[u32], second: &[u32], window: i64) -> Vec<(usize, usize)> {
    let n = first.len();
    let m = second.len();
    // best[i][j] = (pairs, -distance) for first[i..] and second[j..].
    let mut best = vec![vec![(0i64, 0i64); m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            let mut opt = best[i + 1][j].max(best[i][j + 1]);
            let gap = (i64::from(first[i]) - i64::from(second[j])).abs();
            if gap <= window {
                let (pairs, neg_dist) = best[i + 1][j + 1];
                let cand = (pairs + 1, neg_dist - gap);
                if cand > opt {
                    opt = cand;
                }
            }
            best[i][j] = opt;
        }
    }

    let mut pairs_out = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    while i < n && j < m {
        let gap = (i64::from(first[i]) - i64::from(second[j])).abs();
        if gap <= window {
            let (pairs, neg_dist) = best[i + 1][j + 1];
            if best[i][j] == (pairs + 1, neg_dist - gap) {
                pairs_out.push((i, j));
                i += 1;
                j += 1;
                continue;
            }
        }
        if best[i][j] == best[i + 1][j] {
            i += 1;
        } else {
            j += 1;
        }
    }
    pairs_out
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_objectives(
    obj: &ObjectiveRecords,
    names: &CombatHeroNames,
    first_blood_idx: Option<usize>,
    pid_to_team: &[i64; 10],
    clock: &GameClock,
    chat_events: &[ChatEvent],
    opendota_start_s: Option<i64>,
    combat_log: &[CombatLogEntry],
) -> Vec<AssembledObjective> {
    let mut objectives: Vec<(u32, AssembledObjective)> = Vec::new();
    let mut chat_objectives: HashMap<&'static str, Vec<usize>> = HashMap::new();

    let push_chat = |objectives: &mut Vec<(u32, AssembledObjective)>,
                     chat_objectives: &mut HashMap<&'static str, Vec<usize>>,
                     tick: u32,
                     entry: AssembledObjective| {
        let idx = objectives.len();
        let kind = entry.obj_type;
        objectives.push((tick, entry));
        chat_objectives.entry(kind).or_default().push(idx);
    };

    let slot_pair = |pid: Option<usize>| -> (Option<i64>, Option<i64>) {
        match pid {
            Some(p) if p < 10 => (Some(p as i64), Some(player_id_to_player_slot(p))),
            _ => (None, None),
        }
    };

    // building_kill
    for death in combat_log {
        if death.log_type != CombatLogType::Death
            || !BUILDING_NAME_PARTS
                .iter()
                .any(|p| death.target_name.contains(p))
        {
            continue;
        }
        let pid = names.resolve_kill_pid(&death.damage_source_name, &death.attacker_name);
        let (slot, player_slot) = slot_pair(pid);
        let unit = if !death.damage_source_name.is_empty() {
            death.damage_source_name.to_string()
        } else if !death.attacker_name.is_empty() {
            death.attacker_name.to_string()
        } else {
            "dota_unknown".to_owned()
        };
        objectives.push((
            death.tick,
            AssembledObjective {
                time: entry_game_seconds(death, clock),
                obj_type: "building_kill",
                key: Some(death.target_name.to_string()),
                unit: Some(unit),
                slot,
                player_slot,
                team: None,
                killer: None,
                value: None,
                victim_player_slot: None,
            },
        ));
    }

    // CHAT_MESSAGE_ROSHAN_KILL
    for rk in &obj.roshan_kills {
        let pid = names.resolve_kill_pid(&rk.killer_source, &rk.killer);
        let team = pid
            .filter(|&p| p < 10)
            .map(|p| pid_to_team[p])
            .filter(|&t| t != 0);
        push_chat(
            &mut objectives,
            &mut chat_objectives,
            rk.tick,
            AssembledObjective {
                time: tick_game_seconds(rk.tick, clock),
                obj_type: "CHAT_MESSAGE_ROSHAN_KILL",
                key: None,
                unit: None,
                slot: None,
                player_slot: None,
                team,
                killer: None,
                value: None,
                victim_player_slot: None,
            },
        );
    }

    // CHAT_MESSAGE_AEGIS / _STOLEN / _DENIED
    for ae in &obj.aegis_events {
        let pid = usize::try_from(ae.player_id).ok().filter(|&p| p < 10);
        let (slot, player_slot) = slot_pair(pid);
        let obj_type = match ae.event_type {
            "stolen" => "CHAT_MESSAGE_AEGIS_STOLEN",
            "denied" => "CHAT_MESSAGE_DENIED_AEGIS",
            _ => "CHAT_MESSAGE_AEGIS",
        };
        push_chat(
            &mut objectives,
            &mut chat_objectives,
            ae.tick,
            AssembledObjective {
                time: tick_game_seconds(ae.tick, clock),
                obj_type,
                key: None,
                unit: None,
                slot,
                player_slot,
                team: None,
                killer: None,
                value: None,
                victim_player_slot: None,
            },
        );
    }

    // CHAT_MESSAGE_MINIBOSS_KILL
    for tm in &obj.tormentor_kills {
        let pid = usize::try_from(tm.killer_player_id)
            .ok()
            .filter(|&p| p < 10);
        let (slot, player_slot) = slot_pair(pid);
        let team = pid.map(|p| pid_to_team[p]).filter(|&t| t != 0);
        push_chat(
            &mut objectives,
            &mut chat_objectives,
            tm.tick,
            AssembledObjective {
                time: tick_game_seconds(tm.tick, clock),
                obj_type: "CHAT_MESSAGE_MINIBOSS_KILL",
                key: None,
                unit: None,
                slot,
                player_slot,
                team,
                killer: None,
                value: None,
                victim_player_slot: None,
            },
        );
    }

    // CHAT_MESSAGE_FIRSTBLOOD
    if let Some(fb_idx) = first_blood_idx {
        let fb = &combat_log[fb_idx];
        let killer_pid = names.resolve_kill_pid(&fb.damage_source_name, &fb.attacker_name);
        let victim_pid = names.hero_to_pid(&fb.target_name);
        let (slot, player_slot) = slot_pair(killer_pid);
        push_chat(
            &mut objectives,
            &mut chat_objectives,
            fb.tick,
            AssembledObjective {
                time: entry_game_seconds(fb, clock),
                obj_type: "CHAT_MESSAGE_FIRSTBLOOD",
                key: victim_pid.map(|v| v.to_string()),
                unit: None,
                slot,
                player_slot,
                team: None,
                killer: None,
                value: None,
                victim_player_slot: None,
            },
        );
    }

    // CHAT_MESSAGE_COURIER_LOST
    for cd in &obj.courier_deaths {
        let killer_pid = names.resolve_kill_pid(&cd.killer_source, &cd.killer);
        let killer_team = killer_pid
            .filter(|&p| p < 10)
            .map(|p| pid_to_team[p])
            .filter(|&t| matches!(t, 2 | 3));
        let owner_team = killer_team.map(|t| if t == 2 { 3 } else { 2 });
        let killer = killer_pid.filter(|&p| p < 10).map(player_id_to_player_slot);
        push_chat(
            &mut objectives,
            &mut chat_objectives,
            cd.tick,
            AssembledObjective {
                time: tick_game_seconds(cd.tick, clock),
                obj_type: "CHAT_MESSAGE_COURIER_LOST",
                key: None,
                unit: None,
                slot: None,
                player_slot: None,
                team: owner_team,
                killer,
                value: None,
                victim_player_slot: None,
            },
        );
    }

    // Pair with CDOTAUserMsg_ChatEvent entries.
    if !chat_events.is_empty() {
        let mut by_type: HashMap<&'static str, Vec<&ChatEvent>> = HashMap::new();
        for ev in chat_events {
            let raw_type = ev
                .message
                .decoded
                .r#type
                .unwrap_or(DotaChatMessage::ChatMessageInvalid as i32);
            if let Ok(msg_type) = DotaChatMessage::try_from(raw_type) {
                by_type.entry(msg_type.as_str_name()).or_default().push(ev);
            }
        }
        for (&chat_type, obj_indices) in &chat_objectives {
            let mut events = by_type.get(chat_type).cloned().unwrap_or_default();
            events.sort_by_key(|e| e.tick);
            let mut sorted_indices = obj_indices.clone();
            sorted_indices.sort_by_key(|&i| objectives[i].0);

            let first_ticks: Vec<u32> = sorted_indices.iter().map(|&i| objectives[i].0).collect();
            let second_ticks: Vec<u32> = events.iter().map(|e| e.tick).collect();
            let pairs = align_ticks(&first_ticks, &second_ticks, CHAT_MATCH_WINDOW_TICKS);

            for (entry_pos, event_pos) in pairs {
                let obj_entry = &mut objectives[sorted_indices[entry_pos]].1;
                let ev = events[event_pos];
                let decoded = &ev.message.decoded;
                let p1 = decoded.playerid_1();
                let p2 = decoded.playerid_2();
                let val = decoded.value();

                match chat_type {
                    "CHAT_MESSAGE_FIRSTBLOOD" => {
                        obj_entry.slot = Some(i64::from(p1));
                        obj_entry.player_slot = usize::try_from(p1)
                            .ok()
                            .filter(|&p| p < 10)
                            .map(player_id_to_player_slot);
                        obj_entry.team = None;
                        obj_entry.killer = None;
                        obj_entry.key = Some(p2.to_string());
                    }
                    "CHAT_MESSAGE_MINIBOSS_KILL" => {
                        obj_entry.slot = Some(i64::from(p1));
                        obj_entry.player_slot = usize::try_from(p1)
                            .ok()
                            .filter(|&p| p < 10)
                            .map(player_id_to_player_slot);
                        obj_entry.team = Some(i64::from(val));
                        obj_entry.killer = None;
                    }
                    "CHAT_MESSAGE_COURIER_LOST" => {
                        obj_entry.slot = None;
                        obj_entry.player_slot = None;
                        obj_entry.team = Some(i64::from(p2));
                        obj_entry.killer = Some(
                            usize::try_from(p1)
                                .ok()
                                .filter(|&p| p < 10)
                                .map_or(-1, player_id_to_player_slot),
                        );
                        obj_entry.value = Some(val);
                    }
                    _ => {}
                }
                if let (Some(raw_s), Some(start_s)) = (ev.tick_start_raw_s, opendota_start_s) {
                    obj_entry.time = raw_s - start_s;
                }
            }
        }
    }

    // Annotate firstblood victim_player_slot.
    if let Some(fb_indices) = chat_objectives.get("CHAT_MESSAGE_FIRSTBLOOD") {
        for &idx in fb_indices {
            let entry = &mut objectives[idx].1;
            if let Some(victim) = &entry.key {
                if !victim.is_empty() && victim.bytes().all(|b| b.is_ascii_digit()) {
                    if let Ok(pid) = victim.parse::<usize>() {
                        if pid < 10 {
                            entry.victim_player_slot = Some(player_id_to_player_slot(pid));
                        }
                    }
                }
            }
        }
    }

    objectives.sort_by_key(|(tick, entry)| (entry.time, *tick, entry.obj_type == "building_kill"));
    objectives.into_iter().map(|(_, entry)| entry).collect()
}

// ---------------------------------------------------------------------------
// Building status bitmasks (from tower/barracks kills, before match_details overlay)
// ---------------------------------------------------------------------------

pub(crate) fn compute_building_status(
    tower_kills: &[TowerKill],
    barracks_kills: &[BarracksKill],
) -> (u32, u32, u32, u32) {
    (
        tower_mask(tower_kills, 2),
        tower_mask(tower_kills, 3),
        barracks_mask(barracks_kills, 2),
        barracks_mask(barracks_kills, 3),
    )
}

fn lane_index(lane: &str) -> Option<u32> {
    match lane {
        "top" => Some(0),
        "mid" => Some(1),
        "bot" => Some(2),
        _ => None,
    }
}

fn tower_mask(kills: &[TowerKill], team: u32) -> u32 {
    let mut mask = (1u32 << 11) - 1;
    let mut tier4 = 9..=10u32;
    for kill in kills.iter().filter(|k| k.team == team) {
        let bit = if kill.tower_name.contains("_tower4") {
            tier4.next()
        } else {
            kill.tower_name
                .rsplit_once('_')
                .and_then(|(_, suffix)| lane_index(suffix))
                .and_then(|lane| {
                    [(0, "_tower1_"), (1, "_tower2_"), (2, "_tower3_")]
                        .into_iter()
                        .find_map(|(off, pat)| {
                            kill.tower_name.contains(pat).then_some(lane * 3 + off)
                        })
                })
        };
        if let Some(bit) = bit {
            mask &= !(1 << bit);
        }
    }
    mask
}

fn barracks_mask(kills: &[BarracksKill], team: u32) -> u32 {
    let mut mask = (1u32 << 6) - 1;
    for kill in kills.iter().filter(|k| k.team == team) {
        let Some(lane) = kill
            .barracks_name
            .rsplit_once("_rax_")
            .and_then(|(_, lane)| lane_index(lane))
        else {
            continue;
        };
        let bit = if kill.barracks_name.contains("_melee_rax") {
            lane * 2
        } else if kill.barracks_name.contains("_range_rax") {
            lane * 2 + 1
        } else {
            continue;
        };
        mask &= !(1 << bit);
    }
    mask
}

// ---------------------------------------------------------------------------
// Neutral camp killers & stack crediting
// ---------------------------------------------------------------------------

/// Neutral creep with resolved killer (`gem.extractors.neutral_camps.NeutralCreep`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssembledNeutralCreep {
    pub camp_id: Option<i64>,
    pub spawned_tick: u32,
    pub died_tick: Option<u32>,
    pub killer_name: Option<String>,
    pub killer_player_id: Option<usize>,
}

/// Credited neutral camp stack (`gem.extractors.neutral_camps.CampStack`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssembledCampStack {
    pub tick: u32,
    pub camp_id: Option<i64>,
    pub camp_type: Option<&'static str>,
    pub creeps_before: usize,
    pub waves_alive: usize,
    pub player_id: Option<usize>,
    pub player_exact: bool,
}

pub(crate) fn resolve_neutral_creeps(
    creeps: Vec<NeutralCreep>,
    entries: &[CombatLogEntry],
    names: &CombatHeroNames,
) -> Vec<AssembledNeutralCreep> {
    type NeutralDeath = (Arc<str>, Option<usize>);
    let mut deaths: HashMap<u32, Vec<NeutralDeath>> = HashMap::new();
    for entry in entries {
        if entry.log_type == CombatLogType::Death
            && entry.target_name.starts_with("npc_dota_neutral_")
        {
            deaths.entry(entry.tick).or_default().push((
                Arc::clone(&entry.attacker_name),
                names.resolve_kill_pid(&entry.damage_source_name, &entry.attacker_name),
            ));
        }
    }

    let mut dying: HashMap<u32, usize> = HashMap::new();
    for creep in &creeps {
        if let Some(dt) = creep.died_tick {
            *dying.entry(dt).or_insert(0) += 1;
        }
    }

    creeps
        .into_iter()
        .map(|creep| {
            let mut killer_name = None;
            let mut killer_player_id = None;
            if let Some(dt) = creep.died_tick {
                if let Some(on_tick) = deaths.get(&dt) {
                    let count = dying.get(&dt).copied().unwrap_or(0);
                    if on_tick.len() >= count && !on_tick.is_empty() {
                        let first = &on_tick[0];
                        if on_tick.iter().all(|item| item == first) {
                            killer_name = Some(first.0.to_string());
                            killer_player_id = first.1;
                        }
                    }
                }
            }
            AssembledNeutralCreep {
                camp_id: creep.camp_id,
                spawned_tick: creep.spawned_tick,
                died_tick: creep.died_tick,
                killer_name,
                killer_player_id,
            }
        })
        .collect()
}

fn distance_before(samples: &[(u32, f64, f64)], centre: (f64, f64), tick: u32) -> Option<f64> {
    let start = i64::from(tick) - STACKER_WINDOW_START_TICKS;
    let end = i64::from(tick) - STACKER_WINDOW_END_TICKS;
    let lo = samples.partition_point(|&(t, _, _)| i64::from(t) < start);
    let hi = samples.partition_point(|&(t, _, _)| i64::from(t) <= end);
    let mut best: Option<f64> = None;
    for &(_, x, y) in &samples[lo..hi] {
        let d = (x - centre.0).hypot(y - centre.1);
        if best.is_none_or(|b| d < b) {
            best = Some(d);
        }
    }
    best
}

pub(crate) fn credit_camp_stacks(
    candidates: Vec<CampStack>,
    credits: &[StackCredit],
    team_slots: &HashMap<(u8, usize), usize>,
    positions: &[&[(u32, f64, f64)]; 10],
    camp_centres: &[(i64, f64, f64)],
) -> Vec<AssembledCampStack> {
    let centres: HashMap<i64, (f64, f64)> = camp_centres
        .iter()
        .map(|&(id, x, y)| (id, (x, y)))
        .collect();

    let mut quota_by_tick: HashMap<u32, BTreeMap<usize, i128>> = HashMap::new();
    for credit in credits {
        if let Some(&pid) = team_slots.get(&(credit.team, credit.team_slot)) {
            *quota_by_tick
                .entry(credit.tick)
                .or_default()
                .entry(pid)
                .or_insert(0) += credit.camps;
        }
    }

    let mut by_tick: BTreeMap<u32, Vec<AssembledCampStack>> = BTreeMap::new();
    for stack in candidates {
        by_tick
            .entry(stack.tick)
            .or_default()
            .push(AssembledCampStack {
                tick: stack.tick,
                camp_id: stack.camp_id,
                camp_type: stack.camp_type,
                creeps_before: stack.creeps_before,
                waves_alive: stack.waves_alive,
                player_id: None,
                player_exact: false,
            });
    }

    let mut credited = Vec::new();
    for (tick, mut on_tick) in by_tick {
        let empty = BTreeMap::new();
        let quota = quota_by_tick.get(&tick).unwrap_or(&empty);
        assign_tick_stacks(&mut on_tick, quota, positions, &centres, tick);
        let quota_total: i128 = quota.values().sum();
        if (on_tick.len() as i128) > quota_total {
            on_tick.retain(|s| s.player_id.is_some());
        }
        credited.extend(on_tick);
    }
    credited
}

fn assign_tick_stacks(
    stacks: &mut [AssembledCampStack],
    quota: &BTreeMap<usize, i128>,
    positions: &[&[(u32, f64, f64)]; 10],
    centres: &HashMap<i64, (f64, f64)>,
    tick: u32,
) {
    if quota.len() == 1 {
        let (&player_id, &camps) = quota.iter().next().unwrap();
        if camps == stacks.len() as i128 {
            for stack in stacks.iter_mut() {
                stack.player_id = Some(player_id);
                stack.player_exact = true;
            }
            return;
        }
    }

    let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
    for (index, stack) in stacks.iter().enumerate() {
        let Some(centre) = stack.camp_id.and_then(|id| centres.get(&id).copied()) else {
            continue;
        };
        for &player_id in quota.keys() {
            let samples = if player_id < 10 {
                positions[player_id]
            } else {
                &[]
            };
            if let Some(dist) = distance_before(samples, centre, tick) {
                if dist <= STACKER_MAX_DISTANCE {
                    pairs.push((dist, player_id, index));
                }
            }
        }
    }
    pairs.sort_by(|a, b| {
        a.0.total_cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });

    let mut left = quota.clone();
    for (_, player_id, index) in pairs {
        if stacks[index].player_id.is_none() {
            if let Some(rem) = left.get_mut(&player_id) {
                if *rem > 0 {
                    stacks[index].player_id = Some(player_id);
                    *rem -= 1;
                }
            }
        }
    }
}
