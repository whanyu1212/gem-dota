//! Normalize legacy game events and Source 2 messages against the current CombatLogNames table.
//! References: Clarity's `processor/gameevents/CombatLog.java`, `S1CombatLogEntry.java` and
//! `S2CombatLogEntry.java`, Manta's `string_table.go`, and OpenDota's `Parse.java`.

use std::sync::{Arc, LazyLock};

use super::game_events::{EventValue, GameEvent};
use super::string_table::StringTable;
use crate::proto::{CMsgDotaCombatLogEntry, DotaCombatlogTypes};

static EMPTY_STR: LazyLock<Arc<str>> = LazyLock::new(|| Arc::from(""));

fn empty_str() -> Arc<str> {
    Arc::clone(&EMPTY_STR)
}

/// Combat log types surfaced by gem. Additional wire types share the unknown label.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CombatLogType {
    Damage,
    Heal,
    ModifierAdd,
    ModifierRemove,
    Death,
    Ability,
    Item,
    Gold,
    Xp,
    Purchase,
    Buyback,
    Multikill,
    Killstreak,
    NeutralCampStack,
    PickupRune,
    #[default]
    Unknown,
}

impl CombatLogType {
    fn from_wire(kind: DotaCombatlogTypes) -> Self {
        use DotaCombatlogTypes::*;
        match kind {
            DotaCombatlogDamage => Self::Damage,
            DotaCombatlogHeal => Self::Heal,
            DotaCombatlogModifierAdd => Self::ModifierAdd,
            DotaCombatlogModifierRemove => Self::ModifierRemove,
            DotaCombatlogDeath => Self::Death,
            DotaCombatlogAbility => Self::Ability,
            DotaCombatlogItem => Self::Item,
            DotaCombatlogGold => Self::Gold,
            DotaCombatlogXp => Self::Xp,
            DotaCombatlogPurchase => Self::Purchase,
            DotaCombatlogBuyback => Self::Buyback,
            DotaCombatlogMultikill => Self::Multikill,
            DotaCombatlogKillstreak => Self::Killstreak,
            DotaCombatlogNeutralCampStack => Self::NeutralCampStack,
            DotaCombatlogPickupRune => Self::PickupRune,
            _ => Self::Unknown,
        }
    }

    /// The zero-based variant index aligned with the Python enum lookup tuple.
    #[must_use]
    pub const fn as_index(self) -> usize {
        match self {
            Self::Damage => 0,
            Self::Heal => 1,
            Self::ModifierAdd => 2,
            Self::ModifierRemove => 3,
            Self::Death => 4,
            Self::Ability => 5,
            Self::Item => 6,
            Self::Gold => 7,
            Self::Xp => 8,
            Self::Purchase => 9,
            Self::Buyback => 10,
            Self::Multikill => 11,
            Self::Killstreak => 12,
            Self::NeutralCampStack => 13,
            Self::PickupRune => 14,
            Self::Unknown => 15,
        }
    }

    /// The label used in gem's normalized combat log.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Damage => "DAMAGE",
            Self::Heal => "HEAL",
            Self::ModifierAdd => "MODIFIER_ADD",
            Self::ModifierRemove => "MODIFIER_REMOVE",
            Self::Death => "DEATH",
            Self::Ability => "ABILITY",
            Self::Item => "ITEM",
            Self::Gold => "GOLD",
            Self::Xp => "XP",
            Self::Purchase => "PURCHASE",
            Self::Buyback => "BUYBACK",
            Self::Multikill => "MULTIKILL",
            Self::Killstreak => "KILLSTREAK",
            Self::NeutralCampStack => "NEUTRAL_CAMP_STACK",
            Self::PickupRune => "PICKUP_RUNE",
            Self::Unknown => "UNKNOWN",
        }
    }
}

/// Origin of a normalized combat-log entry. Derived chat rune entries use Unknown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CombatLogSource {
    S1GameEvent,
    S2Direct,
    S2Bulk,
    #[default]
    Unknown,
}

impl CombatLogSource {
    /// The zero-based variant index aligned with the Python enum lookup tuple.
    #[must_use]
    pub const fn as_index(self) -> usize {
        match self {
            Self::S1GameEvent => 0,
            Self::S2Direct => 1,
            Self::S2Bulk => 2,
            Self::Unknown => 3,
        }
    }

    /// The source label used by gem's output schema.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::S1GameEvent => "s1_game_event",
            Self::S2Direct => "s2_direct",
            Self::S2Bulk => "s2_bulk",
            Self::Unknown => "unknown",
        }
    }
}

