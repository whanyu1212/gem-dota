//! Combat-log interleaving, pre-horn time backfill, rune retiming, per-player
//! aggregation, kill categorization, non-hero kill crediting, and assist pairing.
//!
//! Mirrors `src/gem/combat/aggregator.py`, `src/gem/results/derived.py`, and
//! the combat-log passes in `src/gem/results/assembly.py`.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Arc;

use crate::collectors::{CombatNameUpdate, CounterRise, StartingItem};
use crate::proto::DotaChatMessage;
use crate::replay::ChatEvent;
use crate::state::combat_log::{CombatLogEntry, CombatLogSource, CombatLogType};
use crate::state::game_clock::GameClock;

/// Largest tick gap allowed when matching a first-blood chat event to a death.
pub(crate) const CHAT_MATCH_WINDOW_TICKS: i64 = 90;

/// Hero NPC name to logical player slot (`0..10`) lookup with lowercase fallback.
#[derive(Default)]
pub(crate) struct CombatHeroNames {
    by_name: HashMap<String, usize>,
}

impl CombatHeroNames {
    pub(crate) fn insert(&mut self, npc_name: String, player_id: usize) {
        self.by_name.insert(npc_name, player_id);
    }

    pub(crate) fn hero_to_pid(&self, npc_name: &str) -> Option<usize> {
        if let Some(&pid) = self.by_name.get(npc_name) {
            return Some(pid);
        }
        if npc_name.bytes().any(|b| b.is_ascii_uppercase()) {
            return self.by_name.get(&npc_name.to_ascii_lowercase()).copied();
        }
        None
    }

    /// Resolve the crediting player for a DEATH entry, source-first.
    pub(crate) fn resolve_kill_pid(&self, source_name: &str, attacker_name: &str) -> Option<usize> {
        if !source_name.is_empty() {
            if let Some(pid) = self.hero_to_pid(source_name) {
                return Some(pid);
            }
        }
        if !attacker_name.is_empty() {
            return self.hero_to_pid(attacker_name);
        }
        None
    }
}

/// Normalize an inflictor/item name to OpenDota's dict-key convention.
///
/// Strips `item_` and drops `dota_unknown`.
pub(crate) fn opendota_translate(name: &str) -> Option<&str> {
    if name == "dota_unknown" {
        return None;
    }
    Some(name.strip_prefix("item_").unwrap_or(name))
}

fn inflictor_key(name: &str) -> Option<&str> {
    let translated = opendota_translate(name)?;
    Some(if translated.is_empty() {
        "null"
    } else {
        translated
    })
}

fn illusion_key(name: &str, is_illusion: bool) -> String {
    if is_illusion {
        format!("illusion_{name}")
    } else {
        name.to_owned()
    }
}

fn is_unit_target(name: &str) -> bool {
    name.starts_with("npc_") || name.starts_with("dota_")
}

pub(crate) fn count_only_purchase(key: &str) -> bool {
    key.starts_with("recipe_") || key == "ward_dispenser"
}

/// Time value stored on `ParsedPlayer.max_hero_hit["time"]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MaxHeroHitTime {
    Int(i64),
    Float(f64),
    None,
}

/// Single largest hit landed on an enemy hero (`ParsedPlayer.max_hero_hit`).
#[derive(Debug, Clone, PartialEq)]
pub struct AssembledMaxHeroHit {
    pub time: MaxHeroHitTime,
    pub inflictor: Option<String>,
    pub unit: String,
    pub key: String,
    pub value: i64,
    pub(crate) entry_index: Option<usize>,
}

/// Specialty kill scalars derived from a player's `killed` map.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct KillCategories {
    pub ancient_kills: i64,
    pub neutral_kills: i64,
    pub lane_kills: i64,
    pub courier_kills: i64,
    pub observer_kills: i64,
    pub sentry_kills: i64,
    pub roshan_kills: i64,
}

/// One scoreboard-credited assist paired with its same-tick hero death.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssembledAssistLogEntry {
    pub tick: u32,
    pub victim: String,
    pub game_time_s: Option<i64>,
    pub ambiguous: bool,
}

/// Per-player mutable combat-log accumulator.
#[derive(Debug, Default)]
pub(crate) struct PlayerCombatAgg {
    pub(crate) damage: HashMap<String, i64>,
    pub(crate) damage_taken: HashMap<String, i64>,
    pub(crate) damage_by_type: HashMap<String, i64>,
    pub(crate) damage_taken_by_type: HashMap<String, i64>,
    pub(crate) damage_inflictor: HashMap<String, i64>,
    pub(crate) damage_inflictor_received: HashMap<String, i64>,
    pub(crate) damage_targets: HashMap<String, HashMap<String, i64>>,
    pub(crate) ability_targets: HashMap<String, HashMap<String, i64>>,
    pub(crate) hero_hits: HashMap<String, i64>,
    pub(crate) max_hero_hit: Option<AssembledMaxHeroHit>,
    pub(crate) healing: HashMap<String, i64>,
    pub(crate) ability_uses: HashMap<String, i64>,
    pub(crate) item_uses: HashMap<String, i64>,
    pub(crate) gold_reasons: HashMap<String, i64>,
    pub(crate) xp_reasons: HashMap<String, i64>,
    pub(crate) kills_log: Vec<usize>,
    pub(crate) multi_kills: HashMap<String, i64>,
    pub(crate) kill_streaks: HashMap<String, i64>,
    pub(crate) killed_by: HashMap<String, i64>,
    pub(crate) purchase_log: Vec<usize>,
    pub(crate) runes_log: Vec<usize>,
    pub(crate) buyback_log: Vec<usize>,
    pub(crate) stuns_dealt: f64,
    pub(crate) hero_damage: i64,
    pub(crate) tower_damage: i64,
    pub(crate) hero_healing: i64,
}

