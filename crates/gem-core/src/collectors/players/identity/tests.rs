use super::*;
use crate::proto::{
    CDemoClassInfo, CDemoSendTables, CsvcMsgCreateStringTable, CsvcMsgFlattenedSerializer,
    CsvcMsgPacketEntities, CsvcMsgServerInfo, ProtoFlattenedSerializerFieldT,
    ProtoFlattenedSerializerT, c_demo_class_info::ClassT,
};
use crate::schema::{FieldState, FieldValue, parse_send_tables};
use crate::state::entities::EntityError;
use crate::state::string_table::StringTables;
use prost::Message;

const HERO: &str = "CDOTA_Unit_Hero_QueenOfPain";
const CONTROLLER: &str = "CDOTAPlayerController";

fn manager(other_class: &str) -> EntityManager {
    let symbols = [
        HERO,
        CONTROLLER,
        "m_nPlayerID",
        "m_iPlayerID",
        "m_hAssignedHero",
        "int32",
    ];
    let schema = CsvcMsgFlattenedSerializer {
        symbols: symbols.map(String::from).to_vec(),
        serializers: [vec![0, 1], vec![0, 2]]
            .into_iter()
            .enumerate()
            .map(|(name, fields_index)| ProtoFlattenedSerializerT {
                serializer_name_sym: Some(name as i32),
                fields_index,
                ..Default::default()
            })
            .collect(),
        fields: (2..=4)
            .map(|index| ProtoFlattenedSerializerFieldT {
                var_name_sym: Some(index),
                var_type_sym: Some(5),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let tables = CDemoSendTables {
        data: Some(schema.encode_length_delimited_to_vec()),
    };
    let mut manager =
        EntityManager::new(parse_send_tables(&tables.encode_to_vec(), 7000, &[]).unwrap());
    manager
        .on_server_info(&CsvcMsgServerInfo {
            max_classes: Some(1),
            ..Default::default()
        })
        .unwrap();
    let mut baselines = StringTables::default();
    baselines
        .create(&CsvcMsgCreateStringTable {
            name: Some("instancebaseline".into()),
            num_entries: Some(2),
            // Literal class IDs 0 and 1, one FieldPathEncodeFinish byte per baseline.
            string_data: Some(vec![0x83, 1, 0x18, 0, 0x20, 0x60, 0x31, 0, 3, 0, 4, 0]),
            ..Default::default()
        })
        .unwrap();
    manager.on_class_info(
        &CDemoClassInfo {
            classes: [other_class, HERO]
                .into_iter()
                .enumerate()
                .map(|(id, name)| ClassT {
                    class_id: Some(id as i32),
                    network_name: Some(name.into()),
                    ..Default::default()
                })
                .collect(),
        },
        &baselines,
    );
    manager
}

fn spawn(
    manager: &mut EntityManager,
    players: &mut PlayerIdentity,
    canonical: &CanonicalHeroes,
    index: u8,
    primary: i8,
    secondary: i8,
) {
    let zigzag = |id: i8| u64::from(((id << 1) ^ (id >> 7)) as u8);
    // Small slot offset, create class 1 serial 1, empty spawn group. Two
    // consecutive field paths then Finish precede the zigzag player IDs.
    let wire =
        u64::from(index) | 0x380 | (1 << 36) | (zigzag(primary) << 38) | (zigzag(secondary) << 46);
    // No controller/resource spawned in this helper.
    let mut unused = CanonicalHeroes::default();
    let _ = canonical;
    packet(manager, &mut unused, players, wire);
}

fn packet(
    manager: &mut EntityManager,
    canonical: &mut CanonicalHeroes,
    players: &mut PlayerIdentity,
    wire: u64,
) {
    manager
        .try_on_packet_entities(
            &CsvcMsgPacketEntities {
                updated_entries: Some(1),
                legacy_is_delta: Some(true),
                entity_data: Some(wire.to_le_bytes().to_vec()),
                ..Default::default()
            },
            |manager, entity, op, displaced| {
                if let Some(old) = displaced {
                    players.displace(entity, old);
                }
                let slot = match entity.class_name.as_ref() {
                    "CDOTAPlayerController" => {
                        canonical.observe_controller(manager.schema(), entity, op).0
                    }
                    "CDOTA_PlayerResource" => {
                        canonical.observe_resource(entity, op);
                        None
                    }
                    _ => None,
                };
                players.observe(manager, canonical, slot, entity, op);
                Ok::<_, EntityError>(())
            },
        )
        .unwrap();
}

fn assign(
    manager: &EntityManager,
    canonical: &mut CanonicalHeroes,
    players: &mut PlayerIdentity,
    pid: i32,
    hero: u32,
) {
    let mut controller = Entity {
        index: 50 + pid as u32,
        serial: 1,
        class_id: 2,
        class_name: CONTROLLER.into(),
        serializer: manager.schema().serializer_id(CONTROLLER),
        active: true,
        state: FieldState::new(),
    };
    for (name, value) in [
        ("m_nPlayerID", i64::from(pid)),
        ("m_hAssignedHero", i64::from(hero)),
    ] {
        let path = resolve_field(manager.schema(), controller.serializer.unwrap(), name).unwrap();
        controller
            .state
            .set(&path, FieldValue::Signed(value))
            .unwrap();
    }
    let (slot, _) =
        canonical.observe_controller(manager.schema(), &controller, EntityOp::CREATED_ENTERED);
    assert!(players.observe(
        manager,
        canonical,
        slot,
        &controller,
        EntityOp::CREATED_ENTERED
    ));
}

#[test]
fn selects_by_hero_id() {
    let mut manager = manager("CDOTA_Item_Blink");
    let mut canonical = CanonicalHeroes::default();
    let mut players = PlayerIdentity::default();
    canonical.on_schema(manager.schema());
    players.on_schema(manager.schema());
    for (index, primary, secondary) in [
        (2, 3, 4),
        (7, 3, 4),
        (1, 3, 4),
        (9, 5, 4),
        (4, 5, 0),
        (8, -1, 2),
    ] {
        spawn(
            &mut manager,
            &mut players,
            &canonical,
            index,
            primary,
            secondary,
        );
    }
    assign(&manager, &mut canonical, &mut players, 0, (1 << 14) | 2);
    assign(&manager, &mut canonical, &mut players, 1, (1 << 14) | 7);
    assign(&manager, &mut canonical, &mut players, 2, (2 << 14) | 9);
    // Inventory must follow hero 7 to player 3, not controller 1. Player 5
    // has only a fallback hero because the controller handle has a stale serial.
    let canonical_only = players.canonical_selection(&manager, &canonical);
    assert_eq!(canonical_only.keys().collect::<Vec<_>>(), [3]);
    assert_eq!(canonical_only[&3].index, 7);
    let selected: Vec<_> = players
        .selected(&manager, &canonical)
        .into_iter()
        .map(|(pid, e)| (pid, e.index))
        .collect();
    assert_eq!(selected, [(3, 7), (5, 4)]);
}

#[test]
fn attributes_persistent_combat_names() {
    let mut manager = manager("CDOTA_Item_Blink");
    let mut canonical = CanonicalHeroes::default();
    let mut players = PlayerIdentity::default();
    canonical.on_schema(manager.schema());
    players.on_schema(manager.schema());
    // The illusion claims both names provisionally. The real hero can take
    // them only once its controller supplies the matching serial and slot.
    spawn(&mut manager, &mut players, &canonical, 0, 7, 0);
    spawn(&mut manager, &mut players, &canonical, 1, -1, 13);
    let name = "npc_dota_hero_queenofpain";
    let alias = "NPC_DOTA_HERO_QUEEN_OF_PAIN";
    assert_eq!(players.hero_to_pid(name), Some(7));
    let real = manager.find(1).unwrap();
    assign(&manager, &mut canonical, &mut players, 13, (2 << 14) | 1);
    players.observe(&manager, &canonical, None, real, EntityOp::UPDATED);
    assert_eq!(players.hero_to_pid(alias), Some(7));
    assign(&manager, &mut canonical, &mut players, 13, (1 << 14) | 1);
    players.observe(&manager, &canonical, None, real, EntityOp::UPDATED);
    let illusion = manager.find(0).unwrap();
    players.observe(&manager, &canonical, None, illusion, EntityOp::UPDATED);
    assert!(!players.observe(&manager, &canonical, None, illusion, EntityOp::DELETED_LEFT));
    assert_eq!(players.hero_to_pid(alias), Some(13));
    let mut entry = CombatLogEntry {
        attacker_name: name.into(),
        ..Default::default()
    };
    assert_eq!(players.source_to_pid(&entry), Some(13));
    entry.damage_source_name = "unknown".into();
    assert_eq!(players.source_to_pid(&entry), None);
    entry.damage_source_name = alias.into();
    entry.attacker_name = "".into();
    assert_eq!(players.source_to_pid(&entry), Some(13));
}

#[test]
fn retains_displaced_fallback_hero() {
    let mut manager = manager("CDOTA_Item_Blink");
    let mut canonical = CanonicalHeroes::default();
    let mut players = PlayerIdentity::default();
    canonical.on_schema(manager.schema());
    players.on_schema(manager.schema());
    spawn(&mut manager, &mut players, &canonical, 0, 4, 0);
    // CREATE an item at the hero's index, even reusing its serial.
    packet(&mut manager, &mut canonical, &mut players, 0x280);
    assert_eq!(
        manager.find(0).unwrap().class_name.as_ref(),
        "CDOTA_Item_Blink"
    );
    assert_eq!(
        players.selected(&manager, &canonical)[&4]
            .class_name
            .as_ref(),
        HERO
    );
    spawn(&mut manager, &mut players, &canonical, 0, 8, 0);
    let selected = players.selected(&manager, &canonical);
    assert_eq!(selected.keys().collect::<Vec<_>>(), [8]);
    assert!(std::ptr::eq(selected[&8], manager.find(0).unwrap()));
}

#[test]
fn retains_displaced_data_entities() {
    for (class, team) in [
        ("CDOTA_PlayerResource", None),
        ("CDOTA_DataRadiant", Some(2)),
        ("CDOTADataDire", Some(3)),
    ] {
        let mut manager = manager(class);
        let mut canonical = CanonicalHeroes::default();
        let mut players = PlayerIdentity::default();
        canonical.on_schema(manager.schema());
        players.on_schema(manager.schema());
        // Two data entities: the extractor observes and holds the second.
        packet(&mut manager, &mut canonical, &mut players, 0x280);
        packet(&mut manager, &mut canonical, &mut players, 0x281);
        assert!(players.team_sources().iter().any(Option::is_some));
        spawn(&mut manager, &mut players, &canonical, 0, 4, 0);
        spawn(&mut manager, &mut players, &canonical, 1, 5, 0);
        assert_eq!(players.team_sources(), [None; 3]);
        let retained = if team.is_some() {
            players.team_data(&manager, team)
        } else {
            players.resource(&manager)
        }
        .unwrap();
        assert_eq!((retained.class_name.as_ref(), retained.index), (class, 1));
    }
}
