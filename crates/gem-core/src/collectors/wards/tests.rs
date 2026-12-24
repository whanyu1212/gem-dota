use super::*;
use crate::proto::{
    CDemoClassInfo, CDemoSendTables, CsvcMsgCreateStringTable, CsvcMsgFlattenedSerializer,
    CsvcMsgPacketEntities, CsvcMsgServerInfo, ProtoFlattenedSerializerFieldT,
    ProtoFlattenedSerializerT, c_demo_class_info::ClassT,
};
use crate::schema::{FieldPath, FieldState, FieldValue, SendTableSchema, parse_send_tables};
use prost::Message;

fn ward_schema() -> SendTableSchema {
    let flat = CsvcMsgFlattenedSerializer {
        symbols: [
            "Ward",
            "uint32",
            "m_lifeState",
            "m_iTeamNum",
            "m_hOwnerEntity",
            "OwnedUnit",
            "m_nPlayerID",
            "m_iPlayerOwnerID",
            "int32",
            "m_iPlayerID",
            "m_pEntity",
            "Identity*",
            "Identity",
            "m_nameStringTableIndex",
            "m_nameStringableIndex",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect(),
        serializers: [(0, vec![0, 1, 2]), (5, vec![3, 4, 5, 6]), (12, vec![7, 8])]
            .into_iter()
            .map(|(name, fields_index)| ProtoFlattenedSerializerT {
                serializer_name_sym: Some(name),
                fields_index,
                ..Default::default()
            })
            .collect(),
        fields: [
            (2, 1, None),
            (3, 1, None),
            (4, 1, None),
            (6, 8, None),
            (7, 8, None),
            (9, 8, None),
            (10, 11, Some(12)),
            (13, 8, None),
            (14, 8, None),
        ]
        .into_iter()
        .map(|(name, ty, nested)| ProtoFlattenedSerializerFieldT {
            var_name_sym: Some(name),
            var_type_sym: Some(ty),
            field_serializer_name_sym: nested,
            ..Default::default()
        })
        .collect(),
        ..Default::default()
    };
    let packet = CDemoSendTables {
        data: Some(flat.encode_length_delimited_to_vec()),
    };
    parse_send_tables(&packet.encode_to_vec(), 7000, &[]).unwrap()
}

const OBSERVER: &str = "CDOTA_NPC_Observer_Ward";
const SENTRY: &str = "CDOTA_NPC_Observer_Ward_TrueSight";

fn ward(manager: &EntityManager, class: &str, index: u32) -> Entity {
    Entity {
        index,
        serial: 1,
        active: true,
        class_id: 1,
        serializer: manager.schema().serializer_id("Ward"),
        class_name: class.into(),
        state: FieldState::new(),
    }
}

fn set(entity: &mut Entity, path: &[i32], value: i64) {
    entity
        .state
        .set(
            &FieldPath::try_from(path).unwrap(),
            FieldValue::Signed(value),
        )
        .unwrap();
}

fn death(tick: u32, target: &str, attacker: &str, source: &str) -> CombatLogEntry {
    CombatLogEntry {
        tick,
        log_type: CombatLogType::Death,
        target_name: target.into(),
        attacker_name: attacker.into(),
        damage_source_name: source.into(),
        ..Default::default()
    }
}

#[test]
fn retains_live_recycled_updates() {
    let manager = EntityManager::new(ward_schema());
    let mut collector = WardCollector::default();
    let mut ward = ward(&manager, OBSERVER, 9);
    let life_state = FieldPath::try_from(&[0][..]).unwrap();
    for (index, value) in [(1, 3), (2, 16_389)] {
        let field = FieldPath::try_from(&[index][..]).unwrap();
        ward.state.set(&field, FieldValue::Unsigned(value)).unwrap();
    }

    collector.on_entity(1, &manager, None, &ward, EntityOp::CREATED_ENTERED);
    collector.on_entity(2, &manager, None, &ward, EntityOp::UPDATED);
    ward.state
        .set(&life_state, FieldValue::Unsigned(1))
        .unwrap();
    collector.on_entity(3, &manager, None, &ward, EntityOp::UPDATED);
    ward.state
        .set(&life_state, FieldValue::Unsigned(0))
        .unwrap();
    collector.on_entity(4, &manager, None, &ward, EntityOp::DELETED_LEFT);
    ward.serial = 2;
    ward.class_name = "CDOTA_NPC_Observer_Ward_TrueSight".into();
    collector.on_entity(5, &manager, None, &ward, EntityOp::UPDATED);
    collector.on_entity(5, &manager, None, &ward, EntityOp::UPDATED_ENTERED);
    ward.active = false;
    collector.on_entity(6, &manager, None, &ward, EntityOp::LEFT);

    let rows: Vec<_> = collector
        .observations
        .iter()
        .map(|ward| (ward.tick, ward.serial, ward.op, ward.ward_type))
        .collect();
    assert_eq!(
        rows,
        [
            (1, 1, EntityOp::CREATED_ENTERED, WardType::Observer),
            (5, 2, EntityOp::UPDATED, WardType::Sentry),
            (5, 2, EntityOp::UPDATED_ENTERED, WardType::Sentry),
            (6, 2, EntityOp::LEFT, WardType::Sentry),
        ]
    );
    assert!(collector.observations.iter().all(|ward| {
        ward.index == 9
            && ward.team == Some(3)
            && ward.owner_handle == Some(16_389)
            && ward.position.is_none()
    }));
    let (_, events) = collector.finish();
    assert_eq!(
        events
            .iter()
            .map(|event| (
                event.tick,
                event.ward_type,
                event.team,
                event.x,
                event.y,
                event.left_player_id
            ))
            .collect::<Vec<_>>(),
        [
            (1, WardType::Observer, 3, None, None, None),
            (5, WardType::Sentry, 3, None, None, None)
        ]
    );
}

#[test]
fn pairs_deaths_in_order() {
    let manager = EntityManager::new(ward_schema());
    let mut collector = WardCollector::default();
    let mut wards = [
        ward(&manager, OBSERVER, 1),
        ward(&manager, SENTRY, 2),
        ward(&manager, OBSERVER, 3),
    ];
    for entity in &wards {
        collector.on_entity(20, &manager, None, entity, EntityOp::CREATED_ENTERED);
    }
    for entity in &mut wards {
        set(entity, &[0], 1);
        collector.on_entity(25, &manager, None, entity, EntityOp::UPDATED);
    }
    let obs = "npc_dota_observer_wards";
    let sentry = "npc_dota_sentry_wards";
    for entry in [
        death(25, sentry, "hero", ""),
        death(25, obs, obs, "owner"),
        death(26, obs, "late", "late"),
    ] {
        collector.on_combat_log(&entry);
    }
    set(&mut wards[0], &[0], 0);
    collector.on_entity(26, &manager, None, &wards[0], EntityOp::UPDATED);
    set(&mut wards[0], &[0], 1);
    collector.on_entity(27, &manager, None, &wards[0], EntityOp::UPDATED);
    let (_, events) = collector.finish();
    let results: Vec<_> = events
        .iter()
        .map(|event| {
            (
                event.expires_tick,
                event.killed_tick,
                event.killer.as_str(),
                event.left_attacker.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        results,
        [
            (Some(25), None, "", Some("owner")),
            (None, Some(25), "hero", Some("dota_unknown")),
            (None, Some(25), "", None),
            (None, Some(27), "late", Some("late")),
        ]
    );
    assert!(
        events
            .iter()
            .all(|event| event.player_id == -1 && event.left_player_id == Some(-1))
    );
}

#[test]
fn classifies_lifespan_boundary() {
    let manager = EntityManager::new(ward_schema());
    for (class, lifespan) in [(OBSERVER, 10_800), (SENTRY, 12_600)] {
        for grace in [30, 31] {
            let mut collector = WardCollector::default();
            let mut entity = ward(&manager, class, 1);
            collector.on_entity(55, &manager, None, &entity, EntityOp::CREATED_ENTERED);
            set(&mut entity, &[0], 1);
            let tick = 55 + lifespan - grace;
            collector.on_entity(tick, &manager, None, &entity, EntityOp::UPDATED);
            let (_, events) = collector.finish();
            assert_eq!(events[0].expires_tick, (grace == 30).then_some(tick));
            assert_eq!(events[0].killed_tick, (grace == 31).then_some(tick));
        }
    }
}

fn owned_unit_placements(observe_later_hero: bool) -> Vec<WardEvent> {
    let mut manager = EntityManager::new(ward_schema());
    let mut tables = StringTables::default();
    tables
        .create(&CsvcMsgCreateStringTable {
            name: Some("instancebaseline".into()),
            num_entries: Some(2),
            // Empty field-path lists for class IDs 0 and 1.
            string_data: Some(vec![0x83, 1, 0x18, 0, 0x20, 0x60, 0x31, 0, 3, 0, 4, 0]),
            ..Default::default()
        })
        .unwrap();
    manager
        .on_server_info(&CsvcMsgServerInfo {
            max_classes: Some(1),
            ..Default::default()
        })
        .unwrap();
    manager.on_class_info(
        &CDemoClassInfo {
            classes: vec![ClassT {
                class_id: Some(1),
                network_name: Some("OwnedUnit".into()),
                ..Default::default()
            }],
        },
        &tables,
    );
    // Slot zero, serial one, direct player ID -1 and owning player ID 3.
    let wire = 0x380_u64 | (1 << 36) | (1 << 38) | (6 << 46);
    manager
        .on_packet_entities(
            &CsvcMsgPacketEntities {
                updated_entries: Some(1),
                legacy_is_delta: Some(true),
                entity_data: Some(wire.to_le_bytes().to_vec()),
                ..Default::default()
            },
            |_, _| {},
        )
        .unwrap();

    let mut collector = WardCollector::default();
    let mut entity = ward(&manager, OBSERVER, 5);
    set(&mut entity, &[2], 1 << 14);
    collector.on_entity(
        10,
        &manager,
        Some(&tables),
        &entity,
        EntityOp::CREATED_ENTERED,
    );
    set(&mut entity, &[0], 1);
    set(&mut entity, &[2], 2 << 14);
    collector.on_entity(20, &manager, Some(&tables), &entity, EntityOp::UPDATED);

    if !observe_later_hero {
        return collector.finish().1;
    }

    let mut hero = ward(&manager, "CDOTA_Unit_Hero_ShadowDemon", 6);
    hero.serializer = manager.schema().serializer_id("OwnedUnit");
    set(&mut hero, &[0], -1);
    set(&mut hero, &[2], 3);
    set(&mut hero, &[3, 1], 0);
    collector.on_entity(21, &manager, Some(&tables), &hero, EntityOp::UPDATED);
    // Table lookup becomes available after the fallback name was observed.
    tables
        .create(&CsvcMsgCreateStringTable {
            name: Some("EntityNames".into()),
            num_entries: Some(1),
            string_data: Some(vec![0x8b, 1, 0]), // Literal name "1" at index zero.
            ..Default::default()
        })
        .unwrap();
    collector.on_entity(22, &manager, Some(&tables), &hero, EntityOp::UPDATED);
    let mut illusion = ward(&manager, "CDOTA_Unit_Hero_Lina", 7);
    illusion.serializer = hero.serializer;
    set(&mut illusion, &[1], 3);
    collector.on_entity(23, &manager, Some(&tables), &illusion, EntityOp::UPDATED);
    collector.finish().1
}

#[test]
fn backfills_owned_unit_placer() {
    let events = owned_unit_placements(true);
    assert_eq!(
        (
            events[0].player_id,
            events[0].placer.as_str(),
            events[0].left_player_id
        ),
        (3, "1", Some(-1))
    );
}

#[test]
fn later_hero_identity_does_not_rewrite_ward_history() {
    use crate::world::{StateConfig, StateIndex, StateInputs, StateLayers};

    let build = |wards: &[WardEvent]| {
        StateIndex::build(
            StateConfig::try_new(StateLayers::WARDS).unwrap(),
            Default::default(),
            StateInputs {
                wards,
                ..Default::default()
            },
        )
    };
    let prefix = build(&owned_unit_placements(false));
    let full = build(&owned_unit_placements(true));
    let active = full.at_tick(10).wards;
    assert_eq!(active, prefix.at_tick(10).wards);
    assert_eq!(active[0].player_id, 3);
    assert!(active[0].placer.is_empty());
    assert!(full.at_tick(20).wards.is_empty());

    let page = full
        .export_page("wards", 0, StateLayers::WARDS, false)
        .unwrap();
    assert_eq!(page.rows, 1);
    let placer = page.columns.iter().find(|c| c.name == "placer").unwrap();
    assert_eq!(placer.validity[0] & 1, 1);
    assert!(placer.values.is_empty());
}
