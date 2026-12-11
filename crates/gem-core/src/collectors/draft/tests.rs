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
        "TeamDataRow",
        "PlayerDataRow",
        "m_pGameRules",
        "Rules*",
        "m_iGameMode",
        "m_BannedHeroes",
        "m_SelectedHeroes",
        "m_vecNewBannedHeroes",
        "m_vecPlayerTeamData",
        "m_nSelectedHeroID",
        "m_hSelectedHero",
        "m_vecPlayerData",
        "m_iPlayerTeam",
        "int32",
        "int32[14]",
        "int32[10]",
        "CUtlVector< int32 >",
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
            serializer(0, vec![0]),          // 0: CDOTAGamerulesProxy -> m_pGameRules
            serializer(1, vec![1, 2, 3, 4]), // 1: Rules -> game_mode, bans, picks, new_bans
            serializer(2, vec![5, 8]),       // 2: CDOTA_PlayerResource -> team_data, player_data
            serializer(3, vec![6, 7]),       // 3: TeamDataRow -> hero_id, handle
            serializer(4, vec![9]),          // 4: PlayerDataRow -> team
        ],
        fields: vec![
            field(5, 6, Some(1)),  // 0: m_pGameRules
            field(7, 16, None),    // 1: m_iGameMode
            field(8, 17, None),    // 2: m_BannedHeroes[14]
            field(9, 18, None),    // 3: m_SelectedHeroes[10]
            field(10, 19, None),   // 4: m_vecNewBannedHeroes
            field(11, 3, Some(3)), // 5: m_vecPlayerTeamData
            field(12, 16, None),   // 6: m_nSelectedHeroID
            field(13, 20, None),   // 7: m_hSelectedHero
            field(14, 4, Some(4)), // 8: m_vecPlayerData
            field(15, 16, None),   // 9: m_iPlayerTeam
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
fn retains_order_and_replacements_with_slot_teams() {
    let manager = manager();
    let mut collector = DraftCollector::new([(2, "npc_dota_hero_axe".into())]);
    collector.on_schema(manager.schema());
    let mut rules = entity(&manager, RULES_CLASS);
    set(&mut rules, &[0, 0], 2); // DOTA_GAMEMODE_CM
    set(&mut rules, &[0, 1, 0], -1);
    set(&mut rules, &[0, 1, 6], 2); // Radiant ban slot 6
    set(&mut rules, &[0, 1, 13], 2); // Dire ban slot 13
    set(&mut rules, &[0, 2, 4], 2); // Radiant pick slot 4
    set(&mut rules, &[0, 2, 9], 2); // Dire pick slot 9
    collector.on_entity(10, None, &manager, &rules, EntityOp::DELETED_LEFT);
    collector.on_entity(15, Some(15), &manager, &rules, EntityOp::CREATED_ENTERED);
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
            (15, 6, false, 2, "npc_dota_hero_axe", 2),
            (15, 13, false, 2, "npc_dota_hero_axe", 3),
            (15, 4, true, 2, "npc_dota_hero_axe", 2),
            (15, 9, true, 2, "npc_dota_hero_axe", 3),
            (15, 13, false, 9999, "", 3),
        ]
    );
}

#[test]
fn all_pick_records_global_bans_and_revealed_player_picks() {
    let manager = manager();
    let mut collector = DraftCollector::new([
        (13, "npc_dota_hero_puck".into()),
        (76, "npc_dota_hero_obsidian_destroyer".into()),
        (49, "npc_dota_hero_dragon_knight".into()),
        (14, "npc_dota_hero_pudge".into()),
    ]);
    collector.on_schema(manager.schema());

    let mut rules = entity(&manager, RULES_CLASS);
    set(&mut rules, &[0, 0], 22); // DOTA_GAMEMODE_ALL_DRAFT (Ranked All Pick)
    set(&mut rules, &[0, 3, 0], 13); // m_vecNewBannedHeroes.0000
    collector.on_entity(2, None, &manager, &rules, EntityOp::CREATED_ENTERED);

    let mut resource = entity(&manager, RESOURCE_CLASS);
    set(&mut resource, &[1, 0, 0], 2); // slot 0 -> Radiant
    set(&mut resource, &[1, 1, 0], 2); // slot 1 -> Radiant
    set(&mut resource, &[1, 5, 0], 3); // slot 5 -> Dire
    // Blind-pick sentinel must be ignored.
    set(&mut resource, &[0, 0, 0], 1_000_000);
    collector.on_entity(60, None, &manager, &resource, EntityOp::UPDATED);

    // Phase 1 reveal: slot 0 -> 76, slot 1 -> 49, slot 5 -> 14.
    set(&mut resource, &[0, 0, 0], 76);
    set(&mut resource, &[0, 1, 0], 49);
    set(&mut resource, &[0, 5, 0], 14);
    collector.on_entity(280, None, &manager, &resource, EntityOp::UPDATED);

    // Pre-game hero swap between Radiant slots 0 and 1 must not emit duplicates.
    set(&mut resource, &[0, 0, 0], 49);
    set(&mut resource, &[0, 1, 0], 76);
    collector.on_entity(400, Some(500), &manager, &resource, EntityOp::UPDATED);

    // Post-start update must not add picks.
    set(&mut resource, &[0, 6, 0], 2);
    collector.on_entity(600, Some(500), &manager, &resource, EntityOp::UPDATED);

    let rows: Vec<_> = collector
        .finish()
        .into_iter()
        .map(|e| {
            (
                e.tick,
                e.slot_index,
                e.is_pick,
                e.hero_id,
                e.hero_name,
                e.team,
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            (2, 0, false, 13, "npc_dota_hero_puck".into(), 0),
            (
                280,
                0,
                true,
                76,
                "npc_dota_hero_obsidian_destroyer".into(),
                2
            ),
            (280, 1, true, 49, "npc_dota_hero_dragon_knight".into(), 2),
            (280, 5, true, 14, "npc_dota_hero_pudge".into(), 3),
        ]
    );
}

#[test]
fn captains_mode_ignores_player_resource_hero_claims() {
    let manager = manager();
    let mut collector = DraftCollector::new([(2, "npc_dota_hero_axe".into())]);
    collector.on_schema(manager.schema());

    let mut rules = entity(&manager, RULES_CLASS);
    set(&mut rules, &[0, 0], 2); // DOTA_GAMEMODE_CM
    set(&mut rules, &[0, 2, 0], 2);
    collector.on_entity(100, None, &manager, &rules, EntityOp::CREATED_ENTERED);

    let mut resource = entity(&manager, RESOURCE_CLASS);
    set(&mut resource, &[0, 0, 0], 2);
    collector.on_entity(200, None, &manager, &resource, EntityOp::UPDATED);

    let events = collector.finish();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].tick, 100);
    assert_eq!(events[0].team, 2);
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
