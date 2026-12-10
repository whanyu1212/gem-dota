use super::*;
use crate::proto::{
    CDemoSendTables, CsvcMsgFlattenedSerializer, ProtoFlattenedSerializerFieldT,
    ProtoFlattenedSerializerT,
};
use crate::schema::{FieldPath, FieldState, FieldValue, parse_send_tables};
use prost::Message;

fn manager() -> EntityManager {
    let flat = CsvcMsgFlattenedSerializer {
        symbols: [
            "CDOTA_Unit_Courier",
            "uint32",
            "m_iTeamNum",
            "m_iCourierState",
            "m_bFlyingCourier",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect(),
        serializers: vec![ProtoFlattenedSerializerT {
            serializer_name_sym: Some(0),
            fields_index: vec![0, 1, 2],
            ..Default::default()
        }],
        fields: (2..5)
            .map(|name| ProtoFlattenedSerializerFieldT {
                var_name_sym: Some(name),
                var_type_sym: Some(1),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let packet = CDemoSendTables {
        data: Some(flat.encode_length_delimited_to_vec()),
    };
    EntityManager::new(parse_send_tables(&packet.encode_to_vec(), 7000, &[]).unwrap())
}

#[test]
fn samples_in_insertion_order() {
    let manager = manager();
    let mut collector = CourierCollector::new(10);
    let mut update = |tick, index, class: &str, team, state, op| {
        let mut entity = Entity {
            index,
            serial: 1,
            active: true,
            class_id: 1,
            serializer: manager.schema().serializer_id("CDOTA_Unit_Courier"),
            class_name: class.into(),
            state: FieldState::new(),
        };
        for (i, value) in [team, state, 1].into_iter().enumerate() {
            entity
                .state
                .set(
                    &FieldPath::try_from(&[i as i32][..]).unwrap(),
                    FieldValue::Unsigned(value),
                )
                .unwrap();
        }
        collector.on_entity(tick, &manager, &entity, op);
    };
    let courier = "CDOTA_Unit_Courier";
    update(
        0,
        7,
        "CDOTA_Unit_Hero_Axe",
        2,
        99,
        EntityOp::CREATED_ENTERED,
    );
    update(1, 9, courier, 2, 10, EntityOp::CREATED_ENTERED);
    update(
        1,
        3,
        "CDOTA_Unit_Courier_Flying",
        3,
        20,
        EntityOp::CREATED_ENTERED,
    );
    update(5, 3, courier, 3, 21, EntityOp::LEFT);
    update(11, 9, courier, 2, 11, EntityOp::UPDATED);
    update(11, 3, courier, 3, 22, EntityOp::UPDATED_ENTERED);
    update(21, 9, courier, 2, 11, EntityOp::DELETED_LEFT);
    update(22, 9, courier, 2, 30, EntityOp::CREATED_ENTERED);
    let records = collector.finish();
    let samples: Vec<_> = records.iter().map(|r| (r.tick, r.team, r.state)).collect();
    assert_eq!(
        samples,
        [
            (1, 2, 10),
            (11, 2, 11),
            (11, 3, 21),
            (22, 3, 22),
            (22, 2, 30)
        ]
    );
    assert!(
        records
            .iter()
            .all(|r| r.flying && r.x.is_none() && r.y.is_none())
    );
}

#[test]
fn unrelated_update_reuses_state_across_interval() {
    use crate::binary::BitReader;
    use crate::schema::FieldReader;

    let manager = manager();
    let mut collector = CourierCollector::new(10);
    let mut entity = Entity {
        index: 4,
        serial: 1,
        active: true,
        class_id: 1,
        serializer: manager.schema().serializer_id("CDOTA_Unit_Courier"),
        class_name: "CDOTA_Unit_Courier".into(),
        state: FieldState::new(),
    };
    for (i, value) in [2u64, 10, 0].into_iter().enumerate() {
        entity
            .state
            .set(
                &FieldPath::try_from(&[i as i32][..]).unwrap(),
                FieldValue::Unsigned(value),
            )
            .unwrap();
    }
    collector.on_entity(1, &manager, &entity, EntityOp::CREATED_ENTERED);

    // Mutate state in memory while recording an empty `updated_paths()` delta.
    entity
        .state
        .set(
            &FieldPath::try_from(&[1i32][..]).unwrap(),
            FieldValue::Unsigned(99),
        )
        .unwrap();
    let mut reader = BitReader::new(&[0x01]);
    FieldReader::new()
        .read_fields(
            &mut reader,
            manager.schema(),
            entity.serializer.unwrap(),
            &mut entity.state,
        )
        .unwrap();
    collector.on_entity(12, &manager, &entity, EntityOp::UPDATED);

    let records = collector.finish();
    assert_eq!(records.len(), 2);
    assert_eq!((records[0].tick, records[0].state), (1, 10));
    assert_eq!((records[1].tick, records[1].state), (12, 10));
}
