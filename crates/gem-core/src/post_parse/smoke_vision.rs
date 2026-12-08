//! Smoke of Deceit and vision-modifier lifecycle extraction.
//!
//! Mirrors `src/gem/extractors/smoke_vision.py`, replacing the O(N) per-query
//! snapshot scan with O(log N) binary search that preserves exact tie-breaking
//! (first element in tick-sorted order).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use crate::collectors::PlayerSnapshot;
use crate::state::combat_log::{CombatLogEntry, CombatLogSource, CombatLogType};

const SMOKE_ITEM: &str = "item_smoke_of_deceit";
const SMOKE_MODIFIER: &str = "modifier_smoke_of_deceit";
const SMOKE_ADD_WINDOW_TICKS: u32 = 90;
const SMOKE_DEFAULT_REMOVE_WINDOW_TICKS: i64 = 60 * 30;
const SMOKE_REMOVE_GRACE_TICKS: i64 = 60;
const SMOKE_DEFAULT_REMOVE_WINDOW_S: f64 = 60.0;
const SMOKE_REMOVE_GRACE_S: f64 = 2.0;
const VISION_EXPIRY_TOLERANCE_S: f64 = 1.5;

/// Semantic category for a tracked vision modifier.
/// Variant indices align with Python's `VisionModifierSemantic` tuple.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisionModifierSemantic {
    DirectTargetReveal,
    RevealAura,
    AuraCarrier,
    OtherVisionRelevant,
}

impl VisionModifierSemantic {
    #[must_use]
    pub const fn as_index(self) -> usize {
        match self {
            Self::DirectTargetReveal => 0,
            Self::RevealAura => 1,
            Self::AuraCarrier => 2,
            Self::OtherVisionRelevant => 3,
        }
    }
}

/// Lifecycle status for a vision modifier application.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisionModifierLifecycleStatus {
    Removed,
    Expired,
    Open,
    Incomplete,
}

impl VisionModifierLifecycleStatus {
    #[must_use]
    pub const fn as_index(self) -> usize {
        match self {
            Self::Removed => 0,
            Self::Expired => 1,
            Self::Open => 2,
            Self::Incomplete => 3,
        }
    }
}

/// Close evidence for a vision modifier application.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisionModifierCloseEvidence {
    Observed,
    DurationInferred,
    Unobserved,
    Ambiguous,
}

impl VisionModifierCloseEvidence {
    #[must_use]
    pub const fn as_index(self) -> usize {
        match self {
            Self::Observed => 0,
            Self::DurationInferred => 1,
            Self::Unobserved => 2,
            Self::Ambiguous => 3,
        }
    }
}

/// Pairing confidence for a vision modifier removal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisionModifierPairingStatus {
    Exact,
    UniqueFallback,
    Ambiguous,
    Unmatched,
}

impl VisionModifierPairingStatus {
    #[must_use]
    pub const fn as_index(self) -> usize {
        match self {
            Self::Exact => 0,
            Self::UniqueFallback => 1,
            Self::Ambiguous => 2,
            Self::Unmatched => 3,
        }
    }
}

/// Team evidence source for a vision modifier participant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisionModifierTeamSource {
    Protocol,
    SnapshotFallback,
    Unknown,
}

impl VisionModifierTeamSource {
    #[must_use]
    pub const fn as_index(self) -> usize {
        match self {
            Self::Protocol => 0,
            Self::SnapshotFallback => 1,
            Self::Unknown => 2,
        }
    }
}

fn vision_modifier_semantic(name: &str) -> Option<VisionModifierSemantic> {
    match name {
        "modifier_slardar_amplify_damage"
        | "modifier_bounty_hunter_track"
        | "modifier_item_dustofappearance" => Some(VisionModifierSemantic::DirectTargetReveal),
        "modifier_item_gem_of_true_sight" => Some(VisionModifierSemantic::AuraCarrier),
        "modifier_gem_active_truesight" => Some(VisionModifierSemantic::RevealAura),
        _ => None,
    }
}

/// One hero's observed Smoke of Deceit modifier lifecycle.
#[derive(Debug, Clone, PartialEq)]
pub struct AssembledSmokeParticipant {
    pub hero_name: String,
    pub player_id: Option<usize>,
    pub applied_tick: u32,
    pub removed_tick: Option<u32>,
    pub modifier_duration_s: Option<f64>,
    pub modifier_elapsed_duration_s: Option<f64>,
    pub applied_x: Option<f64>,
    pub applied_y: Option<f64>,
    pub removed_x: Option<f64>,
    pub removed_y: Option<f64>,
    pub applied_game_time_s: Option<i64>,
    pub removed_game_time_s: Option<i64>,
}

/// One Smoke of Deceit activation.
#[derive(Debug, Clone, PartialEq)]
pub struct AssembledSmokeEvent {
    pub tick: u32,
    pub activator: String,
    pub team: i64,
    pub smoked: Vec<String>,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub activation_x: Option<f64>,
    pub activation_y: Option<f64>,
    pub participants: Vec<AssembledSmokeParticipant>,
    pub activation_game_time_s: Option<i64>,
}

