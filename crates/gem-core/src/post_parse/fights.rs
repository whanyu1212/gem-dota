//! Fight detection (`detect_fights`) and OpenDota teamfight projection
//! (`detect_opendota_teamfights`).
//!
//! Mirrors `src/gem/extractors/fights.py`, using a sweep-line cursor over active
//! fight windows in `detect_fights` Pass 2 and binary search over monotonic
//! per-player snapshots.

use std::collections::HashMap;

use crate::collectors::{IntervalSample, od_cell_index};
use crate::state::combat_log::{CombatLogEntry, CombatLogType};
use crate::state::game_clock::GameClock;

use super::combat::{inc_map, opendota_translate};

const TICKS_PER_SECOND: f64 = 30.0;
const FIGHT_WINDOW_S: f64 = 15.0;
const TEAMFIGHT_COOLDOWN_S: i64 = 15;
const FIGHT_RADIUS: f64 = 3000.0;

const WK_HERO: &str = "npc_dota_hero_skeleton_king";
const WK_REINCARNATION_MODIFIER: &str = "modifier_skeleton_king_reincarnation";
const WK_MODIFIER_WINDOW_S: i64 = 3;
const WK_REVIVE_MAX_S: i64 = 4;
const AEGIS_EXPIRY_S: i64 = 300;

/// Compact per-player snapshot fields needed by fight detection.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FightSnapshot {
    pub(crate) tick: u32,
    pub(crate) x: Option<f64>,
    pub(crate) y: Option<f64>,
    pub(crate) total_earned_xp: i64,
}

/// Per-player snapshot index with monotonic fast path and exact tie-breaking.
pub(crate) struct SnapshotLookup {
    snapshots: Vec<FightSnapshot>,
    monotonic: bool,
}

impl SnapshotLookup {
    pub(crate) fn new(snapshots: Vec<FightSnapshot>) -> Self {
        let monotonic = snapshots.windows(2).all(|w| w[0].tick <= w[1].tick);
        Self {
            snapshots,
            monotonic,
        }
    }

    pub(crate) fn nearest(&self, tick: u32) -> Option<FightSnapshot> {
        if self.snapshots.is_empty() {
            return None;
        }
        let tick_i = i64::from(tick);
        if !self.monotonic {
            let mut best = self.snapshots[0];
            let mut best_dist = (i64::from(best.tick) - tick_i).abs();
            for &snap in &self.snapshots[1..] {
                let d = (i64::from(snap.tick) - tick_i).abs();
                if d < best_dist {
                    best_dist = d;
                    best = snap;
                }
            }
            return Some(best);
        }

        let right = self.snapshots.partition_point(|s| s.tick < tick);
        if right == 0 {
            return Some(self.snapshots[0]);
        }
        if right == self.snapshots.len()
            || tick_i - i64::from(self.snapshots[right - 1].tick)
                <= i64::from(self.snapshots[right].tick) - tick_i
        {
            let target_tick = self.snapshots[right - 1].tick;
            let first = self.snapshots[..right].partition_point(|s| s.tick < target_tick);
            return Some(self.snapshots[first]);
        }
        Some(self.snapshots[right])
    }

    fn nearest_pos(&self, tick: u32) -> Option<(f64, f64)> {
        let snap = self.nearest(tick)?;
        Some((snap.x?, snap.y?))
    }

    fn nearest_xp(&self, tick: u32) -> Option<i64> {
        Some(self.nearest(tick)?.total_earned_xp)
    }
}

/// Per-player stats accumulated within one fight window (`gem.extractors.fights.FightPlayer`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AssembledFightPlayer {
    pub player_id: usize,
    pub deaths: i64,
    pub buybacks: i64,
    pub damage_dealt: i64,
    pub damage_taken: i64,
    pub healing: i64,
    pub gold_delta: i64,
    pub xp_delta: i64,
    pub ability_uses: HashMap<String, i64>,
    pub item_uses: HashMap<String, i64>,
}

/// A detected fight window (`gem.extractors.fights.Fight`).
#[derive(Debug, Clone, PartialEq)]
pub struct AssembledFight {
    pub start_tick: u32,
    pub end_tick: u32,
    pub last_death_tick: u32,
    pub deaths: i64,
    pub first_death_tick: u32,
    pub radiant_kills: i64,
    pub dire_kills: i64,
    pub winner: &'static str,
    pub centroid_x: Option<f64>,
    pub centroid_y: Option<f64>,
    pub centroid_n: i64,
    pub players: [AssembledFightPlayer; 10],
}

