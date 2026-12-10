use prost::Message;

use super::*;
use crate::proto::{
    CDemoSendTables, CsvcMsgCreateStringTable, CsvcMsgFlattenedSerializer,
    ProtoFlattenedSerializerFieldT, ProtoFlattenedSerializerT, c_demo_class_info::ClassT,
};
use crate::schema::parse_send_tables;

#[derive(Default)]
struct Bits {
    bytes: Vec<u8>,
    pos: usize,
}

impl Bits {
    fn put(&mut self, value: u32, width: usize) {
        for bit in 0..width {
            if self.pos % 8 == 0 {
                self.bytes.push(0);
            }
            self.bytes[self.pos / 8] |= (((value >> bit) & 1) as u8) << (self.pos % 8);
            self.pos += 1;
        }
    }

    fn command(&mut self, offset: u32, kind: u32) {
        if offset < 16 {
            self.put(offset, 6);
        } else {
            self.put((offset & 15) | 0x30, 6);
            self.put(offset >> 4, 28);
        }
        self.put(kind, 2);
    }

    fn create(&mut self, offset: u32, class: u32, serial: u32) {
        self.command(offset, 2);
        self.put(class, 3); // max_classes == 4
        self.put(serial, 17);
        self.put(0x0180, 16); // Multi-byte spawn-group handle.
    }

    fn fields(&mut self, values: &[u8]) {
        // PlusOne for each consecutive field, then FieldPathEncodeFinish.
        for _ in values {
            self.put(0, 1);
        }
        self.put(1, 2);
        for value in values {
            self.put(u32::from(*value), 8);
        }
    }

    fn packet(self, entries: i32, delta: bool) -> CsvcMsgPacketEntities {
        CsvcMsgPacketEntities {
            updated_entries: Some(entries),
            legacy_is_delta: Some(delta),
            entity_data: Some(self.bytes),
            ..Default::default()
        }
    }
}

fn schema() -> SendTableSchema {
    let symbols = [
        "Unit",
        "Nested",
        "uint32",
        "health",
        "mana",
        "fixed",
        "uint32[3]",
        "dynamic",
        "CUtlVector< uint32 >",
        "table",
        "Nested*",
        "rows",
        "leaf",
    ];
    let field = |name, ty, nested| ProtoFlattenedSerializerFieldT {
        var_name_sym: Some(name),
        var_type_sym: Some(ty),
        field_serializer_name_sym: nested,
        ..Default::default()
    };
    let serializer = |name, fields| ProtoFlattenedSerializerT {
        serializer_name_sym: Some(name),
        fields_index: fields,
        ..Default::default()
    };
    let flat = CsvcMsgFlattenedSerializer {
        symbols: symbols.into_iter().map(String::from).collect(),
        serializers: vec![
            serializer(0, vec![0, 1, 2, 3, 4, 5]),
            serializer(1, vec![6]),
        ],
        fields: vec![
            field(3, 2, None),
            field(4, 2, None),
            field(5, 6, None),
            field(7, 8, None),
            field(9, 10, Some(1)),
            field(11, 1, Some(1)),
            field(12, 2, None),
        ],
        ..Default::default()
    };
    let data = CDemoSendTables {
        data: Some(flat.encode_length_delimited_to_vec()),
    }
    .encode_to_vec();
    parse_send_tables(&data, 7000, &[]).unwrap()
}

fn baseline(value: Option<&[u8]>) -> StringTables {
    let mut tables = StringTables::default();
    if let Some(value) = value {
        let mut bits = Bits::default();
        bits.put(3, 3); // Next index, key present, literal key.
        bits.put(u32::from(b'2'), 16); // NUL-terminated class ID.
        bits.put(1, 1);
        bits.put(value.len() as u32, 17);
        for &byte in value {
            bits.put(u32::from(byte), 8);
        }
        tables
            .create(&CsvcMsgCreateStringTable {
                name: Some("instancebaseline".into()),
                num_entries: Some(1),
                string_data: Some(bits.bytes),
                ..Default::default()
            })
            .unwrap();
    }
    tables
}