/// One tracked vision-relevant modifier application and its evidence.
#[derive(Debug, Clone, PartialEq)]
pub struct AssembledVisionModifierEvent {
    pub tick: u32,
    pub end_tick: Option<u32>,
    pub modifier_name: String,
    pub target_name: String,
    pub caster_name: String,
    pub caster_team: i64,
    pub semantic: VisionModifierSemantic,
    pub lifecycle_status: VisionModifierLifecycleStatus,
    pub close_evidence: VisionModifierCloseEvidence,
    pub pairing_status: VisionModifierPairingStatus,
    pub target_is_hero: bool,
    pub caster_is_hero: bool,
    pub caster_is_illusion: bool,
    pub target_is_illusion: bool,
    pub caster_is_hero_present: bool,
    pub target_is_hero_present: bool,
    pub caster_is_illusion_present: bool,
    pub target_is_illusion_present: bool,
    pub target_team: i64,
    pub caster_team_source: VisionModifierTeamSource,
    pub target_team_source: VisionModifierTeamSource,
    pub add_attacker_team: Option<u32>,
    pub add_target_team: Option<u32>,
    pub remove_attacker_team: Option<u32>,
    pub remove_target_team: Option<u32>,
    pub add_source: CombatLogSource,
    pub remove_source: Option<CombatLogSource>,
    pub add_game_time_s: Option<i64>,
    pub remove_game_time_s: Option<i64>,
    pub add_modifier_duration_s: Option<f64>,
    pub remove_modifier_duration_s: Option<f64>,
    pub add_modifier_elapsed_duration_s: Option<f64>,
    pub remove_modifier_elapsed_duration_s: Option<f64>,
    pub add_aura_modifier: Option<bool>,
    pub remove_aura_modifier: Option<bool>,
    pub remove_modifier_purged: Option<bool>,
    pub remove_modifier_purged_duration_s: Option<f64>,
    pub remove_caster_name: String,
    pub remove_caster_is_hero: Option<bool>,
    pub remove_target_is_hero: Option<bool>,
    pub remove_caster_is_illusion: Option<bool>,
    pub remove_target_is_illusion: Option<bool>,
    pub evidence_gaps: Vec<&'static str>,
}

/// Removal evidence that could not be paired safely to one application.
#[derive(Debug, Clone, PartialEq)]
pub struct AssembledVisionModifierPairingIssue {
    pub tick: u32,
    pub reason: &'static str,
    pub modifier_name: String,
    pub caster_name: String,
    pub target_name: String,
    pub source: CombatLogSource,
    pub candidate_add_ticks: Vec<u32>,
    pub game_time_s: Option<i64>,
    pub modifier_duration_s: Option<f64>,
    pub modifier_elapsed_duration_s: Option<f64>,
    pub attacker_team: Option<u32>,
    pub target_team: Option<u32>,
    pub caster_is_hero: Option<bool>,
    pub target_is_hero: Option<bool>,
    pub caster_is_illusion: Option<bool>,
    pub target_is_illusion: Option<bool>,
    pub aura_modifier: Option<bool>,
    pub modifier_purged: Option<bool>,
    pub modifier_purged_duration_s: Option<f64>,
}

/// Compact per-NPC snapshot entry for smoke and vision finalization.
#[derive(Clone, Copy)]
pub(crate) struct CompactNpcSnap {
    pub(crate) tick: u32,
    pub(crate) player_id: usize,
    pub(crate) team: i64,
    pub(crate) x: Option<f64>,
    pub(crate) y: Option<f64>,
}

/// Pre-indexed snapshot & team evidence shared between smoke and vision finalizers.
pub(crate) struct NpcSnapshotIndex {
    pub(crate) by_npc: HashMap<Arc<str>, Vec<CompactNpcSnap>>,
    pub(crate) team_by_npc: HashMap<Arc<str>, i64>,
    pub(crate) ambiguous_team_npcs: HashSet<Arc<str>>,
}

impl NpcSnapshotIndex {
    pub(crate) fn build(snapshots: &[PlayerSnapshot]) -> Self {
        let mut by_npc: HashMap<Arc<str>, Vec<CompactNpcSnap>> = HashMap::new();
        // Bitmask of observed valid teams: bit 0 = Radiant (2), bit 1 = Dire (3).
        let mut team_bits: HashMap<Arc<str>, u8> = HashMap::new();

        for snap in snapshots {
            by_npc
                .entry(Arc::clone(&snap.npc_name))
                .or_default()
                .push(CompactNpcSnap {
                    tick: snap.tick,
                    player_id: snap.player_id,
                    team: snap.team,
                    x: snap.x,
                    y: snap.y,
                });
            if !snap.npc_name.is_empty() && matches!(snap.team, 2 | 3) {
                let bit = if snap.team == 2 { 1u8 } else { 2u8 };
                *team_bits.entry(Arc::clone(&snap.npc_name)).or_insert(0) |= bit;
            }
        }

        for list in by_npc.values_mut() {
            list.sort_by_key(|s| s.tick);
        }

        let mut team_by_npc = HashMap::new();
        let mut ambiguous_team_npcs = HashSet::new();
        for (npc, mask) in team_bits {
            match mask {
                1 => {
                    team_by_npc.insert(npc, 2);
                }
                2 => {
                    team_by_npc.insert(npc, 3);
                }
                3 => {
                    ambiguous_team_npcs.insert(npc);
                }
                _ => {}
            }
        }

        Self {
            by_npc,
            team_by_npc,
            ambiguous_team_npcs,
        }
    }