/// One normalized entry, with names resolved against the table at the time of the event.
#[derive(Debug, Clone, PartialEq)]
pub struct CombatLogEntry {
    pub tick: u32,
    pub log_type: CombatLogType,
    pub attacker_name: Arc<str>,
    pub damage_source_name: Arc<str>,
    pub target_name: Arc<str>,
    pub inflictor_name: Arc<str>,
    pub value: i32,
    pub attacker_is_hero: bool,
    pub target_is_hero: bool,
    pub attacker_is_illusion: bool,
    pub target_is_illusion: bool,
    pub ability_level: i64,
    pub gold_reason: i64,
    pub xp_reason: i64,
    pub value_name: Arc<str>,
    pub damage_type: &'static str,
    pub stun_duration: f32,
    pub neutral_camp_type: u32,
    pub neutral_camp_team: u32,
    pub location_x: Option<f32>,
    pub location_y: Option<f32>,
    pub timestamp_s: Option<f32>,
    pub game_time_s: Option<i64>,
    pub will_reincarnate: bool,
    pub visible_radiant: Option<bool>,
    pub visible_dire: Option<bool>,
    pub modifier_duration_s: Option<f32>,
    pub modifier_elapsed_duration_s: Option<f32>,
    pub attacker_team: Option<u32>,
    pub target_team: Option<u32>,
    pub source: CombatLogSource,
    pub aura_modifier: Option<bool>,
    pub modifier_purged: Option<bool>,
    pub modifier_purged_duration_s: Option<f32>,
    pub rune_type: Option<u32>,
    pub attacker_is_hero_present: bool,
    pub target_is_hero_present: bool,
    pub attacker_is_illusion_present: bool,
    pub target_is_illusion_present: bool,
    pub assist_players: Vec<i32>,
}

impl Default for CombatLogEntry {
    fn default() -> Self {
        Self {
            tick: 0,
            log_type: CombatLogType::default(),
            attacker_name: empty_str(),
            damage_source_name: empty_str(),
            target_name: empty_str(),
            inflictor_name: empty_str(),
            value: 0,
            attacker_is_hero: false,
            target_is_hero: false,
            attacker_is_illusion: false,
            target_is_illusion: false,
            ability_level: 0,
            gold_reason: 0,
            xp_reason: 0,
            value_name: empty_str(),
            damage_type: "",
            stun_duration: 0.0,
            neutral_camp_type: 0,
            neutral_camp_team: 0,
            location_x: None,
            location_y: None,
            timestamp_s: None,
            game_time_s: None,
            will_reincarnate: false,
            visible_radiant: None,
            visible_dire: None,
            modifier_duration_s: None,
            modifier_elapsed_duration_s: None,
            attacker_team: None,
            target_team: None,
            source: CombatLogSource::default(),
            aura_modifier: None,
            modifier_purged: None,
            modifier_purged_duration_s: None,
            rune_type: None,
            attacker_is_hero_present: false,
            target_is_hero_present: false,
            attacker_is_illusion_present: false,
            target_is_illusion_present: false,
            assist_players: Vec::new(),
        }
    }
}

fn finite_f32(value: f32) -> f32 {
    if value.is_finite() { value } else { 0.0 }
}

fn finite_opt_f32(value: Option<f32>) -> Option<f32> {
    value.filter(|value| value.is_finite())
}

fn resolve_name(names: &StringTable, index: i64) -> Arc<str> {
    if index == 0 {
        return empty_str();
    }
    names
        .get(index)
        .map_or_else(empty_str, |entry| Arc::clone(&entry.key))
}

fn purchase_name(kind: CombatLogType, names: &StringTable, value: i64) -> Arc<str> {
    if kind == CombatLogType::Purchase {
        resolve_name(names, value)
    } else {
        empty_str()
    }
}

