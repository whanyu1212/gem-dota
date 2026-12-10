use super::*;
use crate::proto::{
    CDemoClassInfo, CDemoSendTables, CsvcMsgCreateStringTable, CsvcMsgFlattenedSerializer,
    CsvcMsgPacketEntities, CsvcMsgServerInfo, ProtoFlattenedSerializerFieldT,
    ProtoFlattenedSerializerT, c_demo_class_info::ClassT,
};
use crate::schema::{FieldState, FieldValue, parse_send_tables};
use crate::state::string_table::StringTables;
use prost::Message;

fn manager() -> EntityManager {
    let symbols = [
        RULES_CLASS,
        "Rules",
        RESOURCE_CLASS,
        "Row",
        "m_pGameRules",
        "Rules*",
        "m_iActiveTeam",
        "m_BannedHeroes",
        "m_SelectedHeroes",
        "m_vecPlayerTeamData",
        "m_nSelectedHeroID",
        "m_hSelectedHero",
        "int32",
        "int32[14]",
        "int32[10]",
        "uint32",
    ];
    let serializer = |name, fields| ProtoFlattenedSerializerT {
        serializer_name_sym: Some(name),
        fields_index: fields,
        ..Default::default()
    };
    let field = |name, ty, nested| ProtoFlattenedSerializerFieldT {
        var_name_sym: Some(name),
        var_type_sym: Some(ty),
        field_serializer_name_sym: nested,
        ..Default::default()
    };
    let flat = CsvcMsgFlattenedSerializer {
        symbols: symbols.into_iter().map(String::from).collect(),
        serializers: vec![
            serializer(0, vec![0]),
            serializer(1, vec![1, 2, 3]),
            serializer(2, vec![4]),
            serializer(3, vec![5, 6]),
        ],
        fields: vec![
            field(4, 5, Some(1)),
            field(6, 12, None),
            field(7, 13, None),
            field(8, 14, None),
            field(9, 3, Some(3)),
            field(10, 12, None),
            field(11, 15, None),
        ],
        ..Default::default()
    };
    let tables = CDemoSendTables {
        data: Some(flat.encode_length_delimited_to_vec()),
    };
    EntityManager::new(parse_send_tables(&tables.encode_to_vec(), 7000, &[]).unwrap())
}

fn entity(manager: &EntityManager, class: &str) -> Entity {
    Entity {
        index: 0,
        serial: 0,
        class_id: 0,
        class_name: class.into(),
        serializer: manager.schema().serializer_id(class),
        active: true,
        state: FieldState::new(),
    }
}

fn set(entity: &mut Entity, indices: &[i32], value: i32) {
    let path = FieldPath::try_from(indices).unwrap();
    entity
        .state
        .set(&path, FieldValue::Signed(i64::from(value)))
        .unwrap();
}

// Install a fieldless hero at slot zero with serial one using a normal entity packet.
fn spawn_hero(manager: &mut EntityManager, class: &str) {
    let mut tables = StringTables::default();
    tables
        .create(&CsvcMsgCreateStringTable {
            name: Some("instancebaseline".into()),
            num_entries: Some(1),
            // Sequential index, literal key "1", no user data.
            string_data: Some(vec![0x8b, 0x01, 0x00]),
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
                network_name: Some(class.into()),
                ..Default::default()
            }],
        },
        &tables,
    );
    manager
        .on_packet_entities(
            &CsvcMsgPacketEntities {
                updated_entries: Some(1),
                legacy_is_delta: Some(true),
                // Create slot zero, class one, serial one, spawn group zero.
                entity_data: Some(vec![0x80, 0x03, 0, 0, 0]),
                ..Default::default()
            },
            |_, _| {},
        )
        .unwrap();
}