    /// Return the nearest snapshot for `npc_name` at `tick`, matching Python's
    /// `min(snapshots, key=lambda s: abs(s.tick - tick))` on sorted snapshots
    /// (first snapshot in order wins equidistant and duplicate-tick ties).
    pub(crate) fn snapshot_at_tick(&self, npc_name: &str, tick: u32) -> Option<CompactNpcSnap> {
        let snaps = self.by_npc.get(npc_name)?;
        if snaps.is_empty() {
            return None;
        }
        let right = snaps.partition_point(|s| s.tick < tick);
        if right == 0 {
            return Some(snaps[0]);
        }
        let tick_i = i64::from(tick);
        if right == snaps.len()
            || tick_i - i64::from(snaps[right - 1].tick) <= i64::from(snaps[right].tick) - tick_i
        {
            let target_tick = snaps[right - 1].tick;
            let first = snaps[..right].partition_point(|s| s.tick < target_tick);
            return Some(snaps[first]);
        }
        Some(snaps[right])
    }
}

// ---------------------------------------------------------------------------
// SmokeExtractor
// ---------------------------------------------------------------------------

#[derive(Default)]
pub(crate) struct SmokeExtractor {
    events: Vec<AssembledSmokeEvent>,
    /// Keyed by `(event_index, participant_index)` to mirror Python's
    /// `_participant_applied_game_time_s[id(participant)]`.
    applied_game_time_s: HashMap<(usize, usize), i64>,
}

impl SmokeExtractor {
    pub(crate) fn on_entry(&mut self, entry: &CombatLogEntry, fallback_game_time_s: Option<i64>) {
        let entry_gt = entry.game_time_s.or(fallback_game_time_s);
        if entry.log_type == CombatLogType::Item && entry.inflictor_name.as_ref() == SMOKE_ITEM {
            self.events.push(AssembledSmokeEvent {
                tick: entry.tick,
                activator: entry.attacker_name.to_string(),
                team: 0,
                smoked: Vec::new(),
                x: None,
                y: None,
                activation_x: None,
                activation_y: None,
                participants: Vec::new(),
                activation_game_time_s: entry_gt,
            });
        } else if entry.log_type == CombatLogType::ModifierAdd
            && entry.inflictor_name.as_ref() == SMOKE_MODIFIER
            && entry.target_is_hero
        {
            let Some(ev_idx) = self.activation_for_add(entry) else {
                return;
            };
            let target = entry.target_name.as_ref();
            let dur = entry.modifier_duration_s.map(f64::from);
            let elapsed = entry.modifier_elapsed_duration_s.map(f64::from);

            let existing_pos = self.events[ev_idx]
                .participants
                .iter()
                .position(|p| p.hero_name == target);

            if let Some(p_idx) = existing_pos {
                let existing = &mut self.events[ev_idx].participants[p_idx];
                if entry.tick < existing.applied_tick {
                    existing.applied_tick = entry.tick;
                    existing.applied_game_time_s = entry_gt;
                    if let Some(gt) = entry_gt {
                        self.applied_game_time_s.insert((ev_idx, p_idx), gt);
                    }
                    if dur.is_some() {
                        existing.modifier_duration_s = dur;
                    }
                    if elapsed.is_some() {
                        existing.modifier_elapsed_duration_s = elapsed;
                    }
                } else {
                    if existing.modifier_duration_s.is_none() {
                        existing.modifier_duration_s = dur;
                    }
                    if existing.modifier_elapsed_duration_s.is_none() {
                        existing.modifier_elapsed_duration_s = elapsed;
                    }
                }
            } else {
                let p_idx = self.events[ev_idx].participants.len();
                self.events[ev_idx]
                    .participants
                    .push(AssembledSmokeParticipant {
                        hero_name: target.to_owned(),
                        player_id: None,
                        applied_tick: entry.tick,
                        removed_tick: None,
                        modifier_duration_s: dur,
                        modifier_elapsed_duration_s: elapsed,
                        applied_x: None,
                        applied_y: None,
                        removed_x: None,
                        removed_y: None,
                        applied_game_time_s: entry_gt,
                        removed_game_time_s: None,
                    });
                if let Some(gt) = entry_gt {
                    self.applied_game_time_s.insert((ev_idx, p_idx), gt);
                }
                self.events[ev_idx].smoked.push(target.to_owned());
            }
        } else if entry.log_type == CombatLogType::ModifierRemove
            && entry.inflictor_name.as_ref() == SMOKE_MODIFIER
            && entry.target_is_hero
        {
            if let Some((ev_idx, p_idx)) = self.participant_for_remove(entry, entry_gt) {
                let participant = &mut self.events[ev_idx].participants[p_idx];
                participant.removed_tick = Some(entry.tick);
                participant.removed_game_time_s = entry_gt;
                if let Some(d) = entry.modifier_duration_s {
                    participant.modifier_duration_s = Some(f64::from(d));
                }
                if let Some(el) = entry.modifier_elapsed_duration_s {
                    participant.modifier_elapsed_duration_s = Some(f64::from(el));
                }
            }
        }
    }

    fn activation_for_add(&self, entry: &CombatLogEntry) -> Option<usize> {
        let mut best: Option<(u32, usize)> = None;
        for (index, event) in self.events.iter().enumerate() {
            if event.activator == entry.attacker_name.as_ref()
                && event.tick <= entry.tick
                && entry.tick - event.tick <= SMOKE_ADD_WINDOW_TICKS
            {
                let key = (event.tick, index);
                if best.is_none_or(|b| key > b) {
                    best = Some(key);
                }
            }
        }
        best.map(|(_, idx)| idx)
    }