impl CombatLogEntry {
    /// Normalizes a legacy dota_combatlog game event, applying its descriptor's field types.
    pub fn from_s1(event: GameEvent<'_>, names: &StringTable, tick: u32) -> Self {
        // Python's typed accessors return a fallback for both missing keys and type mismatches.
        let integer = |key| match event.get(key) {
            Ok(Some(EventValue::Int(value))) => value,
            _ => 0,
        };
        let boolean = |key| match event.get(key) {
            Ok(Some(EventValue::Bool(value))) => Some(value),
            _ => None,
        };
        let log_type = DotaCombatlogTypes::try_from(integer("type"))
            .map(CombatLogType::from_wire)
            .unwrap_or_default();
        let value = integer("value");
        let attacker_hero = boolean("attackerhero");
        let target_hero = boolean("targethero");
        let attacker_illusion = boolean("attackerillusion");
        let target_illusion = boolean("targetillusion");
        Self {
            tick,
            log_type,
            source: CombatLogSource::S1GameEvent,
            attacker_name: resolve_name(names, integer("attackername").into()),
            damage_source_name: resolve_name(names, integer("sourcename").into()),
            target_name: resolve_name(names, integer("targetname").into()),
            inflictor_name: resolve_name(names, integer("inflictorname").into()),
            value,
            value_name: purchase_name(log_type, names, value.into()),
            ability_level: integer("ability_level").into(),
            gold_reason: integer("gold_reason").into(),
            xp_reason: integer("xp_reason").into(),
            // Older descriptors omit the hero flags and implicitly classify both units as heroes.
            attacker_is_hero: attacker_hero.unwrap_or(true),
            target_is_hero: target_hero.unwrap_or(true),
            attacker_is_illusion: attacker_illusion.unwrap_or_default(),
            target_is_illusion: target_illusion.unwrap_or_default(),
            attacker_is_hero_present: attacker_hero.is_some(),
            target_is_hero_present: target_hero.is_some(),
            attacker_is_illusion_present: attacker_illusion.is_some(),
            target_is_illusion_present: target_illusion.is_some(),
            ..Default::default()
        }
    }

    /// Normalizes one S2 message from either the direct path or a bulk wrapper.
    pub fn from_s2(
        msg: &CMsgDotaCombatLogEntry,
        names: &StringTable,
        tick: u32,
        game_time_s: Option<i64>,
        source: CombatLogSource,
    ) -> Self {
        let log_type = CombatLogType::from_wire(msg.r#type());
        let damage_type = match (log_type, msg.damage_type()) {
            (CombatLogType::Damage, 0) => "others",
            (CombatLogType::Damage, 1) => "physical",
            (CombatLogType::Damage, 2) => "magical",
            (CombatLogType::Damage, 4) => "pure",
            _ => "",
        };
        Self {
            tick,
            log_type,
            source,
            attacker_name: resolve_name(names, msg.attacker_name().into()),
            damage_source_name: resolve_name(names, msg.damage_source_name().into()),
            target_name: resolve_name(names, msg.target_name().into()),
            inflictor_name: resolve_name(names, msg.inflictor_name().into()),
            // The wire declares uint32 but encodes gold losses in two's complement.
            value: msg.value() as i32,
            value_name: purchase_name(log_type, names, msg.value().into()),
            attacker_is_hero: msg.is_attacker_hero(),
            target_is_hero: msg.is_target_hero(),
            attacker_is_illusion: msg.is_attacker_illusion(),
            target_is_illusion: msg.is_target_illusion(),
            ability_level: msg.ability_level().into(),
            gold_reason: msg.gold_reason().into(),
            xp_reason: msg.xp_reason().into(),
            damage_type,
            stun_duration: finite_f32(msg.stun_duration()),
            neutral_camp_type: msg.neutral_camp_type(),
            neutral_camp_team: msg.neutral_camp_team(),
            location_x: finite_opt_f32(msg.location_x),
            location_y: finite_opt_f32(msg.location_y),
            timestamp_s: finite_opt_f32(msg.timestamp),
            game_time_s,
            will_reincarnate: msg.will_reincarnate(),
            visible_radiant: msg.is_visible_radiant,
            visible_dire: msg.is_visible_dire,
            modifier_duration_s: finite_opt_f32(msg.modifier_duration),
            modifier_elapsed_duration_s: finite_opt_f32(msg.modifier_elapsed_duration),
            attacker_team: msg.attacker_team,
            target_team: msg.target_team,
            aura_modifier: msg.aura_modifier,
            modifier_purged: msg.modifier_purged,
            modifier_purged_duration_s: finite_opt_f32(msg.modifier_purged_duration),
            rune_type: msg.rune_type,
            attacker_is_hero_present: msg.is_attacker_hero.is_some(),
            target_is_hero_present: msg.is_target_hero.is_some(),
            attacker_is_illusion_present: msg.is_attacker_illusion.is_some(),
            target_is_illusion_present: msg.is_target_illusion.is_some(),
            assist_players: if log_type == CombatLogType::Death {
                msg.assist_players.clone()
            } else {
                Vec::new()
            },
        }
    }

    /// Creates a derived rune pickup from the chat event's player ID and rune code.
    pub fn rune_pickup(player_slot: i32, rune_type: u32, tick: u32) -> Self {
        Self {
            tick,
            log_type: CombatLogType::PickupRune,
            value: player_slot,
            gold_reason: rune_type.into(),
            rune_type: Some(rune_type),
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests;
