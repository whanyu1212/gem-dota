use super::*;
use crate::proto::{
    CDemoSendTables, CsvcMsgFlattenedSerializer, ProtoFlattenedSerializerFieldT,
    ProtoFlattenedSerializerT,
};
use crate::schema::{FieldPath, FieldState, FieldValue, parse_send_tables};
use prost::Message;

fn ward_schema() -> SendTableSchema {
    let flat = CsvcMsgFlattenedSerializer {
        symbols: [
            "Ward",
            "uint32",
            "m_lifeState",
            "m_iTeamNum",
            "m_hOwnerEntity",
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
    parse_send_tables(&packet.encode_to_vec(), 7000, &[]).unwrap()
}

#[test]
fn retains_live_recycled_updates() {
    let schema = ward_schema();
    let mut collector = WardCollector::default();
    let mut ward = Entity {
        index: 9,
        serial: 1,
        active: true,
        class_id: 1,
        serializer: schema.serializer_id("Ward"),
        class_name: "CDOTA_NPC_Observer_Ward".into(),
        state: FieldState::new(),
    };
    let life_state = FieldPath::try_from(&[0][..]).unwrap();
    for (index, value) in [(1, 3), (2, 16_389)] {
        let field = FieldPath::try_from(&[index][..]).unwrap();
        ward.state.set(&field, FieldValue::Unsigned(value)).unwrap();
    }

    collector.on_entity(1, &schema, &ward, EntityOp::CREATED_ENTERED);
    collector.on_entity(2, &schema, &ward, EntityOp::UPDATED);
    ward.state
        .set(&life_state, FieldValue::Unsigned(1))
        .unwrap();
    collector.on_entity(3, &schema, &ward, EntityOp::UPDATED);
    ward.state
        .set(&life_state, FieldValue::Unsigned(0))
        .unwrap();
    collector.on_entity(4, &schema, &ward, EntityOp::DELETED_LEFT);
    ward.serial = 2;
    ward.class_name = "CDOTA_NPC_Observer_Ward_TrueSight".into();
    collector.on_entity(5, &schema, &ward, EntityOp::UPDATED);
    collector.on_entity(5, &schema, &ward, EntityOp::UPDATED_ENTERED);
    ward.active = false;
    collector.on_entity(6, &schema, &ward, EntityOp::LEFT);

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
}