    fn participant_for_remove(
        &self,
        entry: &CombatLogEntry,
        removal_game_time_s: Option<i64>,
    ) -> Option<(usize, usize)> {
        let mut best: Option<(u32, usize, usize)> = None;
        for (ev_idx, event) in self.events.iter().enumerate() {
            for (p_idx, participant) in event.participants.iter().enumerate() {
                if participant.hero_name == entry.target_name.as_ref()
                    && participant.removed_tick.is_none()
                    && participant.applied_tick <= entry.tick
                    && self.removal_is_within_window(
                        (ev_idx, p_idx),
                        participant,
                        entry,
                        removal_game_time_s,
                    )
                {
                    // Strict `>` matches Python's `max()` first-wins tie-break.
                    if best.is_none_or(|(best_tick, _, _)| participant.applied_tick > best_tick) {
                        best = Some((participant.applied_tick, ev_idx, p_idx));
                    }
                }
            }
        }
        best.map(|(_, ev_idx, p_idx)| (ev_idx, p_idx))
    }

    fn removal_is_within_window(
        &self,
        key: (usize, usize),
        participant: &AssembledSmokeParticipant,
        entry: &CombatLogEntry,
        removal_game_time_s: Option<i64>,
    ) -> bool {
        let mut duration_s = participant.modifier_duration_s.filter(|&d| d > 0.0);
        if duration_s.is_none() {
            duration_s = entry
                .modifier_duration_s
                .map(f64::from)
                .filter(|&d| d > 0.0);
        }
        let deadline_s = duration_s.unwrap_or(SMOKE_DEFAULT_REMOVE_WINDOW_S) + SMOKE_REMOVE_GRACE_S;

        if let (Some(&applied_gt), Some(removal_gt)) =
            (self.applied_game_time_s.get(&key), removal_game_time_s)
        {
            let elapsed = (removal_gt - applied_gt) as f64;
            return (0.0..=deadline_s).contains(&elapsed);
        }
        if let Some(elapsed_s) = entry.modifier_elapsed_duration_s.map(f64::from) {
            return (0.0..=deadline_s).contains(&elapsed_s);
        }
        i64::from(entry.tick) <= participant_remove_deadline(participant)
    }

    pub(crate) fn finalize(mut self, index: &NpcSnapshotIndex) -> Vec<AssembledSmokeEvent> {
        for ev in &mut self.events {
            let act_snap = index.snapshot_at_tick(&ev.activator, ev.tick);
            ev.team = match act_snap {
                Some(s) if s.team != 0 => s.team,
                _ => index
                    .team_by_npc
                    .get(ev.activator.as_str())
                    .copied()
                    .unwrap_or(0),
            };
            if let Some(s) = act_snap {
                if let (Some(x), Some(y)) = (s.x, s.y) {
                    ev.activation_x = Some(x);
                    ev.activation_y = Some(y);
                }
            }

            let mut positions: Vec<(f64, f64)> = Vec::new();
            for participant in &mut ev.participants {
                if let Some(applied_snap) =
                    index.snapshot_at_tick(&participant.hero_name, participant.applied_tick)
                {
                    participant.player_id = Some(applied_snap.player_id);
                    if let (Some(x), Some(y)) = (applied_snap.x, applied_snap.y) {
                        participant.applied_x = Some(x);
                        participant.applied_y = Some(y);
                        positions.push((x, y));
                    }
                }
                if let Some(removed_tick) = participant.removed_tick {
                    if let Some(removed_snap) =
                        index.snapshot_at_tick(&participant.hero_name, removed_tick)
                    {
                        if let (Some(x), Some(y)) = (removed_snap.x, removed_snap.y) {
                            participant.removed_x = Some(x);
                            participant.removed_y = Some(y);
                        }
                    }
                }
            }

            if !positions.is_empty() {
                let n = positions.len() as f64;
                ev.x = Some(positions.iter().map(|p| p.0).sum::<f64>() / n);
                ev.y = Some(positions.iter().map(|p| p.1).sum::<f64>() / n);
            }
        }
        self.events
    }
}

fn participant_remove_deadline(participant: &AssembledSmokeParticipant) -> i64 {
    if let Some(duration_s) = participant.modifier_duration_s {
        if duration_s > 0.0 {
            let duration_ticks = (duration_s * 30.0).round_ties_even() as i64;
            return i64::from(participant.applied_tick)
                .saturating_add(duration_ticks)
                .saturating_add(SMOKE_REMOVE_GRACE_TICKS);
        }
    }
    i64::from(participant.applied_tick).saturating_add(SMOKE_DEFAULT_REMOVE_WINDOW_TICKS)
}

// ---------------------------------------------------------------------------
// VisionModifierExtractor
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct VisionObservation {
    tick: u32,
    is_add: bool,
    inflictor_name: Arc<str>,
    target_name: Arc<str>,
    attacker_name: Arc<str>,
    attacker_is_hero: bool,
    target_is_hero: bool,
    attacker_is_illusion: bool,
    target_is_illusion: bool,
    attacker_is_hero_present: bool,
    target_is_hero_present: bool,
    attacker_is_illusion_present: bool,
    target_is_illusion_present: bool,
    attacker_team: Option<u32>,
    target_team: Option<u32>,
    source: CombatLogSource,
    timestamp_s: Option<f64>,
    game_time_s: Option<i64>,
    modifier_duration_s: Option<f64>,
    modifier_elapsed_duration_s: Option<f64>,
    aura_modifier: Option<bool>,
    modifier_purged: Option<bool>,
    modifier_purged_duration_s: Option<f64>,
    ingestion_order: usize,
}

struct PendingVisionRemoval {
    obs: VisionObservation,
    candidates: Vec<usize>,
}

#[derive(Default)]
pub(crate) struct VisionModifierExtractor {
    observations: Vec<VisionObservation>,
}

