use super::*;
use crate::proto::{
    CDemoSendTables, CsvcMsgCreateStringTable, CsvcMsgFlattenedSerializer,
    ProtoFlattenedSerializerFieldT, ProtoFlattenedSerializerT,
};
use crate::schema::{FieldState, FieldValue, parse_send_tables};
use crate::state::string_table::StringTables;
use prost::Message;

const HERO: &str = "CDOTA_Unit_Hero_Shadow_Demon";

fn schema() -> SendTableSchema {
    let mut flat = CsvcMsgFlattenedSerializer::default();
    let mut symbol = |name: &str| {
        let index = flat
            .symbols
            .iter()
            .position(|stored| stored == name)
            .unwrap_or_else(|| {
                flat.symbols.push(name.to_owned());
                flat.symbols.len() - 1
            });
        i32::try_from(index).unwrap()
    };
    for (class, fields) in [
        (
            HERO,
            vec![
                ("m_nCurrentLevel", "int32", None),
                ("m_iDenies", "int32", None),
                ("m_flMana", "float32", None),
                ("CBodyComponent", "CBodyComponent", Some("CBodyComponent")),
                ("m_pEntity", "Identity*", Some("Identity")),
                ("m_flMaxMana", "float32", None),
                ("m_hItems", "uint32[25]", None),
            ],
        ),
        (
            "CBodyComponent",
            vec![
                ("m_cellX", "uint32", None),
                ("m_cellY", "uint32", None),
                ("m_vecX", "float32", None),
                ("m_vecY", "float32", None),
            ],
        ),
        (
            "Identity",
            vec![
                ("m_nameStringTableIndex", "int32", None),
                ("m_nameStringableIndex", "int32", None),
            ],
        ),
        ("Team", vec![("m_vecDataTeam", "Slot", Some("Slot"))]),
        (
            "Resource",
            vec![("m_vecPlayerTeamData", "Slot", Some("Slot"))],
        ),
        (
            "Slot",
            vec![
                ("m_iTotalEarnedXP", "int32", None),
                ("m_iLastHitCount", "int32", None),
                ("m_iDenyCount", "int32", None),
                ("m_iUnreliableGold", "int32", None),
                ("m_iLevel", "int32", None),
            ],
        ),
    ] {
        let mut serializer = ProtoFlattenedSerializerT {
            serializer_name_sym: Some(symbol(class)),
            ..Default::default()
        };
        for (name, ty, nested) in fields {
            serializer.fields_index.push(flat.fields.len() as i32);
            flat.fields.push(ProtoFlattenedSerializerFieldT {
                var_name_sym: Some(symbol(name)),
                var_type_sym: Some(symbol(ty)),
                field_serializer_name_sym: nested.map(&mut symbol),
                ..Default::default()
            });
        }
        flat.serializers.push(serializer);
    }
    let packet = CDemoSendTables {
        data: Some(flat.encode_length_delimited_to_vec()),
    };
    parse_send_tables(&packet.encode_to_vec(), 7000, &[]).unwrap()
}

fn entity(schema: &SendTableSchema, class: &str) -> Entity {
    Entity {
        index: 0,
        serial: 1,
        class_id: 0,
        class_name: class.into(),
        serializer: schema.serializer_id(class),
        active: true,
        state: FieldState::new(),
    }
}

fn set(entity: &mut Entity, indices: &[i32], value: FieldValue) {
    entity
        .state
        .set(&FieldPath::try_from(indices).unwrap(), value)
        .unwrap();
}

#[test]
fn samples_hero_and_position() {
    let manager = EntityManager::new(schema());
    let schema = manager.schema();
    let mut hero = entity(schema, HERO);
    let mut reader = SnapshotReader::default();
    set(&mut hero, &[0], FieldValue::Signed(5));
    set(&mut hero, &[2], FieldValue::Signed(17));
    set(&mut hero, &[3, 0], FieldValue::Signed(-1));
    set(&mut hero, &[3, 1], FieldValue::Unsigned(10));
    set(&mut hero, &[3, 2], FieldValue::Float(1.5));
    let before = reader.build(&manager, None, &hero, 25, 3);
    assert_eq!(
        before,
        PlayerSnapshot {
            tick: 25,
            player_id: 3,
            npc_name: "npc_dota_hero_shadow_demon".into(),
            level: 5,
            mana: 17.0,
            ..Default::default()
        }
    );
    set(&mut hero, &[3, 3], FieldValue::Float(2.75));
    assert_eq!(
        reader.position(schema, &hero),
        Some((f64::from(u32::MAX) * 128.0 + 1.5, 1282.75))
    );
}

