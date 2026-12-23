use super::*;
use crate::binary::test_bits::Bits;
use crate::collectors::EntityCollectors;
use crate::proto::{
    CDemoClassInfo, CDemoSendTables, CsvcMsgCreateStringTable, CsvcMsgFlattenedSerializer,
    CsvcMsgPacketEntities, CsvcMsgServerInfo, ProtoFlattenedSerializerFieldT,
    ProtoFlattenedSerializerT, c_demo_class_info::ClassT,
};
use crate::replay::{Replay, ReplayObserver};
use crate::schema::parse_send_tables;
use crate::state::entities::{EntityError, EntityManager};
use prost::Message;

fn reading(hp: i64, life: i64) -> Option<Reading> {
    Some(Reading {
        health: Some(hp),
        life_state: Some(life),
        ..Default::default()
    })
}

fn fort() -> BuildingHistory {
    BuildingHistory {
        handle: 42,
        kind: BuildingKind::Ancient,
        changes: vec![],
        destroyed_tick: None,
    }
}

#[test]
fn same_tick_correction_does_not_destroy_or_refresh() {
    let mut h = fort();
    h.observe(2, reading(10, 0));
    h.observe(3, reading(0, 0));
    h.observe(3, reading(10, 0));
    h.observe(4, reading(0, 0));
    h.observe(5, reading(0, 2));
    h.observe(6, None);
    assert_eq!(h.at_tick(1), None);
    let before = h.at_tick(3).unwrap();
    assert_eq!(
        (
            before.observed_tick,
            before.destroyed(),
            before.destroyed_tick
        ),
        (2, Some(false), None)
    );
    let zero = h.at_tick(4).unwrap();
    assert_eq!((zero.destroyed(), zero.life_state), (Some(true), Some(0)));
    let deleted = h.at_tick(6).unwrap();
    assert_eq!(
        (
            deleted.destroyed_tick,
            deleted.observed_tick,
            deleted.life_state
        ),
        (Some(4), 5, Some(2))
    );
}

#[test]
fn late_name_and_missing_fields_are_not_backfilled() {
    let mut h = fort();
    h.observe(
        0,
        Some(Reading {
            life_state: Some(7),
            ..Default::default()
        }),
    );
    h.observe(
        2,
        Some(Reading {
            name: Some("dota_goodguys_fort".into()),
            ..Default::default()
        }),
    );
    let early = h.at_tick(1).unwrap();
    assert_eq!(
        (early.name, early.life_state, early.health, early.position),
        (None, Some(7), None, None)
    );
    assert_eq!(early.destroyed_tick, None);
    assert_eq!(h.at_tick(0).unwrap().destroyed(), None);
    assert_eq!(
        h.at_tick(2).unwrap().name.as_deref(),
        Some("dota_goodguys_fort")
    );
}

#[test]
fn only_the_five_map_classes_are_supported() {
    for (class, kind) in [
        ("CDOTA_BaseNPC_Tower", "tower"),
        ("CDOTA_BaseNPC_Barracks", "barracks"),
        ("CDOTA_BaseNPC_Fort", "ancient"),
        ("CDOTA_Unit_Fountain", "fountain"),
        ("CDOTA_BaseNPC_Watch_Tower", "outpost"),
    ] {
        assert_eq!(BuildingKind::from_class(class).unwrap().as_str(), kind);
    }
    for class in [
        "CDOTA_BaseNPC_Filler",
        "CDOTA_BaseNPC_Effigy_Statue",
        "CDOTA_NPC_Lantern",
        "CDOTA_BaseNPC_XP_Fountain",
        "CDOTA_Unit_Underlord_Portal",
    ] {
        assert_eq!(BuildingKind::from_class(class), None);
    }
}

// A tower and an unrelated unit share a slot. Only health is in the test schema.
fn replay() -> Replay {
    let mut replay = Replay::default();
    let classes = ["CDOTA_BaseNPC_Tower", "Other"];
    let flat = CsvcMsgFlattenedSerializer {
        symbols: classes
            .into_iter()
            .chain(["m_iHealth", "uint32"])
            .map(str::to_owned)
            .collect(),
        serializers: (0..2)
            .map(|i| ProtoFlattenedSerializerT {
                serializer_name_sym: Some(i),
                fields_index: vec![0],
                ..Default::default()
            })
            .collect(),
        fields: vec![ProtoFlattenedSerializerFieldT {
            var_name_sym: Some(2),
            var_type_sym: Some(3),
            ..Default::default()
        }],
        ..Default::default()
    };
    let tables = CDemoSendTables {
        data: Some(flat.encode_length_delimited_to_vec()),
    };
    let mut manager =
        EntityManager::new(parse_send_tables(&tables.encode_to_vec(), 7000, &[]).unwrap());
    manager
        .on_server_info(&CsvcMsgServerInfo {
            max_classes: Some(2),
            ..Default::default()
        })
        .unwrap();
    let mut bits = Bits::default();
    for id in b"01" {
        bits.put(3, 3);
        bits.put(u32::from(*id), 16);
        bits.put(1, 1);
        bits.put(1, 17);
        bits.put(1, 8);
    }
    replay
        .string_tables
        .create(&CsvcMsgCreateStringTable {
            name: Some("instancebaseline".into()),
            num_entries: Some(2),
            string_data: Some(bits.bytes),
            ..Default::default()
        })
        .unwrap();
    manager.on_class_info(
        &CDemoClassInfo {
            classes: classes
                .into_iter()
                .enumerate()
                .map(|(i, n)| ClassT {
                    class_id: Some(i as i32),
                    network_name: Some(n.into()),
                    ..Default::default()
                })
                .collect(),
        },
        &replay.string_tables,
    );
    replay.entity_manager = Some(manager);
    replay
}