impl VisionModifierExtractor {
    pub(crate) fn on_entry(&mut self, entry: &CombatLogEntry) {
        if vision_modifier_semantic(&entry.inflictor_name).is_none() {
            return;
        }
        let is_add = match entry.log_type {
            CombatLogType::ModifierAdd => true,
            CombatLogType::ModifierRemove => false,
            _ => return,
        };
        let order = self.observations.len();
        self.observations.push(VisionObservation {
            tick: entry.tick,
            is_add,
            inflictor_name: Arc::clone(&entry.inflictor_name),
            target_name: Arc::clone(&entry.target_name),
            attacker_name: Arc::clone(&entry.attacker_name),
            attacker_is_hero: entry.attacker_is_hero,
            target_is_hero: entry.target_is_hero,
            attacker_is_illusion: entry.attacker_is_illusion,
            target_is_illusion: entry.target_is_illusion,
            attacker_is_hero_present: entry.attacker_is_hero_present,
            target_is_hero_present: entry.target_is_hero_present,
            attacker_is_illusion_present: entry.attacker_is_illusion_present,
            target_is_illusion_present: entry.target_is_illusion_present,
            attacker_team: entry.attacker_team,
            target_team: entry.target_team,
            source: entry.source,
            timestamp_s: entry.timestamp_s.map(f64::from),
            game_time_s: entry.game_time_s,
            modifier_duration_s: entry.modifier_duration_s.map(f64::from),
            modifier_elapsed_duration_s: entry.modifier_elapsed_duration_s.map(f64::from),
            aura_modifier: entry.aura_modifier,
            modifier_purged: entry.modifier_purged,
            modifier_purged_duration_s: entry.modifier_purged_duration_s.map(f64::from),
            ingestion_order: order,
        });
    }

    pub(crate) fn finalize(
        self,
        index: &NpcSnapshotIndex,
        final_game_time_s: Option<i64>,
    ) -> (
        Vec<AssembledVisionModifierEvent>,
        Vec<AssembledVisionModifierPairingIssue>,
    ) {
        let ordered = ordered_observations(self.observations);
        let mut events: Vec<AssembledVisionModifierEvent> = Vec::new();
        let mut pairing_issues: Vec<AssembledVisionModifierPairingIssue> = Vec::new();
        let mut open_events: HashMap<(Arc<str>, Arc<str>), Vec<usize>> = HashMap::new();
        let mut pending_removals: HashMap<(Arc<str>, Arc<str>), Vec<PendingVisionRemoval>> =
            HashMap::new();
        let mut pending_key_order: Vec<(Arc<str>, Arc<str>)> = Vec::new();
        let mut ambiguous_ids: HashSet<usize> = HashSet::new();

        for obs in ordered {
            let key = (
                Arc::clone(&obs.inflictor_name),
                Arc::clone(&obs.target_name),
            );
            if obs.is_add {
                let ev_idx = events.len();
                events.push(event_from_add(&obs));
                open_events.entry(key).or_default().push(ev_idx);
                continue;
            }

            let candidates = open_events.get(&key).cloned().unwrap_or_default();
            let (paired, status) = select_candidate(&obs, &candidates, &events);
            if let Some(ev_idx) = paired {
                close_event(&mut open_events, &key, ev_idx, &obs, status, &mut events);
                retry_pending_removals(&mut open_events, &mut pending_removals, &key, &mut events);
            } else if status == VisionModifierPairingStatus::Ambiguous {
                if !pending_removals.contains_key(&key) {
                    // Remove any stale prior position so re-opened keys preserve
                    // Python dict insertion order (last-inserted comes later).
                    pending_key_order.retain(|k| k != &key);
                    pending_key_order.push(key.clone());
                }
                pending_removals
                    .entry(key)
                    .or_default()
                    .push(PendingVisionRemoval { obs, candidates });
            } else {
                pairing_issues.push(pairing_issue(&obs, "unmatched", &[], &events));
            }
        }

        for key in pending_key_order {
            retry_pending_removals(&mut open_events, &mut pending_removals, &key, &mut events);
            if let Some(pending_list) = pending_removals.remove(&key) {
                for pending in pending_list {
                    let candidates = still_open_candidates(&open_events, &key, &pending.candidates);
                    let (_, status) = select_candidate(&pending.obs, &candidates, &events);
                    let reason = if status == VisionModifierPairingStatus::Ambiguous {
                        "ambiguous"
                    } else {
                        "unmatched"
                    };
                    let issue_candidates = if reason == "ambiguous" {
                        candidates.as_slice()
                    } else {
                        &[]
                    };
                    pairing_issues.push(pairing_issue(
                        &pending.obs,
                        reason,
                        issue_candidates,
                        &events,
                    ));
                    if reason == "ambiguous" {
                        for ev_idx in candidates {
                            let ev = &mut events[ev_idx];
                            ev.pairing_status = VisionModifierPairingStatus::Ambiguous;
                            ev.lifecycle_status = VisionModifierLifecycleStatus::Incomplete;
                            ev.close_evidence = VisionModifierCloseEvidence::Ambiguous;
                            if !ev.evidence_gaps.contains(&"ambiguous_removal") {
                                ev.evidence_gaps.push("ambiguous_removal");
                            }
                            ambiguous_ids.insert(ev_idx);
                        }
                    }
                }
            }
        }

        for (ev_idx, event) in events.iter_mut().enumerate() {
            attribute_teams(event, &index.team_by_npc, &index.ambiguous_team_npcs);
            if event.end_tick.is_none() {
                classify_unclosed(event, final_game_time_s, ambiguous_ids.contains(&ev_idx));
            }
        }

        (events, pairing_issues)
    }
}