/// OpenDota-compatible per-player teamfight row (`OpenDotaTeamfightPlayer`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AssembledOpenDotaTeamfightPlayer {
    pub deaths_pos: HashMap<String, HashMap<String, i64>>,
    pub ability_uses: HashMap<String, i64>,
    pub item_uses: HashMap<String, i64>,
    pub killed: HashMap<String, i64>,
    pub deaths: i64,
    pub buybacks: i64,
    pub damage: i64,
    pub healing: i64,
    pub gold_delta: i64,
    pub xp_delta: i64,
    pub xp_start: Option<i64>,
    pub xp_end: Option<i64>,
}

/// OpenDota-compatible temporal teamfight window (`OpenDotaTeamfight`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssembledOpenDotaTeamfight {
    pub start: i64,
    pub end: i64,
    pub last_death: i64,
    pub deaths: i64,
    pub players: [AssembledOpenDotaTeamfightPlayer; 10],
}

fn new_fight_players() -> [AssembledFightPlayer; 10] {
    std::array::from_fn(|player_id| AssembledFightPlayer {
        player_id,
        ..AssembledFightPlayer::default()
    })
}

fn near_fight(
    slot: usize,
    tick: u32,
    fight: &AssembledFight,
    snapshots: &[SnapshotLookup; 10],
    radius: f64,
) -> bool {
    let (Some(cx), Some(cy)) = (fight.centroid_x, fight.centroid_y) else {
        return true;
    };
    let snaps = &snapshots[slot];
    if snaps.snapshots.is_empty() {
        return true;
    }
    let Some((px, py)) = snaps.nearest_pos(tick) else {
        return true;
    };
    (px - cx).hypot(py - cy) <= radius
}

