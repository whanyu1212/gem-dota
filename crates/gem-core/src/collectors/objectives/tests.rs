use super::*;
use crate::proto::{CdotaUserMsgChatEvent, DotaChatMessage::*};
use crate::replay::ReplayMessage;
use crate::schema::{FieldState, FieldValue};

fn death(tick: u32, target: &str) -> CombatLogEntry {
    CombatLogEntry {
        tick,
        log_type: CombatLogType::Death,
        target_name: target.to_owned(),
        attacker_name: "summon".to_owned(),
        damage_source_name: "hero".to_owned(),
        attacker_team: Some(3),
        ..Default::default()
    }
}

fn chat(tick: u32, kind: DotaChatMessage, player: Option<i32>, value: Option<u32>) -> ChatEvent {
    ChatEvent {
        tick,
        tick_start_raw_s: None,
        message: ReplayMessage {
            decoded: CdotaUserMsgChatEvent {
                r#type: Some(kind as i32),
                playerid_1: player,
                value,
                ..Default::default()
            },
            payload: Vec::new(),
        },
    }
}

fn entity(manager: &EntityManager, name: &str, index: u32) -> Entity {
    Entity {
        index,
        serial: 1,
        class_id: 1,
        serializer: manager.schema().serializer_id(name),
        active: true,
        class_name: name.into(),
        state: FieldState::new(),
    }
}

#[test]
fn attributes_building_and_courier_deaths() {
    let mut collector = ObjectiveCollector::default();
    for (team, side) in [(2, "goodguys"), (3, "badguys")] {
        for structure in ["tower1_top", "melee_rax_mid", "range_rax_bot"] {
            let name = format!("npc_dota_{side}_{structure}");
            let mut entry = death(20, &name);
            entry.attacker_team = Some(if team == 2 { 3 } else { 0 });
            collector.on_combat_log(&entry);
        }
    }
    collector.on_combat_log(&death(25, "npc_dota_courier_radiant"));
    collector.on_combat_log(&death(26, "npc_dota_hero_axe"));
    collector.on_combat_log(&CombatLogEntry {
        log_type: CombatLogType::Damage,
        ..death(27, "npc_dota_roshan")
    });
    let records = collector.finish();
    assert!(records.roshan_kills.is_empty());
    assert_eq!(records.tower_kills.len(), 2);
    assert_eq!(
        records.tower_kills[0],
        TowerKill {
            tick: 20,
            team: 2,
            killer: "summon".into(),
            killer_source: "hero".into(),
            tower_name: "npc_dota_goodguys_tower1_top".into(),
            killer_team: Some(3),
        }
    );
    assert_eq!(records.tower_kills[1].killer_team, None);
    assert_eq!(records.tower_kills[1].team, 3);
    assert_eq!(
        records
            .barracks_kills
            .iter()
            .map(|b| (b.team, b.barracks_name.as_str()))
            .collect::<Vec<_>>(),
        [
            (2, "npc_dota_goodguys_melee_rax_mid"),
            (2, "npc_dota_goodguys_range_rax_bot"),
            (3, "npc_dota_badguys_melee_rax_mid"),
            (3, "npc_dota_badguys_range_rax_bot"),
        ]
    );
    assert_eq!(
        records.courier_deaths,
        [CourierDeath {
            tick: 25,
            killer: "summon".into(),
            killer_source: "hero".into()
        }]
    );
}

#[test]
fn preserves_chat_attribution() {
    let mut collector = ObjectiveCollector::default();
    for (kind, player, value) in [
        (ChatMessageAegis, Some(2), None),
        (ChatMessageAegisStolen, Some(9), None),
        (ChatMessageDeniedAegis, None, None),
        (ChatMessageShrineKilled, None, Some(3)),
        (ChatMessageShrineKilled, None, None),
        (ChatMessageInvalid, None, None),
    ] {
        collector.on_chat_event(&chat(3, kind, player, value));
    }
    let records = collector.finish();
    assert_eq!(
        records
            .aegis_events
            .iter()
            .map(|e| (e.tick, e.player_id, e.event_type))
            .collect::<Vec<_>>(),
        [(3, 2, "pickup"), (3, 9, "stolen"), (3, -1, "denied")]
    );
    assert_eq!(
        records.shrine_kills,
        [
            ShrineKill { tick: 3, team: 3 },
            ShrineKill { tick: 3, team: 0 }
        ]
    );
}

#[test]
fn pairs_each_tormentor_once() {
    let mut collector = ObjectiveCollector::default();
    let miniboss = |tick| death(tick, "npc_dota_miniboss");
    let event = |tick, id| chat(tick, ChatMessageMinibossKill, id, None);
    collector.on_chat_event(&event(1, Some(4)));
    collector.on_chat_event(&event(2, None));
    collector.on_combat_log(&miniboss(92)); // First stale, second exactly 90 ticks.
    collector.on_combat_log(&miniboss(92));
    collector.on_combat_log(&miniboss(92));
    collector.on_chat_event(&event(182, Some(3))); // Newest unpaired kill first.
    collector.on_chat_event(&event(182, Some(7)));
    collector.on_chat_event(&event(200, Some(8)));
    collector.on_combat_log(&miniboss(201));
    collector.on_combat_log(&miniboss(300));
    let records = collector.finish();
    assert_eq!(
        records
            .tormentor_kills
            .iter()
            .map(|k| (k.kill_number, k.killer_player_id))
            .collect::<Vec<_>>(),
        [(1, -1), (2, 7), (3, 3), (4, 8), (5, -1)]
    );
    assert!(
        records
            .tormentor_kills
            .iter()
            .all(|k| k.drops.is_empty() && k.killer_team == Some(3))
    );
}

