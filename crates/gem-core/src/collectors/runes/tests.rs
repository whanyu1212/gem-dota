use super::*;
use crate::proto::CdotaUserMsgChatEvent;
use crate::replay::ReplayMessage;
use crate::schema::FieldState;

#[test]
fn tracks_recycled_slots() {
    let manager = EntityManager::new(Default::default());
    let mut collector = RuneCollector::default();
    let mut entity = Entity {
        index: 5,
        serial: 1,
        class_id: 1,
        serializer: None,
        active: true,
        class_name: "CDOTA_Item_RuneSpawner".into(),
        state: FieldState::new(),
    };
    collector.on_entity(5, &manager, &entity, EntityOp::CREATED_ENTERED);
    entity.class_name = "CDOTA_Item_Rune".into();
    collector.on_entity(10, &manager, &entity, EntityOp::CREATED_ENTERED);
    collector.on_entity(20, &manager, &entity, EntityOp::LEFT);
    collector.on_entity(40, &manager, &entity, EntityOp::UPDATED_ENTERED);
    collector.on_entity(50, &manager, &entity, EntityOp::DELETED_LEFT);
    collector.on_entity(60, &manager, &entity, EntityOp::UPDATED_ENTERED);
    let records = collector.finish(&[]);
    assert_eq!(records.len(), 2);
    assert_eq!(
        (
            records[0].spawn_tick,
            records[0].end_tick,
            records[0].outcome
        ),
        (10, Some(50), RuneOutcome::NotTaken)
    );
    assert_eq!(
        (
            records[1].spawn_tick,
            records[1].rune_type,
            records[1].outcome
        ),
        (60, -1, RuneOutcome::StillThere)
    );
    assert_eq!((records[1].x, records[1].y), (None, None));
}

fn removed(spawn_tick: u32, end_tick: u32, rune_type: i64) -> Rune {
    Rune {
        spawn_tick,
        end_tick: Some(end_tick),
        rune_type,
        x: None,
        y: None,
        outcome: RuneOutcome::NotTaken,
        player_id: None,
        used_tick: None,
    }
}

fn event(tick: u32, kind: DotaChatMessage, player: i32, rune_type: u32) -> ChatEvent {
    ChatEvent {
        tick,
        tick_start_raw_s: None,
        message: ReplayMessage {
            decoded: CdotaUserMsgChatEvent {
                r#type: Some(kind as i32),
                playerid_1: Some(player),
                value: Some(rune_type),
                ..Default::default()
            },
            payload: vec![],
        },
    }
}

#[test]
fn pairs_stacked_removals() {
    use DotaChatMessage::{ChatMessageRuneDeny as Deny, ChatMessageRunePickup as Pickup};
    let collector = RuneCollector {
        runes: vec![
            removed(1, 100, 5),
            removed(2, 102, 5),
            removed(3, 200, 5),
            removed(4, 200, 5),
            removed(5, 300, 5),
            removed(6, 301, 5),
            removed(7, 400, 5),
            removed(8, 500, 0),
        ],
        ..Default::default()
    };
    let records = collector.finish(&[
        event(104, Deny, 4, 5),
        event(102, Pickup, 3, 5), // maximizing pair count takes priority
        event(200, Pickup, 6, 5), // tied removals: pair with the later spawn
        event(300, Pickup, 1, 5), // smaller gap takes priority over later spawn
        event(399, Pickup, 2, 5),
        event(401, Deny, 7, 5),   // tied chats: pick the later one
        event(503, Pickup, 8, 0), // just outside the window
    ]);
    let result: Vec<_> = records.iter().map(|r| (r.player_id, r.outcome)).collect();
    use RuneOutcome::{Denied, NotTaken, PickedUp};
    assert_eq!(
        result,
        [
            (Some(3), PickedUp),
            (Some(4), Denied),
            (None, NotTaken),
            (Some(6), PickedUp),
            (Some(1), PickedUp),
            (None, NotTaken),
            (Some(7), Denied),
            (None, NotTaken)
        ]
    );
}

#[test]
fn uses_latest_matching_bottle() {
    use DotaChatMessage::{ChatMessageRuneBottle as Bottle, ChatMessageRunePickup as Pickup};
    let collector = RuneCollector {
        runes: vec![
            removed(1, 30, 0),
            removed(2, 40, 0),
            removed(3, 40, 0),
            removed(4, 50, 5),
            removed(5, 60, 0),
        ],
        ..Default::default()
    };
    let records = collector.finish(&[
        event(30, Bottle, 1, 0),
        event(40, Bottle, 1, 0),
        event(40, Bottle, 1, 0),
        event(50, Bottle, 1, 5),
        event(60, Bottle, 2, 0),
        event(10, Pickup, 1, 0),
        event(80, Pickup, 1, 0),
        event(70, Pickup, 1, 0),
        event(90, Pickup, 1, 0),
    ]);
    assert!(records.iter().all(|r| r.outcome == RuneOutcome::Bottled));
    let uses: Vec<_> = records.iter().map(|r| r.used_tick).collect();
    assert_eq!(uses, [Some(90), Some(70), Some(80), None, None]);
}