fn message(
    replay: &mut Replay,
    collectors: &mut EntityCollectors,
    (command, class, serial, hp): (u32, u32, u32, u32),
) {
    let mut bits = Bits::default();
    bits.put(1, 6);
    bits.put(command, 2);
    if command == 2 {
        bits.put(class, 2);
        bits.put(serial, 17);
        bits.put(0, 8);
    }
    if command == 0 || command == 2 {
        bits.put(0, 1); // PlusOne
        bits.put(1, 2); // Finish
        bits.put(hp, 8);
    }
    replay
        .entity_manager
        .as_mut()
        .unwrap()
        .try_on_packet_entities(
            &CsvcMsgPacketEntities {
                updated_entries: Some(1),
                legacy_is_delta: Some(true),
                entity_data: Some(bits.bytes),
                ..Default::default()
            },
            |manager, e, op, displaced| {
                let state = EntityReplayState {
                    tick: replay.tick,
                    clock: &replay.clock,
                    manager,
                    string_tables: &replay.string_tables,
                };
                collectors.on_entity_in_replay(state, e, op, displaced);
                Ok::<_, EntityError>(())
            },
        )
        .unwrap();
}

#[test]
fn zero_before_removal_in_one_packet_survives() {
    for removal in [(3, 0, 0, 0), (2, 1, 2, 99), (1, 0, 0, 0)] {
        let mut replay = replay();
        let mut collectors = EntityCollectors::new([], 1).with_building_state();
        collectors.on_schema(replay.entity_manager.as_ref().unwrap().schema());
        message(&mut replay, &mut collectors, (2, 0, 1, 50));
        collectors.on_packet_end(&replay);
        replay.tick = 1;
        message(&mut replay, &mut collectors, (0, 0, 0, 0));
        message(&mut replay, &mut collectors, removal);
        collectors.on_packet_end(&replay);
        let tracker = collectors.building_tracker.unwrap();
        let history = &tracker.histories[0];
        assert_eq!(history.at_tick(0).unwrap().destroyed_tick, None);
        let after = history.at_tick(2).unwrap();
        assert_eq!((after.health, after.destroyed_tick), (Some(0), Some(1)));
    }
}

#[test]
fn dormancy_reentry_serial_reuse_and_displacement_are_distinct() {
    let mut replay = replay();
    let mut collectors = EntityCollectors::new([], 1).with_building_state();
    collectors.on_schema(replay.entity_manager.as_ref().unwrap().schema());
    // Create, leave, re-enter, replace, displace, create, destroy, delete.
    for (tick, (command, class, serial, hp)) in [
        (2, 0, 1, 50),
        (1, 0, 0, 0),
        (0, 0, 0, 40),
        (2, 0, 2, 60),
        (2, 1, 3, 99),
        (2, 0, 4, 70),
        (0, 0, 0, 0),
        (3, 0, 0, 0),
    ]
    .into_iter()
    .enumerate()
    {
        replay.tick = tick as u32;
        message(&mut replay, &mut collectors, (command, class, serial, hp));
        collectors.on_packet_end(&replay);
    }
    let tracker = collectors.building_tracker.unwrap();
    let view = |tick| {
        tracker
            .histories
            .iter()
            .filter_map(|h| h.at_tick(tick))
            .map(|b| (b.handle, b.health, b.destroyed_tick))
            .collect::<Vec<_>>()
    };
    assert_eq!(view(0), [(16385, Some(50), None)]);
    assert!(view(1).is_empty());
    assert_eq!(view(2), [(16385, Some(40), None)]);
    assert_eq!(view(3), [(32769, Some(60), None)]);
    assert!(view(4).is_empty());
    assert_eq!(view(5), [(65537, Some(70), None)]);
    assert_eq!(view(7), [(65537, Some(0), Some(6))]);
}

#[test]
fn map_labels_require_recognized_names_and_tier_uses_the_observed_level() {
    let labels = |kind, name: &str, level| {
        let mut history = BuildingHistory { kind, ..fort() };
        history.observe(
            1,
            Some(Reading {
                name: Some(name.into()),
                level,
                ..Default::default()
            }),
        );
        history.at_tick(1).unwrap()
    };

    let tower = |name, level| labels(BuildingKind::Tower, name, level);
    let mid = tower("dota_goodguys_tower1_mid", None);
    assert_eq!(
        (mid.lane, mid.tier, mid.tier4_side),
        (Some("mid"), None, None)
    );
    let base = tower("dota_badguys_tower4_top", Some(4));
    assert_eq!(
        (base.lane, base.tier, base.tier4_side),
        (None, Some(4), Some("top"))
    );
    for name in [
        "other_tower1_mid",
        "dota_goodguys_tower5_top",
        "dota_badguys_tower4_mid",
    ] {
        let unknown = tower(name, Some(5));
        assert_eq!(
            (unknown.lane, unknown.tier, unknown.tier4_side),
            (None, None, None)
        );
    }

    let racks = |name| labels(BuildingKind::Barracks, name, None);
    for (name, kind) in [
        ("good_rax_melee_bot", "melee"),
        ("bad_rax_range_bot", "ranged"),
    ] {
        let b = racks(name);
        assert_eq!((b.lane, b.barracks_type), (Some("bot"), Some(kind)));
    }
    for name in [
        "other_rax_melee_top",
        "bad_rax_melee",
        "good_rax_other_side",
    ] {
        let b = racks(name);
        assert_eq!((b.lane, b.barracks_type), (None, None));
    }
}