/// Per-player purchase timeline aggregates derived from `purchase_log`.
#[derive(Debug, Default)]
pub(crate) struct PurchaseAggregates {
    pub(crate) filtered_log: Vec<usize>,
    pub(crate) purchase: HashMap<String, i64>,
    pub(crate) purchase_time: HashMap<String, i64>,
    pub(crate) first_purchase_time: HashMap<String, i64>,
    pub(crate) purchase_tpscroll: i64,
    pub(crate) purchase_ward_observer: i64,
    pub(crate) purchase_ward_sentry: i64,
}

fn is_self_death(entry: &CombatLogEntry) -> bool {
    if entry.target_name.is_empty() || entry.attacker_is_illusion {
        return false;
    }
    if entry.target_is_illusion {
        entry.attacker_name.as_ref() == illusion_key(&entry.target_name, true)
    } else {
        entry.attacker_name.as_ref() == entry.target_name.as_ref()
    }
}

pub(crate) fn inc_map(map: &mut HashMap<String, i64>, key: &str, delta: i64) {
    if let Some(slot) = map.get_mut(key) {
        *slot += delta;
    } else {
        map.insert(key.to_owned(), delta);
    }
}

fn inc_nested_map(
    map: &mut HashMap<String, HashMap<String, i64>>,
    outer: &str,
    inner: &str,
    delta: i64,
) {
    if let Some(sub) = map.get_mut(outer) {
        inc_map(sub, inner, delta);
    } else {
        let mut sub = HashMap::new();
        sub.insert(inner.to_owned(), delta);
        map.insert(outer.to_owned(), sub);
    }
}

pub(crate) struct CombatAggregator {
    pub(crate) players: [PlayerCombatAgg; 10],
    pub(crate) touched: [bool; 10],
}

impl Default for CombatAggregator {
    fn default() -> Self {
        Self {
            players: std::array::from_fn(|_| PlayerCombatAgg::default()),
            touched: [false; 10],
        }
    }
}

impl CombatAggregator {
    fn agg(&mut self, pid: usize) -> &mut PlayerCombatAgg {
        self.touched[pid] = true;
        &mut self.players[pid]
    }

    pub(crate) fn push_starting_purchase(&mut self, pid: usize, entry_idx: usize) {
        if pid < 10 {
            self.agg(pid).purchase_log.push(entry_idx);
        }
    }

