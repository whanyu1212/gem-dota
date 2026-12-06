//! Standing-building masks and consumed upgrades from combat-log deaths and the
//! replay's embedded Game Coordinator match summary.

use super::{BarracksKill, ObjectiveRecords, TowerKill};
use crate::proto::{CMsgDotaMatch, c_msg_dota_match::Player};

/// Steam building-status masks. Each set bit identifies a standing building.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuildingStatus {
    pub tower_status_radiant: u32,
    pub tower_status_dire: u32,
    pub barracks_status_radiant: u32,
    pub barracks_status_dire: u32,
}

/// OpenDota's integer consumption flags for a player present in the summary.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PermanentBuffFlags {
    pub aghanims_scepter: u8,
    pub aghanims_shard: u8,
    pub moonshard: u8,
}

/// Final building status and consumption flags indexed by logical player ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostgameRecords {
    pub building_status: BuildingStatus,
    /// Missing player summaries are unknown. A present, empty buff list gives three zeros.
    pub permanent_buffs: [Option<PermanentBuffFlags>; 10],
}

pub(super) fn postgame_records(
    objectives: &ObjectiveRecords,
    details: Option<&CMsgDotaMatch>,
) -> PostgameRecords {
    let (tower_status_radiant, tower_status_dire) = match details.map(|d| d.tower_status.as_slice())
    {
        Some(&[radiant, dire, ..]) => (radiant, dire),
        _ => (
            tower_mask(&objectives.tower_kills, 2),
            tower_mask(&objectives.tower_kills, 3),
        ),
    };
    // Valve can repeat Radiant's barracks_status for Dire. Combat-log deaths
    // identify each barracks by team, lane, and melee/ranged type.
    let building_status = BuildingStatus {
        tower_status_radiant,
        tower_status_dire,
        barracks_status_radiant: barracks_mask(&objectives.barracks_kills, 2),
        barracks_status_dire: barracks_mask(&objectives.barracks_kills, 3),
    };
    let permanent_buffs = details.map_or([None; 10], |d| permanent_buff_flags(&d.players));
    PostgameRecords {
        building_status,
        permanent_buffs,
    }
}

fn permanent_buff_flags(players: &[Player]) -> [Option<PermanentBuffFlags>; 10] {
    let mut by_player_id = [None; 10];
    for player in players {
        let player_id = match player.player_slot {
            Some(slot @ 0..=4) => slot,
            Some(slot @ 128..=132) => 5 + (slot - 128),
            _ => continue,
        };
        let mut flags = PermanentBuffFlags::default();
        for buff in &player.permanent_buffs {
            match buff.permanent_buff {
                Some(2) => flags.aghanims_scepter = 1,
                Some(12) => flags.aghanims_shard = 1,
                Some(1) => flags.moonshard = 1,
                _ => {}
            }
        }
        by_player_id[player_id as usize] = Some(flags);
    }
    by_player_id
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
    let mut mask = (1 << 11) - 1;
    let mut tier_four_bits = 9..=10;
    for kill in kills.iter().filter(|k| k.team == team) {
        let name = &kill.tower_name;
        // Both ancient towers share a name. Assign their bits in death order.
        let bit = if name.contains("_tower4") {
            tier_four_bits.next()
        } else {
            lane_tower_bit(name)
        };
        if let Some(bit) = bit {
            mask &= !(1 << bit);
        }
    }
    mask
}

fn lane_tower_bit(name: &str) -> Option<u32> {
    let (_, suffix) = name.rsplit_once('_')?;
    let lane = lane_index(suffix)?;
    [(0, "_tower1_"), (1, "_tower2_"), (2, "_tower3_")]
        .into_iter()
        .find_map(|(offset, tier)| name.contains(tier).then_some(lane * 3 + offset))
}

fn barracks_mask(kills: &[BarracksKill], team: u32) -> u32 {
    let mut mask = (1 << 6) - 1;
    for kill in kills.iter().filter(|k| k.team == team) {
        let name = &kill.barracks_name;
        let Some(lane) = name
            .rsplit_once("_rax_")
            .and_then(|(_, lane)| lane_index(lane))
        else {
            continue;
        };
        let bit = if name.contains("_melee_rax") {
            lane * 2
        } else if name.contains("_range_rax") {
            lane * 2 + 1
        } else {
            continue;
        };
        mask &= !(1 << bit);
    }
    mask
}

#[cfg(test)]
mod tests;