fn ordered_observations(observations: Vec<VisionObservation>) -> Vec<VisionObservation> {
    let mut by_tick: BTreeMap<u32, Vec<VisionObservation>> = BTreeMap::new();
    for obs in observations {
        by_tick.entry(obs.tick).or_default().push(obs);
    }
    let mut ordered = Vec::new();
    for (_, mut group) in by_tick {
        if group.iter().all(|o| o.timestamp_s.is_some()) {
            group.sort_by(|a, b| {
                a.timestamp_s
                    .unwrap()
                    .total_cmp(&b.timestamp_s.unwrap())
                    .then_with(|| a.ingestion_order.cmp(&b.ingestion_order))
            });
        } else {
            group.sort_by_key(|o| o.ingestion_order);
        }
        ordered.extend(group);
    }
    ordered
}

fn event_from_add(obs: &VisionObservation) -> AssembledVisionModifierEvent {
    let semantic = vision_modifier_semantic(&obs.inflictor_name)
        .unwrap_or(VisionModifierSemantic::DirectTargetReveal);
    let mut gaps = Vec::new();
    if obs.target_name.is_empty() {
        gaps.push("missing_target_name");
    }
    if obs.attacker_name.is_empty() {
        gaps.push("missing_caster_name");
    }
    AssembledVisionModifierEvent {
        tick: obs.tick,
        end_tick: None,
        modifier_name: obs.inflictor_name.to_string(),
        target_name: obs.target_name.to_string(),
        caster_name: obs.attacker_name.to_string(),
        caster_team: 0,
        semantic,
        lifecycle_status: VisionModifierLifecycleStatus::Open,
        close_evidence: VisionModifierCloseEvidence::Unobserved,
        pairing_status: VisionModifierPairingStatus::Unmatched,
        target_is_hero: obs.target_is_hero,
        caster_is_hero: obs.attacker_is_hero,
        caster_is_illusion: obs.attacker_is_illusion,
        target_is_illusion: obs.target_is_illusion,
        caster_is_hero_present: obs.attacker_is_hero_present,
        target_is_hero_present: obs.target_is_hero_present,
        caster_is_illusion_present: obs.attacker_is_illusion_present,
        target_is_illusion_present: obs.target_is_illusion_present,
        target_team: 0,
        caster_team_source: VisionModifierTeamSource::Unknown,
        target_team_source: VisionModifierTeamSource::Unknown,
        add_attacker_team: obs.attacker_team,
        add_target_team: obs.target_team,
        remove_attacker_team: None,
        remove_target_team: None,
        add_source: obs.source,
        remove_source: None,
        add_game_time_s: obs.game_time_s,
        remove_game_time_s: None,
        add_modifier_duration_s: obs.modifier_duration_s,
        remove_modifier_duration_s: None,
        add_modifier_elapsed_duration_s: obs.modifier_elapsed_duration_s,
        remove_modifier_elapsed_duration_s: None,
        add_aura_modifier: obs.aura_modifier,
        remove_aura_modifier: None,
        remove_modifier_purged: None,
        remove_modifier_purged_duration_s: None,
        remove_caster_name: String::new(),
        remove_caster_is_hero: None,
        remove_target_is_hero: None,
        remove_caster_is_illusion: None,
        remove_target_is_illusion: None,
        evidence_gaps: gaps,
    }
}

fn identity_flags_match(ev: &AssembledVisionModifierEvent, obs: &VisionObservation) -> bool {
    let check = |ap: bool, av: bool, rp: bool, rv: bool| !(ap && rp) || av == rv;
    check(
        ev.caster_is_hero_present,
        ev.caster_is_hero,
        obs.attacker_is_hero_present,
        obs.attacker_is_hero,
    ) && check(
        ev.target_is_hero_present,
        ev.target_is_hero,
        obs.target_is_hero_present,
        obs.target_is_hero,
    ) && check(
        ev.caster_is_illusion_present,
        ev.caster_is_illusion,
        obs.attacker_is_illusion_present,
        obs.attacker_is_illusion,
    ) && check(
        ev.target_is_illusion_present,
        ev.target_is_illusion,
        obs.target_is_illusion_present,
        obs.target_is_illusion,
    )
}

fn duration_match(
    obs: &VisionObservation,
    candidates: &[usize],
    events: &[AssembledVisionModifierEvent],
) -> Option<usize> {
    let elapsed = obs.modifier_elapsed_duration_s?;
    let remove_gt = obs.game_time_s?;
    let mut scored: Vec<(f64, usize)> = Vec::new();
    for &ev_idx in candidates {
        let Some(add_gt) = events[ev_idx].add_game_time_s else {
            continue;
        };
        let observed_age = (remove_gt - add_gt) as f64;
        scored.push(((observed_age - elapsed).abs(), ev_idx));
    }
    scored.sort_by(|a, b| a.0.total_cmp(&b.0));
    if scored.is_empty() || scored[0].0 > VISION_EXPIRY_TOLERANCE_S {
        return None;
    }
    if scored.len() > 1 && (scored[1].0 - scored[0].0).abs() < 1e-6 {
        return None;
    }
    Some(scored[0].1)
}