#[test]
fn overlays_mapped_economy() {
    let manager = EntityManager::new(schema());
    let schema = manager.schema();
    let mut reader = SnapshotReader::default();
    let mut hero = entity(schema, HERO);
    let mut team = entity(schema, "Team");
    let mut resource = entity(schema, "Resource");
    set(&mut hero, &[0], FieldValue::Signed(5));
    set(&mut hero, &[1], FieldValue::Signed(7));
    set(&mut team, &[0, 2, 0], FieldValue::Signed(1600));
    set(&mut team, &[0, 2, 1], FieldValue::Signed(23));
    set(&mut team, &[0, 2, 2], FieldValue::Signed(0));
    set(&mut team, &[0, 2, 3], FieldValue::Signed(181));
    set(&mut resource, &[0, 6, 4], FieldValue::Signed(8));
    let mut snapshot = reader.build(&manager, None, &hero, 90, 7);
    reader.overlay(&mut snapshot, schema, Some(&team), 2, Some(&resource), 6);
    assert_eq!(
        (snapshot.lh, snapshot.dn, snapshot.gold, snapshot.level),
        (23, 7, 181, 8)
    );
    assert_eq!(snapshot.total_earned_xp, 1600);
    assert_eq!(reader.total_earned_xp(schema, &team, 1), None);
    set(&mut team, &[0, 2, 0], FieldValue::Signed(0));
    assert_eq!(reader.total_earned_xp(schema, &team, 2), Some(0));
}

#[test]
fn resolves_legacy_name_index() {
    let manager = EntityManager::new(schema());
    let mut hero = entity(manager.schema(), HERO);
    let mut reader = SnapshotReader::default();
    let mut tables = StringTables::default();
    let names = tables
        .create(&CsvcMsgCreateStringTable {
            name: Some("EntityNames".into()),
            num_entries: Some(1),
            // Sequential index zero, literal key "1", and no data.
            string_data: Some(vec![0x8b, 0x01, 0x00]),
            ..Default::default()
        })
        .unwrap();
    set(&mut hero, &[4, 1], FieldValue::Signed(0));
    assert_eq!(
        reader
            .build(&manager, Some(names), &hero, 1, 0)
            .npc_name
            .as_ref(),
        "1"
    );
    for index in [-1, 42] {
        set(&mut hero, &[4, 0], FieldValue::Signed(index));
        assert_eq!(
            reader
                .build(&manager, Some(names), &hero, 2, 0)
                .npc_name
                .as_ref(),
            "npc_dota_hero_shadow_demon"
        );
    }
}

#[test]
fn drops_non_finite_position_and_mana() {
    let manager = EntityManager::new(schema());
    let schema = manager.schema();
    let mut hero = entity(schema, HERO);
    let mut reader = SnapshotReader::default();
    set(&mut hero, &[3, 0], FieldValue::Unsigned(2));
    set(&mut hero, &[3, 1], FieldValue::Unsigned(3));
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        set(&mut hero, &[2], FieldValue::Float(bad));
        set(&mut hero, &[5], FieldValue::Float(bad));
        set(&mut hero, &[3, 2], FieldValue::Float(bad));
        set(&mut hero, &[3, 3], FieldValue::Float(1.5));
        let snap = reader.build(&manager, None, &hero, 10, 0);
        assert_eq!(
            (snap.x, snap.y, snap.mana, snap.max_mana),
            (None, None, 0.0, 0.0)
        );

        set(&mut hero, &[3, 2], FieldValue::Float(1.5));
        set(&mut hero, &[3, 3], FieldValue::Float(bad));
        let snap = reader.build(&manager, None, &hero, 11, 0);
        assert_eq!(
            (snap.x, snap.y, snap.mana, snap.max_mana),
            (None, None, 0.0, 0.0)
        );
    }
}

#[test]
fn inventory_distinguishes_missing_slots_empty_slots_and_unresolved_handles() {
    use crate::collectors::players::inventory::InventoryReader;
    use crate::replay::EntityReplayState;
    let manager = EntityManager::new(schema());
    let mut hero = entity(manager.schema(), HERO);
    let state = EntityReplayState {
        tick: 10,
        clock: &Default::default(),
        manager: &manager,
        string_tables: &StringTables::default(),
    };
    let mut reader = SnapshotReader::default();
    let mut inventory = InventoryReader::default();
    assert!(inventory.read(&mut reader, state, None, &hero).is_none());
    set(
        &mut hero,
        &[6, 0],
        FieldValue::Unsigned(u64::from(NULL_HANDLE)),
    );
    set(&mut hero, &[6, 16], FieldValue::Unsigned(123));
    let partial = inventory.read(&mut reader, state, None, &hero).unwrap();
    assert_eq!(partial.unknown_slots, (1..16).collect::<Vec<_>>());
    assert_eq!(partial.items.len(), 1);
    let item = &partial.items[0];
    assert_eq!((item.slot, item.handle), (16, 123));
    assert_eq!(
        (item.name.as_ref(), item.charges, item.secondary_charges),
        (None, None, None)
    );
}