#[test]
fn snapshots_new_roshan_items() {
    let manager = EntityManager::new(Default::default());
    let mut collector = ObjectiveCollector::default();
    let banner = entity(&manager, "CDOTA_Item_Roshans_Banner", 3);
    let cheese = entity(&manager, "CDOTA_Item_Cheese", 4);
    let aegis = entity(&manager, "CDOTA_Item_Aegis", 5);
    let shard = entity(&manager, "CDOTA_Item_RefresherOrb_Shard", 6);
    collector.on_entity(0, &manager, &banner, EntityOp::UPDATED_ENTERED);
    collector.on_entity(2, &manager, &aegis, EntityOp::CREATED);
    collector.on_combat_log(&death(5, "npc_dota_roshan"));
    collector.on_entity(5, &manager, &shard, EntityOp::CREATED);
    collector.on_entity(6, &manager, &banner, EntityOp::UPDATED);
    collector.on_entity(7, &manager, &aegis, EntityOp::DELETED);
    collector.on_entity(8, &manager, &aegis, EntityOp::UPDATED_ENTERED);
    collector.on_entity(9, &manager, &cheese, EntityOp::CREATED);
    collector.on_combat_log(&death(10, "npc_dota_roshan"));
    collector.on_entity(11, &manager, &cheese, EntityOp::CREATED);
    collector.on_entity(11, &manager, &shard, EntityOp::CREATED);
    collector.on_entity(12, &manager, &cheese, EntityOp::DELETED_LEFT);
    collector.on_combat_log(&death(15, "npc_dota_roshan"));
    collector.on_combat_log(&death(20, "npc_dota_roshan"));
    let records = collector.finish();
    assert_eq!(
        records
            .roshan_kills
            .iter()
            .map(|k| (k.kill_number, k.drops.as_slice()))
            .collect::<Vec<_>>(),
        [
            (1, &["aegis", "banner"][..]),
            (2, &["aegis", "cheese"]),
            (3, &["refresher_shard"]),
            (4, &[]),
        ]
    );
}

#[test]
fn detects_recycled_banner_plants() {
    let manager = fixture::manager();
    let mut collector = ObjectiveCollector::default();
    let mut banner = entity(&manager, "CDOTA_Unit_Roshans_Banner", 10);
    fixture::set(&mut banner, &[1], FieldValue::Unsigned(3));
    fixture::set(&mut banner, &[2], FieldValue::Unsigned(1 << 14 | 2));
    collector.on_entity(1, &manager, &banner, EntityOp::UPDATED);
    collector.on_entity(2, &manager, &banner, EntityOp::CREATED);
    collector.on_entity(2, &manager, &banner, EntityOp::DELETED);
    collector.on_entity(2, &manager, &banner, EntityOp::CREATED);
    collector.on_entity(3, &manager, &banner, EntityOp::DELETED_LEFT);
    fixture::set(&mut banner, &[0], FieldValue::Unsigned(0));
    fixture::set(&mut banner, &[2], FieldValue::Unsigned(2 << 14 | 2));
    collector.on_entity(4, &manager, &banner, EntityOp::UPDATED_ENTERED);
    collector.on_entity(5, &manager, &banner, EntityOp::UPDATED);
    assert_eq!(
        collector.finish().banner_plants,
        [
            BannerPlant {
                tick: 2,
                team: 3,
                player_id: 7,
                x: None,
                y: None
            },
            BannerPlant {
                tick: 4,
                team: 3,
                player_id: -1,
                x: None,
                y: None
            },
        ]
    );
}

#[test]
fn retains_last_alive_inventories() {
    let manager = fixture::manager();
    let mut collector = ObjectiveCollector::default();
    collector.on_schema(manager.schema());
    let mut first = entity(&manager, "CDOTA_Unit_Miniboss", 10);
    let mut second = entity(&manager, "CDOTA_Unit_Miniboss", 11);
    for unit in [&mut first, &mut second] {
        fixture::set(unit, &[0], FieldValue::Unsigned(0));
        fixture::set(unit, &[1, 0], FieldValue::Unsigned(1 << 14));
        fixture::set(unit, &[1, 6], FieldValue::Unsigned(1 << 14 | 2)); // Other class.
    }
    fixture::set(&mut second, &[1, 24], FieldValue::Unsigned(1 << 14 | 1));
    for unit in [&first, &second] {
        collector.on_entity(2, &manager, unit, EntityOp::CREATED);
    }
    for unit in [&mut second, &mut first] {
        fixture::set(unit, &[1, 0], FieldValue::Unsigned(0xffffff));
        fixture::set(unit, &[0], FieldValue::Unsigned(1));
        collector.on_entity(3, &manager, unit, EntityOp::UPDATED);
        collector.on_entity(3, &manager, unit, EntityOp::DELETED_LEFT);
    }
    for tick in [3, 4, 5] {
        collector.on_combat_log(&death(tick, "npc_dota_miniboss"));
    }
    let records = collector.finish();
    assert_eq!(
        records.tormentor_kills[0].drops,
        ["aghanims_shard", "horn_of_battle_greater"]
    );
    assert_eq!(records.tormentor_kills[1].drops, ["horn_of_battle_greater"]);
    assert!(records.tormentor_kills[2].drops.is_empty());
}

mod fixture;