    pub(crate) fn on_entry(
        &mut self,
        entry: &CombatLogEntry,
        entry_idx: usize,
        names: &CombatHeroNames,
    ) {
        let attacker_pid = if entry.attacker_is_hero {
            names.hero_to_pid(&entry.attacker_name).filter(|&p| p < 10)
        } else {
            None
        };
        let source_name = entry.damage_source_name.as_ref();
        let (source_pid, source_unit): (Option<usize>, &str) = if !source_name.is_empty() {
            (
                names.hero_to_pid(source_name).filter(|&p| p < 10),
                source_name,
            )
        } else {
            (attacker_pid, entry.attacker_name.as_ref())
        };

        let mut target_pid = if entry.target_is_hero {
            names.hero_to_pid(&entry.target_name).filter(|&p| p < 10)
        } else {
            None
        };
        if target_pid.is_none()
            && !entry.target_name.is_empty()
            && matches!(
                entry.log_type,
                CombatLogType::Gold | CombatLogType::Xp | CombatLogType::Purchase
            )
        {
            target_pid = names.hero_to_pid(&entry.target_name).filter(|&p| p < 10);
        }

        if entry.stun_duration > 0.0 {
            if let Some(apid) = attacker_pid {
                self.agg(apid).stuns_dealt += f64::from(entry.stun_duration);
            }
        }

        let val = i64::from(entry.value);
        match entry.log_type {
            CombatLogType::Damage => {
                if let Some(spid) = source_pid {
                    if is_unit_target(&entry.target_name) {
                        let dmg_key = illusion_key(&entry.target_name, entry.target_is_illusion);
                        let src = self.agg(spid);
                        *src.damage.entry(dmg_key).or_insert(0) += val;
                        if !entry.damage_type.is_empty() {
                            inc_map(&mut src.damage_by_type, entry.damage_type, val);
                        }
                        if entry.target_is_hero && !entry.target_is_illusion {
                            src.hero_damage += val;
                        } else if entry.target_name.contains("_tower")
                            || entry.target_name.contains("_rax")
                            || entry.target_name.contains("_fort")
                        {
                            src.tower_damage += val;
                        }
                    }
                }
                if let Some(tpid) = target_pid {
                    if !entry.target_is_illusion {
                        let taken_key = if source_unit.is_empty() {
                            "dota_unknown"
                        } else {
                            source_unit
                        };
                        let tgt = self.agg(tpid);
                        inc_map(&mut tgt.damage_taken, taken_key, val);
                        if !entry.damage_type.is_empty() {
                            inc_map(&mut tgt.damage_taken_by_type, entry.damage_type, val);
                        }
                    }
                }
                if let Some(spid) = source_pid {
                    if entry.target_is_hero && !entry.target_is_illusion {
                        self.accumulate_inflictor_damage(
                            spid,
                            target_pid,
                            source_unit,
                            entry,
                            entry_idx,
                        );
                    }
                }
            }
            CombatLogType::Heal => {
                if let Some(spid) = source_pid {
                    if is_unit_target(&entry.target_name) {
                        let heal_key = illusion_key(&entry.target_name, entry.target_is_illusion);
                        let src = self.agg(spid);
                        *src.healing.entry(heal_key).or_insert(0) += val;
                        if entry.target_is_hero
                            && !entry.target_is_illusion
                            && entry.target_name.as_ref() != source_unit
                        {
                            src.hero_healing += val;
                        }
                    }
                }
            }
            CombatLogType::Ability => {
                if let Some(apid) = attacker_pid {
                    if !entry.inflictor_name.is_empty() {
                        let atk = self.agg(apid);
                        inc_map(&mut atk.ability_uses, &entry.inflictor_name, 1);
                        if entry.target_is_hero
                            && !entry.target_is_illusion
                            && !entry.target_name.is_empty()
                        {
                            if let (Some(ability), Some(target)) = (
                                opendota_translate(&entry.inflictor_name),
                                opendota_translate(&entry.target_name),
                            ) {
                                inc_nested_map(&mut atk.ability_targets, ability, target, 1);
                            }
                        }
                    }
                }
            }
            CombatLogType::Item => {
                if let Some(apid) = attacker_pid {
                    if !entry.inflictor_name.is_empty() {
                        inc_map(&mut self.agg(apid).item_uses, &entry.inflictor_name, 1);
                    }
                }
            }
            CombatLogType::Gold => {
                if let Some(tpid) = target_pid {
                    let key = entry.gold_reason.to_string();
                    *self.agg(tpid).gold_reasons.entry(key).or_insert(0) += val;
                }
            }
            CombatLogType::Xp => {
                if let Some(tpid) = target_pid {
                    let key = entry.xp_reason.to_string();
                    *self.agg(tpid).xp_reasons.entry(key).or_insert(0) += val;
                }
            }
            CombatLogType::Death => {
                if is_self_death(entry) || entry.will_reincarnate {
                    return;
                }
                if let Some(tpid) = target_pid {
                    if !entry.target_is_illusion {
                        let key = if source_name.is_empty() {
                            "dota_unknown"
                        } else {
                            source_name
                        };
                        inc_map(&mut self.agg(tpid).killed_by, key, 1);
                    }
                }
                if let Some(dpid) = source_pid.or(attacker_pid) {
                    self.agg(dpid).kills_log.push(entry_idx);
                }
            }
            CombatLogType::Multikill | CombatLogType::Killstreak => {
                if let Some(pid) = names.hero_to_pid(&entry.attacker_name).filter(|&p| p < 10) {
                    let key = entry.value.to_string();
                    let agg = self.agg(pid);
                    let counts = if entry.log_type == CombatLogType::Multikill {
                        &mut agg.multi_kills
                    } else {
                        &mut agg.kill_streaks
                    };
                    *counts.entry(key).or_insert(0) += 1;
                }
            }
            CombatLogType::Purchase => {
                if let Some(pid) = attacker_pid.or(target_pid) {
                    self.agg(pid).purchase_log.push(entry_idx);
                }
            }
            CombatLogType::PickupRune => {
                if let Ok(pid) = usize::try_from(entry.value) {
                    if pid < 10 {
                        self.agg(pid).runes_log.push(entry_idx);
                    }
                }
            }
            CombatLogType::Buyback
            | CombatLogType::ModifierAdd
            | CombatLogType::ModifierRemove
            | CombatLogType::NeutralCampStack
            | CombatLogType::Unknown => {}
        }
    }

