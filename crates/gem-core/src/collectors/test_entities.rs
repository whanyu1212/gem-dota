//! Shared synthetic packets with consecutive uint32 fields.
use crate::binary::test_bits::Bits;
use crate::collectors::EntityCollectors;
use crate::proto::{
    CDemoClassInfo, CDemoSendTables, CsvcMsgCreateStringTable, CsvcMsgFlattenedSerializer,
    CsvcMsgPacketEntities, CsvcMsgServerInfo, ProtoFlattenedSerializerFieldT,
    ProtoFlattenedSerializerT, c_demo_class_info::ClassT,
};
use crate::replay::EntityReplayState;
use crate::replay::{Replay, ReplayObserver};
use crate::schema::parse_send_tables;
use crate::state::entities::{EntityError, EntityManager};
use prost::Message;

pub(super) fn replay(classes: &[&str], fields: &[&str]) -> Replay {
    replay_with_schema(classes, fields, |_| {})
}

pub(super) fn replay_with_schema(
    classes: &[&str],
    fields: &[&str],
    customize: impl FnOnce(&mut CsvcMsgFlattenedSerializer),
) -> Replay {
    let mut replay = Replay::default();
    let n = classes.len() as i32;
    let m = fields.len() as i32;
    let mut flat = CsvcMsgFlattenedSerializer {
        symbols: classes
            .iter()
            .chain(fields)
            .copied()
            .chain(["uint32"])
            .map(str::to_owned)
            .collect(),
        serializers: (0..n)
            .map(|i| ProtoFlattenedSerializerT {
                serializer_name_sym: Some(i),
                fields_index: (0..m).collect(),
                ..Default::default()
            })
            .collect(),
        fields: (0..m)
            .map(|i| ProtoFlattenedSerializerFieldT {
                var_name_sym: Some(n + i),
                var_type_sym: Some(n + m),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    customize(&mut flat);
    let tables = CDemoSendTables {
        data: Some(flat.encode_length_delimited_to_vec()),
    };
    let mut manager =
        EntityManager::new(parse_send_tables(&tables.encode_to_vec(), 7000, &[]).unwrap());
    manager
        .on_server_info(&CsvcMsgServerInfo {
            max_classes: Some(n),
            ..Default::default()
        })
        .unwrap();
    let mut bits = Bits::default();
    for id in 0..n {
        bits.key(&id.to_string());
        bits.put(1, 1);
        bits.put(1, 17);
        bits.put(1, 8);
    }
    replay
        .string_tables
        .create(&CsvcMsgCreateStringTable {
            name: Some("instancebaseline".into()),
            num_entries: Some(n),
            string_data: Some(bits.bytes),
            ..Default::default()
        })
        .unwrap();
    manager.on_class_info(
        &CDemoClassInfo {
            classes: classes
                .iter()
                .copied()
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

pub(super) fn message(
    replay: &mut Replay,
    collectors: &mut EntityCollectors,
    index: u32,
    command: u32,
    class: u32,
    serial: u32,
    values: &[u32],
) {
    let mut bits = Bits::default();
    bits.put(index, 6);
    bits.put(command, 2);
    if command == 2 {
        bits.put(
            class,
            replay.entity_manager.as_ref().unwrap().class_id_size() as usize,
        );
        bits.put(serial, 17);
        bits.put(0, 8);
    }
    if command == 0 || command == 2 {
        for _ in values {
            bits.put(0, 1);
        } // PlusOne
        bits.put(1, 2); // Finish
        for &v in values {
            assert!(v < 128);
            bits.put(v, 8);
        }
    }
    submit(replay, collectors, bits);
}

pub(super) fn submit(replay: &mut Replay, collectors: &mut EntityCollectors, bits: Bits) {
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