fn select_candidate(
    obs: &VisionObservation,
    candidates: &[usize],
    events: &[AssembledVisionModifierEvent],
) -> (Option<usize>, VisionModifierPairingStatus) {
    if candidates.is_empty() {
        return (None, VisionModifierPairingStatus::Unmatched);
    }

    let mut narrowed: Vec<usize> = if !obs.attacker_name.is_empty() {
        candidates
            .iter()
            .copied()
            .filter(|&idx| {
                events[idx].caster_name.is_empty()
                    || events[idx].caster_name == obs.attacker_name.as_ref()
            })
            .collect()
    } else {
        candidates.to_vec()
    };
    if narrowed.is_empty() {
        return (None, VisionModifierPairingStatus::Unmatched);
    }

    narrowed.retain(|&idx| identity_flags_match(&events[idx], obs));
    if narrowed.is_empty() {
        return (None, VisionModifierPairingStatus::Unmatched);
    }

    if !obs.attacker_name.is_empty()
        && narrowed.len() == 1
        && events[narrowed[0]].caster_name == obs.attacker_name.as_ref()
    {
        return (Some(narrowed[0]), VisionModifierPairingStatus::Exact);
    }

    if let Some(timed) = duration_match(obs, &narrowed, events) {
        return (Some(timed), VisionModifierPairingStatus::Exact);
    }
    if narrowed.len() == 1 {
        return (
            Some(narrowed[0]),
            VisionModifierPairingStatus::UniqueFallback,
        );
    }
    (None, VisionModifierPairingStatus::Ambiguous)
}

fn still_open_candidates(
    open_events: &HashMap<(Arc<str>, Arc<str>), Vec<usize>>,
    key: &(Arc<str>, Arc<str>),
    original: &[usize],
) -> Vec<usize> {
    let Some(current) = open_events.get(key) else {
        return Vec::new();
    };
    original
        .iter()
        .copied()
        .filter(|id| current.contains(id))
        .collect()
}

fn close_event(
    open_events: &mut HashMap<(Arc<str>, Arc<str>), Vec<usize>>,
    key: &(Arc<str>, Arc<str>),
    ev_idx: usize,
    remove: &VisionObservation,
    status: VisionModifierPairingStatus,
    events: &mut [AssembledVisionModifierEvent],
) {
    if let Some(list) = open_events.get_mut(key) {
        list.retain(|&id| id != ev_idx);
        if list.is_empty() {
            open_events.remove(key);
        }
    }
    apply_remove(&mut events[ev_idx], remove, status);
}

fn retry_pending_removals(
    open_events: &mut HashMap<(Arc<str>, Arc<str>), Vec<usize>>,
    pending_removals: &mut HashMap<(Arc<str>, Arc<str>), Vec<PendingVisionRemoval>>,
    key: &(Arc<str>, Arc<str>),
    events: &mut [AssembledVisionModifierEvent],
) {
    if !pending_removals.contains_key(key) {
        return;
    }
    let mut made_progress = true;
    while made_progress {
        made_progress = false;
        let len = pending_removals.get(key).map_or(0, Vec::len);
        for i in 0..len {
            let (paired, status) = {
                let pending = &pending_removals[key][i];
                let candidates = still_open_candidates(open_events, key, &pending.candidates);
                select_candidate(&pending.obs, &candidates, events)
            };
            if let Some(ev_idx) = paired {
                let removed = pending_removals.get_mut(key).unwrap().remove(i);
                close_event(open_events, key, ev_idx, &removed.obs, status, events);
                made_progress = true;
                break;
            }
        }
    }
    if pending_removals.get(key).is_some_and(Vec::is_empty) {
        pending_removals.remove(key);
    }
}

fn apply_remove(
    event: &mut AssembledVisionModifierEvent,
    remove: &VisionObservation,
    pairing_status: VisionModifierPairingStatus,
) {
    event.end_tick = Some(remove.tick);
    event.pairing_status = pairing_status;
    event.close_evidence = VisionModifierCloseEvidence::Observed;
    event.remove_source = Some(remove.source);
    event.remove_attacker_team = remove.attacker_team;
    event.remove_target_team = remove.target_team;
    event.remove_game_time_s = remove.game_time_s;
    event.remove_modifier_duration_s = remove.modifier_duration_s;
    event.remove_modifier_elapsed_duration_s = remove.modifier_elapsed_duration_s;
    event.remove_aura_modifier = remove.aura_modifier;
    event.remove_modifier_purged = remove.modifier_purged;
    event.remove_modifier_purged_duration_s = remove.modifier_purged_duration_s;
    event.remove_caster_name = remove.attacker_name.to_string();
    event.remove_caster_is_hero = remove
        .attacker_is_hero_present
        .then_some(remove.attacker_is_hero);
    event.remove_target_is_hero = remove
        .target_is_hero_present
        .then_some(remove.target_is_hero);
    event.remove_caster_is_illusion = remove
        .attacker_is_illusion_present
        .then_some(remove.attacker_is_illusion);
    event.remove_target_is_illusion = remove
        .target_is_illusion_present
        .then_some(remove.target_is_illusion);
    if event.modifier_name.is_empty()
        || event.target_name.is_empty()
        || event.caster_name.is_empty()
    {
        event.lifecycle_status = VisionModifierLifecycleStatus::Incomplete;
        return;
    }
    event.lifecycle_status = if observed_near_expiry(event) {
        VisionModifierLifecycleStatus::Expired
    } else {
        VisionModifierLifecycleStatus::Removed
    };
}