    fn accumulate_inflictor_damage(
        &mut self,
        source_pid: usize,
        target_pid: Option<usize>,
        source_unit: &str,
        entry: &CombatLogEntry,
        entry_idx: usize,
    ) {
        let Some(inflictor) = inflictor_key(&entry.inflictor_name) else {
            return;
        };
        let target_key = illusion_key(&entry.target_name, entry.target_is_illusion);
        let translated_target = match opendota_translate(&entry.target_name) {
            Some(t) if !t.is_empty() => t,
            _ => entry.target_name.as_ref(),
        };
        let val = i64::from(entry.value);
        let src = self.agg(source_pid);
        inc_nested_map(&mut src.damage_targets, inflictor, translated_target, val);
        inc_map(&mut src.hero_hits, inflictor, 1);

        if target_key == source_unit {
            return;
        }
        inc_map(&mut src.damage_inflictor, inflictor, val);
        if src.max_hero_hit.as_ref().is_none_or(|h| val > h.value) {
            let time = if let Some(gt) = entry.game_time_s {
                MaxHeroHitTime::Int(gt)
            } else if let Some(ts) = entry.timestamp_s {
                MaxHeroHitTime::Float(f64::from(ts))
            } else {
                MaxHeroHitTime::None
            };
            src.max_hero_hit = Some(AssembledMaxHeroHit {
                time,
                inflictor: (inflictor != "null").then(|| inflictor.to_owned()),
                unit: source_unit.to_owned(),
                key: target_key,
                value: val,
                entry_index: Some(entry_idx),
            });
        }
        if let Some(tpid) = target_pid {
            if source_unit.contains("npc_dota_hero_") {
                inc_map(
                    &mut self.agg(tpid).damage_inflictor_received,
                    inflictor,
                    val,
                );
            }
        }
    }
}

/// Interleave synthetic starting-item purchases into the raw combat log,
/// apply `combat_name_updates` at their dispatch indices, and feed the combat
/// aggregator, smoke extractor, and vision-modifier extractor in one pass.
pub(crate) fn interleave_and_aggregate(
    raw_combat_log: Vec<CombatLogEntry>,
    starting_items: Vec<StartingItem>,
    combat_name_updates: Vec<CombatNameUpdate>,
    smoke_game_times: Vec<(usize, i64)>,
    smoke: &mut super::smoke_vision::SmokeExtractor,
    vision: &mut super::smoke_vision::VisionModifierExtractor,
) -> (Vec<CombatLogEntry>, CombatAggregator, CombatHeroNames) {
    let mut updates_by_idx: HashMap<usize, Vec<(String, usize)>> = HashMap::new();
    for u in combat_name_updates {
        updates_by_idx
            .entry(u.combat_log_index)
            .or_default()
            .push((u.npc_name, u.player_id));
    }
    let mut items_by_idx: HashMap<usize, Vec<StartingItem>> = HashMap::new();
    let starting_count = starting_items.len();
    for item in starting_items {
        items_by_idx
            .entry(item.combat_log_index)
            .or_default()
            .push(item);
    }
    let smoke_times: HashMap<usize, i64> = smoke_game_times.into_iter().collect();

    let mut names = CombatHeroNames::default();
    let mut agg = CombatAggregator::default();
    let raw_len = raw_combat_log.len();
    let mut all_entries = Vec::with_capacity(raw_len + starting_count);

    for (orig_idx, entry) in raw_combat_log.into_iter().enumerate() {
        if let Some(items) = items_by_idx.remove(&orig_idx) {
            for item in items {
                push_starting_item(&mut all_entries, &mut agg, item);
            }
        }
        if let Some(updates) = updates_by_idx.remove(&orig_idx) {
            for (hero, pid) in updates {
                names.insert(hero, pid);
            }
        }
        let out_idx = all_entries.len();
        agg.on_entry(&entry, out_idx, &names);
        let fallback_game_time = smoke_times.get(&orig_idx).copied();
        smoke.on_entry(&entry, fallback_game_time);
        vision.on_entry(&entry);
        all_entries.push(entry);
    }

    if let Some(items) = items_by_idx.remove(&raw_len) {
        for item in items {
            push_starting_item(&mut all_entries, &mut agg, item);
        }
    }
    if let Some(updates) = updates_by_idx.remove(&raw_len) {
        for (hero, pid) in updates {
            names.insert(hero, pid);
        }
    }
    (all_entries, agg, names)
}

fn push_starting_item(
    all_entries: &mut Vec<CombatLogEntry>,
    agg: &mut CombatAggregator,
    item: StartingItem,
) {
    let out_idx = all_entries.len();
    let entry = CombatLogEntry {
        tick: item.tick,
        log_type: CombatLogType::Purchase,
        target_name: Arc::from(item.npc_name),
        value_name: Arc::from(item.item_name),
        game_time_s: item.game_time_s,
        source: CombatLogSource::Unknown,
        ..CombatLogEntry::default()
    };
    all_entries.push(entry);
    if let Some(pid) = item.target_player_id {
        agg.push_starting_purchase(pid, out_idx);
    }
}

/// Round positive seconds the same way Python's `_round_positive_seconds` (`int(v + 0.5)`) does.
pub(crate) fn round_positive_seconds(value: f64) -> i64 {
    (value + 0.5).trunc() as i64
}

/// Backfill `game_time_s` on pre-horn combat-log entries from `timestamp_s`.
pub(crate) fn backfill_pre_horn_times(entries: &mut [CombatLogEntry], start_s: Option<i64>) {
    let Some(start_s) = start_s else {
        return;
    };
    for entry in entries {
        if entry.game_time_s.is_none() {
            if let Some(ts) = entry.timestamp_s {
                entry.game_time_s =
                    Some(round_positive_seconds(f64::from(ts)).saturating_sub(start_s));
            }
        }
    }
}

