use super::*;
use crate::collectors::objectives::ObjectiveCollector;
use crate::proto::{CMatchPlayerPermanentBuff, c_msg_dota_match::Player};
use crate::state::combat_log::{CombatLogEntry, CombatLogType};

fn deaths(names: &[&str]) -> ObjectiveRecords {
    let mut collector = ObjectiveCollector::default();
    for &name in names {
        collector.on_combat_log(&CombatLogEntry {
            log_type: CombatLogType::Death,
            target_name: name.to_owned(),
            ..Default::default()
        });
    }
    collector.finish()
}

#[test]
fn reconstructs_building_masks() {
    let objectives = deaths(&[
        "npc_dota_goodguys_tower1_top",
        "npc_dota_goodguys_tower1_top",
        "npc_dota_goodguys_tower3_bot",
        "npc_dota_goodguys_tower4",
        "npc_dota_goodguys_tower4",
        "npc_dota_goodguys_tower4",
        "npc_dota_badguys_tower2_mid",
        "npc_dota_badguys_tower4",
        "npc_dota_badguys_tower3_unknown",
        "npc_dota_goodguys_range_rax_top",
        "npc_dota_badguys_melee_rax_mid",
        "npc_dota_badguys_range_rax_mid",
        "npc_dota_badguys_range_rax_bot",
    ]);
    assert_eq!(
        postgame_records(&objectives, None).building_status,
        BuildingStatus {
            tower_status_radiant: 254,
            tower_status_dire: 1519,
            barracks_status_radiant: 61,
            barracks_status_dire: 19,
        }
    );
}

#[test]
fn overlays_complete_tower_pairs() {
    let objectives = deaths(&[
        "npc_dota_goodguys_tower4",
        "npc_dota_goodguys_melee_rax_bot",
    ]);
    for (tower_status, expected) in [
        (vec![], [1535, 2047]),
        (vec![0], [1535, 2047]),
        (vec![0, 1023, 31], [0, 1023]),
    ] {
        let details = CMsgDotaMatch {
            tower_status,
            barracks_status: vec![47, 47],
            ..Default::default()
        };
        let status = postgame_records(&objectives, Some(&details)).building_status;
        assert_eq!(
            [status.tower_status_radiant, status.tower_status_dire],
            expected
        );
        assert_eq!(
            [status.barracks_status_radiant, status.barracks_status_dire],
            [47, 63]
        );
    }
}

fn player(slot: Option<u32>, ids: &[Option<u32>]) -> Player {
    Player {
        player_slot: slot,
        permanent_buffs: ids
            .iter()
            .map(|&id| CMatchPlayerPermanentBuff {
                permanent_buff: id,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }
}

#[test]
fn preserves_player_buff_presence() {
    let objectives = ObjectiveRecords::default();
    assert_eq!(
        postgame_records(&objectives, None).permanent_buffs,
        [None; 10]
    );
    let details = CMsgDotaMatch {
        players: vec![
            player(Some(0), &[None, Some(23), Some(12), Some(12)]),
            player(Some(1), &[Some(2)]),
            player(Some(1), &[]),
            player(Some(4), &[None, Some(0)]),
            player(Some(128), &[Some(2), Some(1)]),
            player(Some(132), &[Some(1)]),
            player(None, &[]),
            player(Some(5), &[Some(12)]),
            player(Some(133), &[Some(12)]),
        ],
        ..Default::default()
    };
    let flags = postgame_records(&objectives, Some(&details)).permanent_buffs;
    let values =
        flags.map(|slot| slot.map(|f| (f.aghanims_scepter, f.aghanims_shard, f.moonshard)));
    assert_eq!(
        values,
        [
            Some((0, 1, 0)),
            Some((0, 0, 0)),
            None,
            None,
            Some((0, 0, 0)),
            Some((1, 0, 1)),
            None,
            None,
            None,
            Some((0, 0, 1)),
        ]
    );
}