fn observed_near_expiry(event: &AssembledVisionModifierEvent) -> bool {
    if event.remove_modifier_purged == Some(true) {
        return false;
    }
    let intended = event
        .remove_modifier_duration_s
        .or(event.add_modifier_duration_s);
    let Some(intended) = intended.filter(|&d| d > 0.0) else {
        return false;
    };
    let elapsed = event.remove_modifier_elapsed_duration_s.or_else(|| {
        event
            .add_game_time_s
            .zip(event.remove_game_time_s)
            .map(|(a, r)| (r - a) as f64)
    });
    let Some(elapsed) = elapsed else {
        return false;
    };
    let tolerance = VISION_EXPIRY_TOLERANCE_S.max(intended * 0.03);
    (elapsed - intended).abs() <= tolerance
}

fn valid_team(team: Option<u32>) -> i64 {
    match team {
        Some(2) => 2,
        Some(3) => 3,
        _ => 0,
    }
}

fn attribute_teams(
    event: &mut AssembledVisionModifierEvent,
    team_by_npc: &HashMap<Arc<str>, i64>,
    ambiguous_team_npcs: &HashSet<Arc<str>>,
) {
    let mut caster_protocol = valid_team(event.add_attacker_team);
    if caster_protocol == 0 {
        caster_protocol = valid_team(event.remove_attacker_team);
    }
    if caster_protocol != 0 {
        event.caster_team = caster_protocol;
        event.caster_team_source = VisionModifierTeamSource::Protocol;
    } else {
        let fb = team_by_npc
            .get(event.caster_name.as_str())
            .copied()
            .filter(|&t| matches!(t, 2 | 3))
            .unwrap_or(0);
        event.caster_team = fb;
        if fb != 0 {
            event.caster_team_source = VisionModifierTeamSource::SnapshotFallback;
        } else {
            let gap = if ambiguous_team_npcs.contains(event.caster_name.as_str()) {
                "caster_team_ambiguous"
            } else {
                "caster_team_unknown"
            };
            event.evidence_gaps.push(gap);
        }
    }

    let mut target_protocol = valid_team(event.add_target_team);
    if target_protocol == 0 {
        target_protocol = valid_team(event.remove_target_team);
    }
    if target_protocol != 0 {
        event.target_team = target_protocol;
        event.target_team_source = VisionModifierTeamSource::Protocol;
    } else {
        let fb = team_by_npc
            .get(event.target_name.as_str())
            .copied()
            .filter(|&t| matches!(t, 2 | 3))
            .unwrap_or(0);
        event.target_team = fb;
        if fb != 0 {
            event.target_team_source = VisionModifierTeamSource::SnapshotFallback;
        } else {
            let gap = if ambiguous_team_npcs.contains(event.target_name.as_str()) {
                "target_team_ambiguous"
            } else {
                "target_team_unknown"
            };
            event.evidence_gaps.push(gap);
        }
    }
}

fn classify_unclosed(
    event: &mut AssembledVisionModifierEvent,
    final_game_time_s: Option<i64>,
    ambiguous: bool,
) {
    if ambiguous
        || event.modifier_name.is_empty()
        || event.target_name.is_empty()
        || event.caster_name.is_empty()
    {
        event.lifecycle_status = VisionModifierLifecycleStatus::Incomplete;
        if ambiguous {
            event.pairing_status = VisionModifierPairingStatus::Ambiguous;
            event.close_evidence = VisionModifierCloseEvidence::Ambiguous;
        } else {
            event.close_evidence = VisionModifierCloseEvidence::Unobserved;
        }
        return;
    }
    if let (Some(duration), Some(add_gt), Some(final_gt)) = (
        event.add_modifier_duration_s.filter(|&d| d > 0.0),
        event.add_game_time_s,
        final_game_time_s,
    ) {
        if ((final_gt - add_gt) as f64) >= duration + VISION_EXPIRY_TOLERANCE_S {
            event.lifecycle_status = VisionModifierLifecycleStatus::Expired;
            event.close_evidence = VisionModifierCloseEvidence::DurationInferred;
            event.evidence_gaps.push("removal_not_observed");
            return;
        }
    }
    event.lifecycle_status = VisionModifierLifecycleStatus::Open;
    event.close_evidence = VisionModifierCloseEvidence::Unobserved;
    event.evidence_gaps.push("removal_not_observed");
}

fn pairing_issue(
    remove: &VisionObservation,
    reason: &'static str,
    candidates: &[usize],
    events: &[AssembledVisionModifierEvent],
) -> AssembledVisionModifierPairingIssue {
    AssembledVisionModifierPairingIssue {
        tick: remove.tick,
        reason,
        modifier_name: remove.inflictor_name.to_string(),
        caster_name: remove.attacker_name.to_string(),
        target_name: remove.target_name.to_string(),
        source: remove.source,
        candidate_add_ticks: candidates.iter().map(|&idx| events[idx].tick).collect(),
        game_time_s: remove.game_time_s,
        modifier_duration_s: remove.modifier_duration_s,
        modifier_elapsed_duration_s: remove.modifier_elapsed_duration_s,
        attacker_team: remove.attacker_team,
        target_team: remove.target_team,
        caster_is_hero: remove
            .attacker_is_hero_present
            .then_some(remove.attacker_is_hero),
        target_is_hero: remove
            .target_is_hero_present
            .then_some(remove.target_is_hero),
        caster_is_illusion: remove
            .attacker_is_illusion_present
            .then_some(remove.attacker_is_illusion),
        target_is_illusion: remove
            .target_is_illusion_present
            .then_some(remove.target_is_illusion),
        aura_modifier: remove.aura_modifier,
        modifier_purged: remove.modifier_purged,
        modifier_purged_duration_s: remove.modifier_purged_duration_s,
    }
}