/// Populate per-player `buyback_log` index lists from `BUYBACK` combat-log entries.
pub(crate) fn collect_buyback_log(entries: &[CombatLogEntry], agg: &mut CombatAggregator) {
    for (idx, entry) in entries.iter().enumerate() {
        if entry.log_type == CombatLogType::Buyback {
            if let Ok(pid) = usize::try_from(entry.value) {
                if pid < 10 {
                    agg.agg(pid).buyback_log.push(idx);
                }
            }
        }
    }
}

/// Resolve `max_hero_hit["time"]` after pre-horn backfill and clock finalization.
pub(crate) fn resolve_max_hero_hit(
    hit: Option<AssembledMaxHeroHit>,
    entries: &[CombatLogEntry],
    clock: &GameClock,
) -> Option<AssembledMaxHeroHit> {
    let mut hit = hit?;
    if let Some(idx) = hit.entry_index {
        if let Some(entry) = entries.get(idx) {
            if let Some(gt) = entry.game_time_s {
                hit.time = MaxHeroHitTime::Int(gt);
            } else if let Ok(Some(resolved)) = clock.game_seconds_at(i64::from(entry.tick)) {
                hit.time = MaxHeroHitTime::Int(resolved);
            }
        }
    }
    Some(hit)
}

/// Return a combat-log entry's game-relative seconds, matching `assembly._entry_game_seconds`.
pub(crate) fn entry_game_seconds(entry: &CombatLogEntry, clock: &GameClock) -> i64 {
    if let Some(gt) = entry.game_time_s {
        return gt;
    }
    tick_game_seconds(entry.tick, clock)
}

/// Return an absolute tick's game-relative seconds, or 0 with no clock reference.
pub(crate) fn tick_game_seconds(tick: u32, clock: &GameClock) -> i64 {
    clock
        .game_seconds_at(i64::from(tick))
        .ok()
        .flatten()
        .unwrap_or(0)
}

/// Derive OpenDota purchase-timeline aggregates and filtered `purchase_log`.
pub(crate) fn build_purchase_aggregates(
    purchase_indices: &[usize],
    entries: &[CombatLogEntry],
    clock: &GameClock,
) -> PurchaseAggregates {
    let mut sorted: Vec<usize> = purchase_indices.to_vec();
    sorted.sort_by_key(|&idx| entries[idx].tick);

    let mut out = PurchaseAggregates {
        filtered_log: Vec::with_capacity(sorted.len()),
        ..PurchaseAggregates::default()
    };

    for &idx in &sorted {
        let entry = &entries[idx];
        let translated = opendota_translate(&entry.value_name);
        if !count_only_purchase(translated.unwrap_or("")) {
            out.filtered_log.push(idx);
        }
        let Some(key) = translated.filter(|k| !k.is_empty()) else {
            continue;
        };
        inc_map(&mut out.purchase, key, 1);
        if count_only_purchase(key) {
            continue;
        }
        let seconds = entry_game_seconds(entry, clock);
        if !out.first_purchase_time.contains_key(key) {
            out.first_purchase_time.insert(key.to_owned(), seconds);
        }
        inc_map(&mut out.purchase_time, key, seconds);
    }

    out.purchase_tpscroll = out.purchase.get("tpscroll").copied().unwrap_or(0);
    out.purchase_ward_observer = out.purchase.get("ward_observer").copied().unwrap_or(0);
    out.purchase_ward_sentry = out.purchase.get("ward_sentry").copied().unwrap_or(0);
    out
}

/// Count kills per target unit name from a player's `kills_log` indices.
pub(crate) fn killed_counts(
    kills_log: &[usize],
    entries: &[CombatLogEntry],
) -> HashMap<String, i64> {
    let mut counts: HashMap<String, i64> = HashMap::new();
    for &idx in kills_log {
        let entry = &entries[idx];
        if !entry.target_name.is_empty() && !entry.will_reincarnate {
            inc_map(&mut counts, &entry.target_name, 1);
        }
    }
    counts
}

/// Categorize a `killed` map into specialty kill scalars (matching `derived.categorize_kills`).
pub(crate) fn categorize_kills(
    killed: &HashMap<String, i64>,
    ancients: &HashSet<String>,
) -> KillCategories {
    let mut cat = KillCategories::default();
    for (name, &count) in killed {
        if name.starts_with("npc_dota_neutral_") {
            cat.neutral_kills += count;
            if ancients.contains(name.as_str()) {
                cat.ancient_kills += count;
            }
        } else if name.starts_with("npc_dota_creep_") {
            cat.lane_kills += count;
        } else if name == "npc_dota_courier" {
            cat.courier_kills += count;
        } else if matches!(
            name.as_str(),
            "npc_dota_observer_wards" | "npc_dota_ward_base_truesight"
        ) {
            cat.observer_kills += count;
        } else if matches!(
            name.as_str(),
            "npc_dota_sentry_wards" | "npc_dota_ward_base"
        ) {
            cat.sentry_kills += count;
        } else if matches!(
            name.as_str(),
            "npc_dota_roshan" | "npc_dota_unit_roshans_banner"
        ) {
            cat.roshan_kills += count;
        }
    }
    cat
}