fn manager(tables: &StringTables) -> EntityManager {
    let mut manager = EntityManager::new(schema());
    manager
        .on_server_info(&CsvcMsgServerInfo {
            max_classes: Some(4),
            ..Default::default()
        })
        .unwrap();
    manager.on_class_info(
        &CDemoClassInfo {
            classes: vec![ClassT {
                class_id: Some(2),
                network_name: Some("Unit".into()),
                ..Default::default()
            }],
        },
        tables,
    );
    manager
}

#[test]
fn preserves_lifecycle_and_serials() {
    let mut defaults = Bits::default();
    defaults.fields(&[7, 11]);
    let mut manager = manager(&baseline(Some(&defaults.bytes)));
    let mut ops = Vec::new();
    let mut record = |entity: &Entity, op: EntityOp| {
        ops.push((entity.index, entity.serial, entity.active, op.bits()))
    };
    let slot = 16383;
    let serial = 0x1ffff;
    let handle = (serial << 14) | slot;
    let mut create = Bits::default();
    create.create(slot, 2, serial);
    create.fields(&[9]);
    manager
        .on_packet_entities(&create.packet(1, false), &mut record)
        .unwrap();
    let entity = manager.find_by_handle(handle).unwrap();
    assert_eq!(
        entity.get(manager.schema(), "health"),
        Some(&FieldValue::Unsigned(9))
    );
    assert_eq!(
        entity.get(manager.schema(), "mana"),
        Some(&FieldValue::Unsigned(11))
    );
    // A second full packet is ignored, even with unreadable entity data.
    manager
        .on_packet_entities(&Bits::default().packet(1, false), &mut record)
        .unwrap();
    let mut leave = Bits::default();
    leave.command(slot, 1);
    let leave = leave.packet(1, true);
    manager.on_packet_entities(&leave, &mut record).unwrap();
    assert!(manager.find_by_class_name("Unit").is_none());
    assert!(manager.find_by_handle(handle).is_some());
    assert!(matches!(
        manager.on_packet_entities(&leave, &mut record),
        Err(EntityError::AlreadyInactive { .. })
    ));
    let mut update = Bits::default();
    update.command(slot, 0);
    update.fields(&[]);
    let update = update.packet(1, true);
    manager.on_packet_entities(&update, &mut record).unwrap();
    manager.on_packet_entities(&update, &mut record).unwrap();
    let mut delete = Bits::default();
    delete.command(slot, 3);
    manager
        .on_packet_entities(&delete.packet(1, true), &mut record)
        .unwrap();
    assert!(manager.find_by_handle(handle).is_none());
    let mut reused = Bits::default();
    reused.create(slot, 2, 8);
    reused.fields(&[]);
    manager
        .on_packet_entities(&reused.packet(1, true), &mut record)
        .unwrap();
    assert!(manager.find_by_handle(handle).is_none());
    assert_eq!(manager.find_by_class_name("Unit").unwrap().serial, 8);
    assert_eq!(
        ops,
        [
            (slot, serial, true, 9),
            (slot, serial, false, 16),
            (slot, serial, true, 10),
            (slot, serial, true, 2),
            (slot, serial, true, 20),
            (slot, 8, true, 9)
        ]
    );
}