/// Detect fights from a match combat log with spatial clustering (default
/// `window_s=15`, `radius=3000.0`).
pub(crate) fn detect_fights(
    combat_log: &[CombatLogEntry],
    hero_to_slot: &HashMap<String, usize>,
    snapshots: &[SnapshotLookup; 10],
    slot_to_team: &HashMap<usize, i64>,
) -> Vec<AssembledFight> {
    let mut entries: Vec<usize> = (0..combat_log.len()).collect();
    entries.sort_by_key(|&idx| combat_log[idx].tick);

    let cooldown_ticks = (FIGHT_WINDOW_S * TICKS_PER_SECOND).round_ties_even() as u32;
    let has_any_snapshots = snapshots.iter().any(|s| !s.snapshots.is_empty());

    // Pass 1: detect fight windows from hero deaths.
    let mut active: Vec<usize> = Vec::new();
    let mut closed_order: Vec<usize> = Vec::new();
    let mut all_fights: Vec<AssembledFight> = Vec::new();
    let mut death_fight: HashMap<usize, usize> = HashMap::new();

    for &entry_idx in &entries {
        let entry = &combat_log[entry_idx];
        if entry.log_type != CombatLogType::Death {
            continue;
        }
        if !entry.target_is_hero
            || entry.target_is_illusion
            || entry.will_reincarnate
            || (!entry.target_name.is_empty() && !entry.target_name.starts_with("npc_dota_hero_"))
        {
            continue;
        }

        // Expire active fights whose cooldown elapsed before this death.
        active.retain(|&fid| {
            let f = &mut all_fights[fid];
            if entry.tick.saturating_sub(f.last_death_tick) >= cooldown_ticks {
                f.end_tick = f.last_death_tick.saturating_add(cooldown_ticks);
                closed_order.push(fid);
                false
            } else {
                true
            }
        });

        let death_pos = if has_any_snapshots {
            hero_to_slot
                .get(entry.target_name.as_ref())
                .and_then(|&slot| snapshots[slot].nearest_pos(entry.tick))
        } else {
            None
        };

        let mut target_fid: Option<usize> = None;
        if !active.is_empty() {
            if let Some((dx, dy)) = death_pos {
                let mut best_dist = f64::INFINITY;
                for &fid in &active {
                    let f = &all_fights[fid];
                    if let (Some(cx), Some(cy)) = (f.centroid_x, f.centroid_y) {
                        let d = (dx - cx).hypot(dy - cy);
                        if d <= FIGHT_RADIUS && d < best_dist {
                            best_dist = d;
                            target_fid = Some(fid);
                        }
                    }
                }
            } else {
                let mut best_tick = 0u32;
                let mut found = false;
                for &fid in &active {
                    let lt = all_fights[fid].last_death_tick;
                    if !found || lt > best_tick {
                        best_tick = lt;
                        target_fid = Some(fid);
                        found = true;
                    }
                }
            }
        }

        let fid = match target_fid {
            Some(fid) => fid,
            None => {
                let fid = all_fights.len();
                all_fights.push(AssembledFight {
                    start_tick: entry.tick.saturating_sub(cooldown_ticks),
                    end_tick: 0,
                    last_death_tick: entry.tick,
                    deaths: 0,
                    first_death_tick: entry.tick,
                    radiant_kills: 0,
                    dire_kills: 0,
                    winner: "unknown",
                    centroid_x: None,
                    centroid_y: None,
                    centroid_n: 0,
                    players: new_fight_players(),
                });
                active.push(fid);
                fid
            }
        };

        let f = &mut all_fights[fid];
        f.last_death_tick = entry.tick;
        f.deaths += 1;
        death_fight.insert(entry_idx, fid);

        if let Some((px, py)) = death_pos {
            f.centroid_n += 1;
            match (f.centroid_x, f.centroid_y) {
                (Some(cx), Some(cy)) => {
                    let n = f.centroid_n as f64;
                    f.centroid_x = Some(cx + (px - cx) / n);
                    f.centroid_y = Some(cy + (py - cy) / n);
                }
                _ => {
                    f.centroid_x = Some(px);
                    f.centroid_y = Some(py);
                }
            }
        }
    }

    for &fid in &active {
        let f = &mut all_fights[fid];
        f.end_tick = f.last_death_tick.saturating_add(cooldown_ticks);
        closed_order.push(fid);
    }

    if all_fights.is_empty() {
        return Vec::new();
    }

    // Sort fights stably by start_tick from close order (matching Python's
    // `sorted(closed, key=lambda f: f.start_tick)`), and build old_fid -> sorted_idx remap.
    closed_order.sort_by_key(|&fid| all_fights[fid].start_tick);
    let mut old_to_new = vec![0usize; all_fights.len()];
    for (new_idx, &old_fid) in closed_order.iter().enumerate() {
        old_to_new[old_fid] = new_idx;
    }
    let mut indexed_fights: Vec<Option<AssembledFight>> =
        all_fights.into_iter().map(Some).collect();
    let mut fights: Vec<AssembledFight> = closed_order
        .into_iter()
        .map(|old_fid| indexed_fights[old_fid].take().unwrap())
        .collect();

    // Pass 2: populate per-player stats with a sweep-line over active fights.
    let mut next_fight = 0usize;
    let mut active_fights: Vec<usize> = Vec::new();

    for &entry_idx in &entries {
        let entry = &combat_log[entry_idx];
        while next_fight < fights.len() && fights[next_fight].start_tick <= entry.tick {
            active_fights.push(next_fight);
            next_fight += 1;
        }
        active_fights.retain(|&fi| fights[fi].end_tick >= entry.tick);

        if entry.log_type == CombatLogType::Death {
            let Some(&old_fid) = death_fight.get(&entry_idx) else {
                continue;
            };
            let Some(&tgt_slot) = hero_to_slot.get(entry.target_name.as_ref()) else {
                continue;
            };
            if tgt_slot >= 10 {
                continue;
            }
            let fight = &mut fights[old_to_new[old_fid]];
            fight.players[tgt_slot].deaths += 1;
            if !slot_to_team.is_empty() {
                match slot_to_team.get(&tgt_slot).copied().unwrap_or(0) {
                    2 => fight.dire_kills += 1,
                    3 => fight.radiant_kills += 1,
                    _ => {}
                }
            }
            continue;
        }

        if entry.log_type == CombatLogType::Buyback {
            if let Ok(bslot) = usize::try_from(entry.value) {
                if bslot < 10 {
                    if let Some(&fi) = active_fights.first() {
                        fights[fi].players[bslot].buybacks += 1;
                    }
                }
            }
            continue;
        }

        if active_fights.is_empty() {
            continue;
        }

        let atk_slot = hero_to_slot
            .get(entry.attacker_name.as_ref())
            .copied()
            .filter(|&s| s < 10);
        let tgt_slot = hero_to_slot
            .get(entry.target_name.as_ref())
            .copied()
            .filter(|&s| s < 10);
        let val = i64::from(entry.value);

        for &fi in &active_fights {
            let fight = &mut fights[fi];
            match entry.log_type {
                CombatLogType::Damage => {
                    if entry.target_is_hero && !entry.target_is_illusion && entry.attacker_is_hero {
                        if let Some(slot) = atk_slot {
                            if near_fight(slot, entry.tick, fight, snapshots, FIGHT_RADIUS) {
                                fight.players[slot].damage_dealt += val;
                            }
                        }
                        if let Some(slot) = tgt_slot {
                            if near_fight(slot, entry.tick, fight, snapshots, FIGHT_RADIUS) {
                                fight.players[slot].damage_taken += val;
                            }
                        }
                    }
                }
                CombatLogType::Heal => {
                    if entry.target_is_hero
                        && !entry.target_is_illusion
                        && entry.attacker_is_hero
                        && entry.attacker_name.as_ref() != entry.target_name.as_ref()
                    {
                        if let Some(slot) = atk_slot {
                            if near_fight(slot, entry.tick, fight, snapshots, FIGHT_RADIUS) {
                                fight.players[slot].healing += val;
                            }
                        }
                    }
                }
                CombatLogType::Gold => {
                    if let Some(slot) = tgt_slot {
                        if near_fight(slot, entry.tick, fight, snapshots, FIGHT_RADIUS) {
                            fight.players[slot].gold_delta += val;
                        }
                    }
                }
                CombatLogType::Ability | CombatLogType::Item
                    if entry.attacker_is_hero
                        && !entry.attacker_is_illusion
                        && !entry.inflictor_name.is_empty() =>
                {
                    if let Some(slot) = atk_slot {
                        if near_fight(slot, entry.tick, fight, snapshots, FIGHT_RADIUS) {
                            let uses = if entry.log_type == CombatLogType::Ability {
                                &mut fight.players[slot].ability_uses
                            } else {
                                &mut fight.players[slot].item_uses
                            };
                            inc_map(uses, &entry.inflictor_name, 1);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    // Pass 3: XP deltas from snapshots.
    if has_any_snapshots {
        for fight in &mut fights {
            for (pid, snaps) in snapshots.iter().enumerate() {
                if snaps.snapshots.is_empty() {
                    continue;
                }
                if let (Some(xp_start), Some(xp_end)) = (
                    snaps.nearest_xp(fight.start_tick),
                    snaps.nearest_xp(fight.end_tick),
                ) {
                    fight.players[pid].xp_delta = (xp_end - xp_start).max(0);
                }
            }
        }
    }

    // Pass 4: compute winner from kill counts.
    if !slot_to_team.is_empty() {
        for fight in &mut fights {
            fight.winner = if fight.radiant_kills > fight.dire_kills {
                "radiant"
            } else if fight.dire_kills > fight.radiant_kills {
                "dire"
            } else {
                "draw"
            };
        }
    }

    fights
}

// ---------------------------------------------------------------------------
// OpenDota teamfights (interval-backed)
// ---------------------------------------------------------------------------

fn combat_time_s(entry: &CombatLogEntry, clock: &GameClock) -> Option<i64> {
    if let Some(gt) = entry.game_time_s {
        return Some(gt);
    }
    clock.game_seconds_at(i64::from(entry.tick)).ok().flatten()
}

fn is_suicide(entry: &CombatLogEntry) -> bool {
    entry.attacker_name.as_ref() == entry.target_name.as_ref() && !entry.attacker_is_illusion
}

struct OpenDotaReincarnations {
    wk_slot: Option<usize>,
    aegis_pickups: HashMap<usize, Vec<i64>>,
    wk_modifier_times: HashMap<usize, Vec<i64>>,
    dead_windows: HashMap<usize, Vec<(i64, i64)>>,
    buyback_times: HashMap<usize, Vec<i64>>,
}

impl OpenDotaReincarnations {
    fn collect(
        combat_log: &[CombatLogEntry],
        hero_to_slot: &HashMap<String, usize>,
        clock: &GameClock,
        aegis_pickups_s: &[(i64, usize)],
        interval_samples: &[IntervalSample],
    ) -> Self {
        let mut found = Self {
            wk_slot: hero_to_slot.get(WK_HERO).copied(),
            aegis_pickups: HashMap::new(),
            wk_modifier_times: HashMap::new(),
            dead_windows: HashMap::new(),
            buyback_times: HashMap::new(),
        };

        let mut sorted_pickups: Vec<(i64, usize)> = aegis_pickups_s.to_vec();
        sorted_pickups.sort_unstable();
        for (picked_at, holder) in sorted_pickups {
            found
                .aegis_pickups
                .entry(holder)
                .or_default()
                .push(picked_at);
        }

        for entry in combat_log {
            let Some(time_s) = combat_time_s(entry, clock) else {
                continue;
            };
            if entry.log_type == CombatLogType::ModifierAdd
                && entry.inflictor_name.as_ref() == WK_REINCARNATION_MODIFIER
            {
                if let Some(&slot) = hero_to_slot.get(entry.target_name.as_ref()) {
                    found
                        .wk_modifier_times
                        .entry(slot)
                        .or_default()
                        .push(time_s);
                }
            } else if entry.log_type == CombatLogType::Buyback {
                if let Ok(slot) = usize::try_from(entry.value) {
                    found.buyback_times.entry(slot).or_default().push(time_s);
                }
            }
        }

        let mut sample_order: Vec<usize> = (0..interval_samples.len()).collect();
        sample_order.sort_by_key(|&idx| interval_samples[idx].tick);

        let mut last_state: HashMap<usize, i64> = HashMap::new();
        let mut dead_since: HashMap<usize, i64> = HashMap::new();
        for idx in sample_order {
            let sample = &interval_samples[idx];
            let Some(life_state) = sample.life_state else {
                continue;
            };
            let slot = sample.player_id;
            let previous = last_state.get(&slot).copied();
            let prev_nonzero = previous.is_some_and(|p| p != 0);
            if !prev_nonzero && life_state != 0 {
                dead_since.insert(slot, sample.game_time_s);
            } else if prev_nonzero && life_state == 0 {
                if let Some(start) = dead_since.remove(&slot) {
                    found
                        .dead_windows
                        .entry(slot)
                        .or_default()
                        .push((start, sample.game_time_s));
                }
            }
            last_state.insert(slot, life_state);
        }

        found
    }

    fn consume(&mut self, slot: Option<usize>, time_s: i64) -> bool {
        let Some(slot) = slot else {
            return false;
        };
        if let Some(times) = self.wk_modifier_times.get(&slot) {
            if times
                .iter()
                .any(|&r| r.abs_diff(time_s) <= WK_MODIFIER_WINDOW_S as u64)
            {
                return true;
            }
        }
        if Some(slot) == self.wk_slot {
            let buybacks = self
                .buyback_times
                .get(&slot)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            if let Some(windows) = self.dead_windows.get(&slot) {
                for &(dead_from, alive_at) in windows {
                    if (time_s.saturating_sub(1)..=time_s.saturating_add(3)).contains(&dead_from)
                        && alive_at.saturating_sub(dead_from) <= WK_REVIVE_MAX_S
                        && !buybacks
                            .iter()
                            .any(|&b| (dead_from..=alive_at).contains(&b))
                    {
                        return true;
                    }
                }
            }
        }
        if let Some(pickups) = self.aegis_pickups.get_mut(&slot) {
            if let Some(pos) = pickups.iter().position(|&picked_at| {
                (picked_at..=picked_at.saturating_add(AEGIS_EXPIRY_S)).contains(&time_s)
            }) {
                pickups.remove(pos);
                return true;
            }
        }
        false
    }
}

fn opendota_killed_deaths(
    combat_log: &[CombatLogEntry],
    hero_to_slot: &HashMap<String, usize>,
    clock: &GameClock,
    aegis_pickups_s: &[(i64, usize)],
    interval_samples: &[IntervalSample],
) -> Vec<(usize, i64)> {
    let mut reincarnations = OpenDotaReincarnations::collect(
        combat_log,
        hero_to_slot,
        clock,
        aegis_pickups_s,
        interval_samples,
    );
    let mut order: Vec<usize> = (0..combat_log.len()).collect();
    order.sort_by_key(|&idx| combat_log[idx].tick);

    let mut deaths = Vec::new();
    for entry_idx in order {
        let entry = &combat_log[entry_idx];
        if entry.log_type != CombatLogType::Death {
            continue;
        }
        let Some(time_s) = combat_time_s(entry, clock) else {
            continue;
        };
        let key_slot = if entry.target_is_illusion {
            None
        } else {
            hero_to_slot.get(entry.target_name.as_ref()).copied()
        };
        if reincarnations.consume(key_slot, time_s) {
            continue;
        }
        if entry.target_is_illusion || is_suicide(entry) {
            continue;
        }
        if entry.target_is_hero {
            deaths.push((entry_idx, time_s));
        }
    }
    deaths
}

fn source_slot(entry: &CombatLogEntry, hero_to_slot: &HashMap<String, usize>) -> Option<usize> {
    let source_name = if !entry.damage_source_name.is_empty() {
        entry.damage_source_name.as_ref()
    } else {
        entry.attacker_name.as_ref()
    };
    if source_name.is_empty() {
        return None;
    }
    hero_to_slot.get(source_name).copied().filter(|&s| s < 10)
}

fn populate_interval_death(
    fight: &mut AssembledOpenDotaTeamfight,
    entry: &CombatLogEntry,
    time_s: i64,
    hero_to_slot: &HashMap<String, usize>,
    state: &HashMap<i64, HashMap<usize, &IntervalSample>>,
) {
    if let Some(&killer_slot) = hero_to_slot.get(entry.damage_source_name.as_ref()) {
        if killer_slot < 10 {
            inc_map(
                &mut fight.players[killer_slot].killed,
                &entry.target_name,
                1,
            );
        }
    }

    let Some(&victim_slot) = hero_to_slot.get(entry.target_name.as_ref()) else {
        return;
    };
    if victim_slot >= 10 {
        return;
    }
    let Some(sample) = state.get(&time_s).and_then(|m| m.get(&victim_slot)) else {
        return;
    };
    let (Some(sx), Some(sy)) = (sample.x, sample.y) else {
        return;
    };
    let victim = &mut fight.players[victim_slot];
    let x = od_cell_index(sx, true).to_string();
    let y = od_cell_index(sy, true).to_string();
    *victim
        .deaths_pos
        .entry(x)
        .or_default()
        .entry(y)
        .or_insert(0) += 1;
    victim.deaths += 1;
}

fn populate_opendota_teamfight_event(
    fight: &mut AssembledOpenDotaTeamfight,
    entry: &CombatLogEntry,
    hero_to_slot: &HashMap<String, usize>,
) {
    if entry.log_type == CombatLogType::Buyback {
        if let Ok(bslot) = usize::try_from(entry.value) {
            if bslot < 10 {
                fight.players[bslot].buybacks += 1;
            }
        }
        return;
    }

    let s_slot = source_slot(entry, hero_to_slot);
    let t_slot = hero_to_slot
        .get(entry.target_name.as_ref())
        .copied()
        .filter(|&s| s < 10);
    let val = i64::from(entry.value);

    match entry.log_type {
        CombatLogType::Damage => {
            if entry.target_is_hero && !entry.target_is_illusion {
                if let Some(slot) = s_slot {
                    fight.players[slot].damage += val;
                }
            }
        }
        CombatLogType::Heal => {
            if entry.target_is_hero && !entry.target_is_illusion {
                if let Some(slot) = s_slot {
                    fight.players[slot].healing += val;
                }
            }
        }
        CombatLogType::Gold => {
            if let Some(slot) = t_slot {
                fight.players[slot].gold_delta += val;
            }
        }
        CombatLogType::Xp => {
            if let Some(slot) = t_slot {
                fight.players[slot].xp_delta += val;
            }
        }
        CombatLogType::Ability => {
            if let Some(slot) = s_slot {
                if !entry.inflictor_name.is_empty() {
                    if let Some(key) = opendota_translate(&entry.inflictor_name) {
                        inc_map(&mut fight.players[slot].ability_uses, key, 1);
                    }
                }
            }
        }
        CombatLogType::Item => {
            if let Some(slot) = s_slot {
                if !entry.inflictor_name.is_empty() {
                    if let Some(key) = opendota_translate(&entry.inflictor_name) {
                        inc_map(&mut fight.players[slot].item_uses, key, 1);
                    }
                }
            }
        }
        _ => {}
    }
}

/// Build OpenDota's teamfights from interval reads, matching
/// `fights._opendota_teamfights_from_intervals`.
pub(crate) fn detect_opendota_teamfights_from_intervals(
    combat_log: &[CombatLogEntry],
    hero_to_slot: &HashMap<String, usize>,
    clock: &GameClock,
    interval_samples: &[IntervalSample],
    aegis_pickups_s: &[(i64, usize)],
) -> Vec<AssembledOpenDotaTeamfight> {
    let deaths = opendota_killed_deaths(
        combat_log,
        hero_to_slot,
        clock,
        aegis_pickups_s,
        interval_samples,
    );

    let mut state: HashMap<i64, HashMap<usize, &IntervalSample>> = HashMap::new();
    let mut interval_ticks: HashMap<i64, u32> = HashMap::new();
    for sample in interval_samples {
        state
            .entry(sample.game_time_s)
            .or_default()
            .insert(sample.player_id, sample);
        interval_ticks
            .entry(sample.game_time_s)
            .or_insert(sample.tick);
    }

    let mut stream: Vec<(u32, u8, i64)> = Vec::with_capacity(interval_ticks.len() + deaths.len());
    for (time_s, tick) in interval_ticks {
        stream.push((tick, 0, time_s));
    }
    for (death_idx, &(entry_idx, _)) in deaths.iter().enumerate() {
        stream.push((combat_log[entry_idx].tick, 1, death_idx as i64));
    }
    stream.sort_unstable();

    let mut fights: Vec<AssembledOpenDotaTeamfight> = Vec::new();
    let mut current: Option<AssembledOpenDotaTeamfight> = None;

    for (_, kind, value) in stream {
        if kind == 1 {
            let death_s = deaths[value as usize].1;
            let f = current.get_or_insert_with(|| AssembledOpenDotaTeamfight {
                start: death_s.saturating_sub(TEAMFIGHT_COOLDOWN_S),
                end: 0,
                last_death: death_s,
                deaths: 0,
                players: std::array::from_fn(|_| AssembledOpenDotaTeamfightPlayer::default()),
            });
            f.last_death = death_s;
            f.deaths += 1;
        } else if let Some(mut f) = current.take() {
            if value.saturating_sub(f.last_death) >= TEAMFIGHT_COOLDOWN_S {
                f.end = value;
                if f.deaths >= 3 {
                    fights.push(f);
                }
            } else {
                current = Some(f);
            }
        }
    }

    if fights.is_empty() {
        return Vec::new();
    }

    for fight in &mut fights {
        let at_start = state.get(&fight.start);
        let at_end = state.get(&fight.end);
        if let (Some(at_start), Some(at_end)) = (at_start, at_end) {
            for (player_id, player) in fight.players.iter_mut().enumerate() {
                if let (Some(s0), Some(s1)) = (at_start.get(&player_id), at_end.get(&player_id)) {
                    player.xp_start = s0.total_earned_xp;
                    player.xp_end = s1.total_earned_xp;
                }
            }
        }
    }

    let mut counted = vec![false; combat_log.len()];
    for &(entry_idx, _) in &deaths {
        counted[entry_idx] = true;
    }

    for (entry_idx, entry) in combat_log.iter().enumerate() {
        let Some(event_time_s) = combat_time_s(entry, clock) else {
            continue;
        };
        for fight in &mut fights {
            if event_time_s < fight.start || event_time_s > fight.end {
                continue;
            }
            if entry.log_type == CombatLogType::Death {
                if counted[entry_idx] {
                    populate_interval_death(fight, entry, event_time_s, hero_to_slot, &state);
                }
            } else {
                populate_opendota_teamfight_event(fight, entry, hero_to_slot);
            }
        }
    }

    fights
}