/// Infer `radiant_win` from ancient `DEATH` entries in the combat log.
pub(crate) fn radiant_win_from_ancient(entries: &[CombatLogEntry]) -> Option<bool> {
    for entry in entries {
        if entry.log_type != CombatLogType::Death {
            continue;
        }
        if entry.target_name.as_ref() == "npc_dota_badguys_fort" {
            return Some(true);
        }
        if entry.target_name.as_ref() == "npc_dota_goodguys_fort" {
            return Some(false);
        }
    }
    None
}

/// Return the index of the combat-log hero death that drew first blood.
pub(crate) fn first_blood_death_index(
    entries: &[CombatLogEntry],
    chat_events: &[ChatEvent],
) -> Option<usize> {
    let deaths: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter_map(|(idx, e)| {
            (e.log_type == CombatLogType::Death
                && e.target_is_hero
                && !e.target_is_illusion
                && !e.will_reincarnate
                && (e.target_name.is_empty() || e.target_name.starts_with("npc_dota_hero_")))
            .then_some(idx)
        })
        .collect();

    if !chat_events.is_empty() {
        let fb = chat_events
            .iter()
            .find(|e| e.message.decoded.r#type() == DotaChatMessage::ChatMessageFirstblood)?;
        let fb_tick = i64::from(fb.tick);
        let mut best: Option<(i64, usize)> = None;
        for &idx in &deaths {
            let dist = (i64::from(entries[idx].tick) - fb_tick).abs();
            if dist <= CHAT_MATCH_WINDOW_TICKS && best.is_none_or(|(b_dist, _)| dist < b_dist) {
                best = Some((dist, idx));
            }
        }
        if let Some((_, idx)) = best {
            return Some(idx);
        }
    }
    deaths.first().copied()
}

/// Set each `PICKUP_RUNE` entry's `game_time_s` to OpenDota's chat-event time.
pub(crate) fn retime_rune_pickups(
    entries: &mut [CombatLogEntry],
    chat_events: &[ChatEvent],
    start_s: i64,
) {
    let mut raw_by_key: HashMap<(u32, i32, u32), VecDeque<Option<i64>>> = HashMap::new();
    for event in chat_events {
        if event.message.decoded.r#type() == DotaChatMessage::ChatMessageRunePickup {
            let key = (
                event.tick,
                event.message.decoded.playerid_1(),
                event.message.decoded.value(),
            );
            raw_by_key
                .entry(key)
                .or_default()
                .push_back(event.tick_start_raw_s);
        }
    }
    for entry in entries {
        if entry.log_type != CombatLogType::PickupRune {
            continue;
        }
        let key = (entry.tick, entry.value, entry.rune_type.unwrap_or(0));
        if let Some(queue) = raw_by_key.get_mut(&key) {
            if let Some(raw_s) = queue.pop_front().flatten() {
                entry.game_time_s = Some(raw_s - start_s);
            }
        }
    }
}