#[test]
fn callbacks_see_applied_slots() {
    let mut manager = manager(&baseline(Some(&[1])));
    let mut creates = Bits::default();
    creates.create(0, 2, 7);
    creates.fields(&[]);
    creates.create(0, 2, 8);
    creates.fields(&[]);
    let mut seen = Vec::new();
    manager
        .try_on_packet_entities::<EntityError>(
            &creates.packet(2, false),
            |manager, entity, op, displaced| {
                assert!(displaced.is_none());
                assert_eq!(op, EntityOp::CREATED_ENTERED);
                let handle = (entity.serial << 14) | entity.index;
                assert_eq!(manager.find_by_handle(handle).unwrap().index, entity.index);
                seen.push((entity.index, manager.find(1).is_some()));
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(seen, [(0, false), (1, true)]);

    let mut delete = Bits::default();
    delete.command(0, 3);
    let mut deleted = None;
    manager
        .try_on_packet_entities::<EntityError>(
            &delete.packet(1, true),
            |manager, entity, op, displaced| {
                assert!(displaced.is_none());
                assert!(manager.find(entity.index).is_none());
                assert!(manager.find(1).is_some());
                deleted = Some((entity.serial, op));
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(deleted, Some((7, EntityOp::DELETED_LEFT)));
}

#[test]
fn reports_displaced_slot_once() {
    let mut manager = manager(&baseline(Some(&[1])));
    let mut first = Bits::default();
    first.create(0, 2, 7);
    first.fields(&[21]);
    manager
        .on_packet_entities(&first.packet(1, true), |_, _| {})
        .unwrap();

    let mut replacement = Bits::default();
    replacement.create(0, 2, 8);
    replacement.fields(&[30]);
    let mut seen = Vec::new();
    manager
        .try_on_packet_entities::<EntityError>(
            &replacement.packet(1, true),
            |manager, entity, op, displaced| {
                let old = displaced.expect("the create reused an occupied slot");
                assert_eq!(op, EntityOp::CREATED_ENTERED);
                assert_eq!(manager.find(0).unwrap().serial, entity.serial);
                seen.push((old.serial, entity.serial));
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(seen, [(7, 8)]);
}

#[test]
fn filters_complete_changed_paths() {
    let mut manager = manager(&baseline(Some(&[1])));
    let watch_health = EntityFieldFilter::compile(manager.schema(), &["table.leaf"], &["health"]);
    let watch_missing = EntityFieldFilter::compile(manager.schema(), &["table.leaf"], &["missing"]);
    let wrong_class = EntityFieldFilter::compile(manager.schema(), &["missing"], &[]);
    let watch_element = EntityFieldFilter::compile(manager.schema(), &["fixed"], &["fixed.0001"]);
    let mut answers = Vec::new();
    let mut observe = |entity: &Entity, op: EntityOp| {
        assert!(!wrong_class.accepts(entity, op));
        answers.push([
            watch_health.accepts(entity, op),
            watch_missing.accepts(entity, op),
            watch_element.accepts(entity, op),
        ]);
    };
    let mut create = Bits::default();
    create.create(0, 2, 5);
    create.fields(&[]);
    manager
        .on_packet_entities(&create.packet(1, true), &mut observe)
        .unwrap();
    for values in [&[1u8, 2, 3][..], &[]] {
        let mut update = Bits::default();
        update.command(0, 0);
        update.fields(values);
        manager
            .on_packet_entities(&update.packet(1, true), &mut observe)
            .unwrap();
    }
    assert_eq!(
        answers,
        [
            [true, true, true],
            [true, false, false],
            [false, false, false]
        ]
    );
}

#[test]
fn resolves_nested_collection_names() {
    let schema = schema();
    let root = schema.serializer_id("Unit").unwrap();
    for (name, expected) in [
        ("health", &[0][..]),
        ("fixed.0002", &[2, 2]),
        ("dynamic.0001", &[3, 1]),
        ("table.leaf", &[4, 0]),
        ("rows", &[5]),
        ("rows.0009.leaf", &[5, 9, 0]),
    ] {
        assert_eq!(
            resolve_field(&schema, root, name).unwrap().indices(),
            expected,
            "{name}"
        );
    }
    for name in [
        "missing",
        "health.x",
        "fixed.1",
        "table.unknown",
        "rows.0009",
        "rows.0009xleaf",
    ] {
        assert!(resolve_field(&schema, root, name).is_none(), "{name}");
    }
}

#[test]
fn failed_creation_preserves_slot() {
    for (baseline_data, expected_phase, expected_empty_paths) in [
        (None, None, false),
        (Some(Vec::new()), Some("baseline"), false),
        (Some(vec![1]), Some("delta"), true),
    ] {
        let mut manager = manager(&baseline(baseline_data.as_deref()));
        let mut create = Bits::default();
        create.create(3, 2, 7);
        let error = manager
            .on_packet_entities(&create.packet(1, true), |_, _| {
                panic!("invalid entry dispatched")
            })
            .unwrap_err();
        match error {
            EntityError::MissingBaseline {
                index: 3,
                class_id: 2,
                ..
            } => assert_eq!(expected_phase, None),
            EntityError::Fields {
                index: 3, phase, ..
            } => assert_eq!(Some(phase), expected_phase),
            other => panic!("unexpected create failure {other:?}"),
        }
        let entity = manager.find(3).unwrap();
        assert_eq!(entity.serial, 7);
        if expected_empty_paths {
            assert_eq!(entity.state.updated_paths(), Some(&[][..]));
        } else {
            assert_eq!(entity.state.updated_paths(), None);
        }
    }
}

#[test]
fn delta_path_error_preserves_baseline_paths() {
    let mut defaults = Bits::default();
    defaults.fields(&[7]);
    let mut manager = manager(&baseline(Some(&defaults.bytes)));
    let mut create = Bits::default();
    create.create(3, 2, 7);
    // Truncated delta stream fails during field-path decoding after baseline succeeds.
    let error = manager
        .on_packet_entities(&create.packet(1, true), |_, _| {
            panic!("invalid entry dispatched")
        })
        .unwrap_err();
    assert!(matches!(
        error,
        EntityError::Fields {
            index: 3,
            phase: "delta",
            ..
        }
    ));
    let expected = [crate::schema::FieldPath::try_from(&[0][..]).unwrap()];
    assert_eq!(
        manager.find(3).unwrap().state.updated_paths(),
        Some(&expected[..])
    );
}

#[test]
fn rejects_invalid_entity_references() {
    let mut manager = manager(&StringTables::default());
    for (cmd, index, expected) in [
        (0, 5, "update on missing entity 5"),
        (3, 8, "leave on missing entity 8"),
        (0, 16384, "entity slot 16384"),
        (2, 7, "unknown class id 3"),
    ] {
        let mut bits = Bits::default();
        if cmd == 2 {
            bits.create(index, 3, 0);
        } else {
            bits.command(index, cmd);
        }
        let error = manager
            .on_packet_entities(&bits.packet(1, true), |_, _| {
                panic!("invalid entry dispatched")
            })
            .unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
    }
    assert_eq!(manager.entities().count(), 0);
}

#[test]
fn observer_failure_stops_packet() {
    let mut manager = manager(&baseline(Some(&[1])));
    let mut packet = Bits::default();
    for serial in [1, 2, 3] {
        packet.create(0, 2, serial);
        packet.fields(&[]);
    }
    let mut seen = Vec::new();
    let result = manager.try_on_packet_entities(
        &packet.packet(3, true),
        |_, entity, _, _| -> Result<(), Box<dyn std::error::Error>> {
            seen.push(entity.index);
            if entity.serial == 2 {
                return Err(std::io::Error::other("stop").into());
            }
            Ok(())
        },
    );
    assert_eq!(result.unwrap_err().to_string(), "stop");
    assert_eq!(seen, [0, 1]);
    assert_eq!(
        manager.entities().map(|e| e.serial).collect::<Vec<_>>(),
        [1, 2]
    );
}

#[test]
fn preserves_known_server_build() {
    let mut manager = EntityManager::new(SendTableSchema::default());
    for (count, directory, width) in [
        (3, "/srv/dota_vX/dota_v6808/dota", 2),
        (8, "/srv/dota_v1", 4),
    ] {
        manager
            .on_server_info(&CsvcMsgServerInfo {
                max_classes: Some(count),
                game_dir: Some(directory.into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(manager.class_id_size(), width);
        assert_eq!(manager.game_build(), 6808);
    }
    assert!(matches!(
        manager.on_server_info(&CsvcMsgServerInfo::default()),
        Err(EntityError::ClassCount(0))
    ));
}