#[test]
fn retains_order_and_replacements() {
    let manager = manager();
    let mut collector = DraftCollector::new([(2, "npc_dota_hero_axe".into())]);
    collector.on_schema(manager.schema());
    let mut rules = entity(&manager, RULES_CLASS);
    set(&mut rules, &[0, 1, 13], 2);
    set(&mut rules, &[0, 2, 9], 2);
    set(&mut rules, &[0, 1, 0], -1);
    collector.on_entity(10, None, &manager, &rules, EntityOp::DELETED_LEFT);
    collector.on_entity(15, Some(15), &manager, &rules, EntityOp::CREATED_ENTERED);
    set(&mut rules, &[0, 0], 3);
    set(&mut rules, &[0, 1, 13], 9999);
    collector.on_entity(15, Some(15), &manager, &rules, EntityOp::UPDATED);
    set(&mut rules, &[0, 1, 13], 2);
    collector.on_entity(15, Some(15), &manager, &rules, EntityOp::LEFT);
    set(&mut rules, &[0, 2, 9], 5);
    collector.on_entity(16, Some(15), &manager, &rules, EntityOp::UPDATED_ENTERED);
    let events = collector.finish();
    let rows: Vec<_> = events
        .iter()
        .map(|e| {
            (
                e.tick,
                e.slot_index,
                e.is_pick,
                e.hero_id,
                e.hero_name.as_str(),
                e.team,
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            (15, 13, false, 2, "npc_dota_hero_axe", 0),
            (15, 9, true, 2, "npc_dota_hero_axe", 0),
            (15, 13, false, 9999, "", 3),
        ]
    );
}

#[test]
fn resolves_late_hero_handles() {
    let mut manager = manager();
    let mut collector = DraftCollector::new([
        (79, "npc_dota_hero_shadow_demon".into()),
        (2, "npc_dota_hero_axe".into()),
    ]);
    collector.on_schema(manager.schema());
    let mut rules = entity(&manager, RULES_CLASS);
    for i in 0..4 {
        set(&mut rules, &[0, 2, i], i + 1);
    }
    collector.on_entity(10, None, &manager, &rules, EntityOp::CREATED_ENTERED);

    let mut resource = entity(&manager, RESOURCE_CLASS);
    let handle = 1 << 14;
    // ID 1 retries an empty slot. ID 2 overrides a catalog name. ID 3 has a stale serial.
    for (row, hero, h) in [(9, 1, handle), (0, 2, handle), (1, 3, 0)] {
        set(&mut resource, &[0, row, 0], hero);
        set(&mut resource, &[0, row, 1], h);
    }
    collector.on_entity(11, Some(10), &manager, &resource, EntityOp::UPDATED);
    spawn_hero(&mut manager, "CDOTA_Unit_Courier");
    collector.on_entity(11, Some(10), &manager, &resource, EntityOp::UPDATED);
    // The uint32 getter masks the handle before resolving its index and serial.
    resource
        .state
        .set(
            &FieldPath::try_from([0, 9, 1].as_slice()).unwrap(),
            FieldValue::Unsigned((1_u64 << 63) | (1 << 14)),
        )
        .unwrap();
    spawn_hero(&mut manager, "CDOTA_Unit_Hero_ShadowDemon");
    collector.on_entity(12, Some(10), &manager, &resource, EntityOp::LEFT);
    // An already-resolved ID keeps the first name, including after a slot replacement.
    spawn_hero(&mut manager, "CDOTA_Unit_Hero_Axe");
    set(&mut resource, &[0, 1, 1], handle);
    set(&mut resource, &[0, 2, 0], 4);
    set(&mut resource, &[0, 2, 1], handle);
    collector.on_entity(13, Some(10), &manager, &resource, EntityOp::DELETED_LEFT);
    set(&mut resource, &[0, 1, 1], 0);
    collector.on_entity(14, Some(10), &manager, &resource, EntityOp::UPDATED);

    let names: Vec<_> = collector
        .finish()
        .into_iter()
        .map(|e| e.hero_name)
        .collect();
    assert_eq!(
        names,
        [
            "npc_dota_hero_shadow_demon",
            "npc_dota_hero_shadow_demon",
            "",
            "npc_dota_hero_axe",
        ]
    );
}

#[test]
fn prefers_direct_hero_names() {
    let mut manager = manager();
    let mut collector = DraftCollector::new([
        (1, "npc_dota_hero_antimage".into()),
        (2, "npc_dota_hero_anti_mage".into()),
    ]);
    collector.on_schema(manager.schema());
    let mut rules = entity(&manager, RULES_CLASS);
    let mut resource = entity(&manager, RESOURCE_CLASS);
    set(&mut resource, &[0, 0, 1], 1 << 14);
    for (slot, class) in [(0, "AntiMage"), (1, "NewHero"), (2, "Shadow_Demon")] {
        let hero = 1000 + slot;
        set(&mut rules, &[0, 1, slot], hero);
        collector.on_entity(100_000, None, &manager, &rules, EntityOp::UPDATED);
        spawn_hero(&mut manager, &format!("{HERO_PREFIX}{class}"));
        set(&mut resource, &[0, 0, 0], hero);
        collector.on_entity(100_000, None, &manager, &resource, EntityOp::UPDATED);
    }
    let names: Vec<_> = collector
        .finish()
        .into_iter()
        .map(|e| e.hero_name)
        .collect();
    assert_eq!(
        names,
        [
            "npc_dota_hero_antimage",
            "npc_dota_hero_newhero",
            "npc_dota_hero_shadow_demon"
        ]
    );
}

#[test]
fn gates_unrelated_rules_and_resolves_late_handles() {
    use crate::binary::BitReader;
    use crate::schema::FieldReader;

    let mut manager = manager();
    let mut collector = DraftCollector::new([]);
    collector.on_schema(manager.schema());

    let mut rules = entity(&manager, RULES_CLASS);
    set(&mut rules, &[0, 2, 0], 7);
    let mut reader = BitReader::new(&[0x01]); // empty updated_paths
    FieldReader::new()
        .read_fields(
            &mut reader,
            manager.schema(),
            rules.serializer.unwrap(),
            &mut rules.state,
        )
        .unwrap();
    collector.on_entity(1, None, &manager, &rules, EntityOp::UPDATED);
    assert!(collector.events.is_empty());

    collector.on_entity(2, None, &manager, &rules, EntityOp::CREATED_ENTERED);
    assert_eq!(collector.events.len(), 1);

    let mut resource = entity(&manager, RESOURCE_CLASS);
    set(&mut resource, &[0, 0, 0], 7);
    set(&mut resource, &[0, 0, 1], 1 << 14);
    collector.on_entity(3, None, &manager, &resource, EntityOp::UPDATED);
    assert!(collector.pending_handle_resolve);

    spawn_hero(&mut manager, "CDOTA_Unit_Hero_Axe");
    let mut reader = BitReader::new(&[0x01]);
    FieldReader::new()
        .read_fields(
            &mut reader,
            manager.schema(),
            resource.serializer.unwrap(),
            &mut resource.state,
        )
        .unwrap();
    collector.on_entity(4, None, &manager, &resource, EntityOp::UPDATED);
    assert!(!collector.pending_handle_resolve);
    assert_eq!(collector.finish()[0].hero_name, "npc_dota_hero_axe");
}