/// Credit tower/creep-finished hero kills to the hero the scoreboard credits.
///
/// Mirrors `assembly._credit_non_hero_kills` (appends to `kills_log` only,
/// after `killed` and `killed_by` have already been built).
pub(crate) fn credit_non_hero_kills(
    kills_logs: &mut [Vec<usize>; 10],
    player_teams: &[i64; 10],
    entries: &[CombatLogEntry],
    names: &CombatHeroNames,
    kill_ticks: &[CounterRise],
    death_ticks: &[CounterRise],
) {
    if kill_ticks.is_empty() || death_ticks.is_empty() {
        return;
    }

    // Preserve per-tick insertion order of killer_pid (matching Python dict iteration).
    let mut kills_by_tick: BTreeMap<u32, Vec<(usize, i64)>> = BTreeMap::new();
    for r in kill_ticks {
        let list = kills_by_tick.entry(r.tick).or_default();
        if let Some((_, count)) = list.iter_mut().find(|(pid, _)| *pid == r.player_id) {
            *count += r.delta;
        } else {
            list.push((r.player_id, r.delta));
        }
    }

    let max_delta = entries.len().max(10_000) as i64;
    let mut deaths_by_tick: HashMap<u32, Vec<usize>> = HashMap::new();
    for r in death_ticks {
        if r.delta > 0 {
            let capped = r.delta.min(max_delta) as usize;
            let list = deaths_by_tick.entry(r.tick).or_default();
            for _ in 0..capped {
                list.push(r.player_id);
            }
        }
    }

    let shared_ticks: Vec<u32> = kills_by_tick
        .keys()
        .copied()
        .filter(|t| deaths_by_tick.contains_key(t))
        .collect();
    if shared_ticks.is_empty() {
        return;
    }
    let shared_set: HashSet<u32> = shared_ticks.iter().copied().collect();

    let mut hero_deaths_by_tick: HashMap<u32, Vec<usize>> = HashMap::new();
    for (idx, entry) in entries.iter().enumerate() {
        if shared_set.contains(&entry.tick)
            && entry.log_type == CombatLogType::Death
            && entry.target_is_hero
            && !entry.target_is_illusion
            && !entry.will_reincarnate
            && entry.target_name.starts_with("npc_dota_hero_")
        {
            hero_deaths_by_tick.entry(entry.tick).or_default().push(idx);
        }
    }

    let mut touched_killers = [false; 10];

    for tick in shared_ticks {
        let Some(candidates) = hero_deaths_by_tick.get(&tick) else {
            continue;
        };
        let victim_pids = &deaths_by_tick[&tick];
        let mut used_entries: HashSet<usize> = HashSet::new();
        let mut counted: Vec<(usize, usize, Option<usize>)> = Vec::new();
        for &victim_pid in victim_pids {
            let mut matched: Option<usize> = None;
            for &entry_idx in candidates {
                if used_entries.contains(&entry_idx) {
                    continue;
                }
                let entry = &entries[entry_idx];
                if names.hero_to_pid(&entry.target_name) != Some(victim_pid) {
                    continue;
                }
                matched = Some(entry_idx);
                if entry.attacker_name.as_ref() != entry.target_name.as_ref() {
                    break;
                }
            }
            let Some(entry_idx) = matched else {
                continue;
            };
            used_entries.insert(entry_idx);
            let entry = &entries[entry_idx];
            let killer_from_log =
                names.resolve_kill_pid(&entry.damage_source_name, &entry.attacker_name);
            counted.push((victim_pid, entry_idx, killer_from_log));
        }

        let mut remaining = kills_by_tick[&tick].clone();
        for &(_, _, killer_from_log) in &counted {
            if let Some(kpid) = killer_from_log {
                if let Some((_, cnt)) = remaining.iter_mut().find(|(p, _)| *p == kpid) {
                    if *cnt > 0 {
                        *cnt -= 1;
                    }
                }
            }
        }

        let mut credited_entries: HashSet<usize> = HashSet::new();
        for (killer_pid, count) in remaining {
            if killer_pid >= 10 {
                continue;
            }
            let killer_team = player_teams[killer_pid];
            if !matches!(killer_team, 2 | 3) {
                continue;
            }
            for _ in 0..count {
                let pick = counted.iter().find_map(|&(victim_pid, entry_idx, kfl)| {
                    let vteam = if victim_pid < 10 {
                        player_teams[victim_pid]
                    } else {
                        0
                    };
                    (kfl.is_none()
                        && !credited_entries.contains(&entry_idx)
                        && matches!(vteam, 2 | 3)
                        && vteam != killer_team)
                        .then_some(entry_idx)
                });
                let Some(entry_idx) = pick else {
                    break;
                };
                credited_entries.insert(entry_idx);
                kills_logs[killer_pid].push(entry_idx);
                touched_killers[killer_pid] = true;
            }
        }
    }

    for pid in 0..10 {
        if touched_killers[pid] {
            kills_logs[pid].sort_by_key(|&idx| entries[idx].tick);
        }
    }
}

struct CountedDeath {
    victim_pid: usize,
    victim: String,
    tick: u32,
    game_time_s: Option<i64>,
    killer_pid: Option<usize>,
    assist_pids: HashSet<usize>,
}

/// Pair per-tick `m_iAssists` increments with same-tick hero deaths.
///
/// Mirrors `assembly._populate_assists_log`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn populate_assists_log(
    player_heroes: &[String; 10],
    player_teams: &[i64; 10],
    entries: &[CombatLogEntry],
    names: &CombatHeroNames,
    assist_ticks: &[CounterRise],
    death_ticks: &[CounterRise],
    resource_indices: Option<[usize; 10]>,
    clock: &GameClock,
) -> [Vec<AssembledAssistLogEntry>; 10] {
    let mut out: [Vec<AssembledAssistLogEntry>; 10] = std::array::from_fn(|_| Vec::new());
    if assist_ticks.is_empty() || death_ticks.is_empty() {
        return out;
    }

    let mut assists_by_tick: BTreeMap<u32, Vec<(usize, i64)>> = BTreeMap::new();
    for r in assist_ticks {
        let list = assists_by_tick.entry(r.tick).or_default();
        if let Some((_, count)) = list.iter_mut().find(|(pid, _)| *pid == r.player_id) {
            *count += r.delta;
        } else {
            list.push((r.player_id, r.delta));
        }
    }

    let max_delta = entries.len().max(10_000) as i64;
    let mut deaths_by_tick: HashMap<u32, Vec<usize>> = HashMap::new();
    for r in death_ticks {
        if r.delta > 0 {
            let capped = r.delta.min(max_delta) as usize;
            let list = deaths_by_tick.entry(r.tick).or_default();
            for _ in 0..capped {
                list.push(r.player_id);
            }
        }
    }

    let shared_ticks: Vec<u32> = assists_by_tick
        .keys()
        .copied()
        .filter(|t| deaths_by_tick.contains_key(t))
        .collect();
    if shared_ticks.is_empty() {
        return out;
    }

    let mut candidate_ticks: HashSet<u32> = HashSet::with_capacity(shared_ticks.len() * 3);
    for &t in &shared_ticks {
        candidate_ticks.insert(t);
        if let Some(t1) = t.checked_sub(1) {
            candidate_ticks.insert(t1);
        }
        if let Some(t2) = t.checked_sub(2) {
            candidate_ticks.insert(t2);
        }
    }

    let mut hero_deaths_by_tick: HashMap<u32, Vec<usize>> = HashMap::new();
    for (idx, entry) in entries.iter().enumerate() {
        if candidate_ticks.contains(&entry.tick)
            && entry.log_type == CombatLogType::Death
            && entry.target_is_hero
            && !entry.target_is_illusion
            && !entry.will_reincarnate
            && entry.target_name.starts_with("npc_dota_hero_")
        {
            hero_deaths_by_tick.entry(entry.tick).or_default().push(idx);
        }
    }

    let mut resource_to_pid: HashMap<i32, usize> = HashMap::new();
    if let Some(indices) = resource_indices {
        for (pid, res_idx) in indices.into_iter().enumerate() {
            if let Ok(raw) = i32::try_from(res_idx) {
                resource_to_pid.insert(raw, pid);
            }
        }
    } else {
        for i in 0..10 {
            resource_to_pid.insert(i as i32, i);
        }
    }

    let mut used_entries: HashSet<usize> = HashSet::new();

    for tick in shared_ticks {
        let victim_pids = &deaths_by_tick[&tick];
        let mut counted: Vec<CountedDeath> = Vec::with_capacity(victim_pids.len());
        for &victim_pid in victim_pids {
            let mut picked: Option<usize> = None;
            for offset in 0..=2u32 {
                let Some(query_tick) = tick.checked_sub(offset) else {
                    continue;
                };
                let Some(candidates) = hero_deaths_by_tick.get(&query_tick) else {
                    continue;
                };
                let mut matched: Option<usize> = None;
                for &entry_idx in candidates {
                    if used_entries.contains(&entry_idx) {
                        continue;
                    }
                    let entry = &entries[entry_idx];
                    if names.hero_to_pid(&entry.target_name) != Some(victim_pid) {
                        continue;
                    }
                    matched = Some(entry_idx);
                    if entry.attacker_name.as_ref() != entry.target_name.as_ref()
                        && entry.damage_source_name.as_ref() != entry.target_name.as_ref()
                    {
                        break;
                    }
                }
                if let Some(entry_idx) = matched {
                    used_entries.insert(entry_idx);
                    picked = Some(entry_idx);
                    break;
                }
            }

            if let Some(entry_idx) = picked {
                let entry = &entries[entry_idx];
                let game_time_s = entry
                    .game_time_s
                    .or_else(|| clock.game_seconds_at(i64::from(entry.tick)).ok().flatten());
                let assist_pids = entry
                    .assist_players
                    .iter()
                    .filter_map(|raw| resource_to_pid.get(raw).copied())
                    .collect();
                counted.push(CountedDeath {
                    victim_pid,
                    victim: entry.target_name.to_string(),
                    tick: entry.tick,
                    game_time_s,
                    killer_pid: names
                        .resolve_kill_pid(&entry.damage_source_name, &entry.attacker_name),
                    assist_pids,
                });
            } else {
                let fallback_hero = if victim_pid < 10 {
                    player_heroes[victim_pid].clone()
                } else {
                    String::new()
                };
                counted.push(CountedDeath {
                    victim_pid,
                    victim: fallback_hero,
                    tick,
                    game_time_s: clock.game_seconds_at(i64::from(tick)).ok().flatten(),
                    killer_pid: None,
                    assist_pids: HashSet::new(),
                });
            }
        }

        for &(assister_pid, count_i64) in &assists_by_tick[&tick] {
            if assister_pid >= 10 || count_i64 <= 0 {
                continue;
            }
            let assister_team = player_teams[assister_pid];
            if !matches!(assister_team, 2 | 3) {
                continue;
            }
            let count = count_i64 as usize;
            let enemies: Vec<&CountedDeath> = counted
                .iter()
                .filter(|d| {
                    let vteam = if d.victim_pid < 10 {
                        player_teams[d.victim_pid]
                    } else {
                        0
                    };
                    matches!(vteam, 2 | 3) && vteam != assister_team
                })
                .collect();
            let mut candidates: Vec<&CountedDeath> = if enemies.len() >= count {
                enemies
            } else {
                counted.iter().collect()
            };
            if candidates.len() > count {
                let not_killed: Vec<&CountedDeath> = candidates
                    .iter()
                    .copied()
                    .filter(|d| d.killer_pid != Some(assister_pid))
                    .collect();
                if not_killed.len() >= count {
                    candidates = not_killed;
                }
            }
            if candidates.len() > count {
                let listed: Vec<&CountedDeath> = candidates
                    .iter()
                    .copied()
                    .filter(|d| d.assist_pids.contains(&assister_pid))
                    .collect();
                if listed.len() >= count {
                    candidates = listed;
                }
            }
            let tied = candidates.len() != count;
            if candidates.is_empty() {
                continue;
            }
            for i in 0..count {
                let death = candidates[i.min(candidates.len() - 1)];
                if death.victim.is_empty() {
                    continue;
                }
                out[assister_pid].push(AssembledAssistLogEntry {
                    tick: death.tick,
                    victim: death.victim.clone(),
                    game_time_s: death.game_time_s,
                    ambiguous: tied,
                });
            }
        }
    }

    out
}
