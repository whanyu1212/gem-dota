use super::*;
use crate::proto::{
    CDemoSendTables, CsvcMsgFlattenedSerializer, ProtoFlattenedSerializerFieldT,
    ProtoFlattenedSerializerT,
};
use crate::schema::{FieldState, FieldValue, parse_send_tables};
use prost::Message;

fn schema() -> SendTableSchema {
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
        symbols: [
            "CDOTA_NeutralSpawner",
            "CBodyComponent",
            "Creep",
            "CDOTA_DataDire",
            "Row",
            "m_Type",
            "m_cellX",
            "m_cellY",
            "m_vecX",
            "m_vecY",
            "m_hNeutralSpawner",
            "m_bIsWaitingToSpawn",
            "m_lifeState",
            "m_vecDataTeam",
            "m_iCampsStacked",
            "int32",
        ]
        .map(str::to_owned)
        .to_vec(),
        serializers: vec![
            serializer(0, vec![0, 1]),
            serializer(1, vec![2, 3, 4, 5]),
            serializer(2, vec![6, 7, 8]),
            serializer(3, vec![9]),
            serializer(4, vec![10]),
        ],
        fields: vec![
            field(1, 1, Some(1)),
            field(5, 15, None),
            field(6, 15, None),
            field(7, 15, None),
            field(8, 15, None),
            field(9, 15, None),
            field(10, 15, None),
            field(11, 15, None),
            field(12, 15, None),
            field(13, 4, Some(4)),
            field(14, 15, None),
        ],
        ..Default::default()
    };
    let packet = CDemoSendTables {
        data: Some(flat.encode_length_delimited_to_vec()),
    };
    parse_send_tables(&packet.encode_to_vec(), 7000, &[]).unwrap()
}

fn entity(schema: &SendTableSchema, class: &str, index: u32) -> Entity {
    Entity {
        index,
        serial: 1,
        class_id: 0,
        active: true,
        class_name: class.into(),
        serializer: schema.serializer_id(class),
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
fn counts_surviving_waves() {
    let schema = schema();
    let mut collector = NeutralCampCollector::new(vec![(8, 114., 128.), (7, 146., 128.)]);
    collector.on_schema(&schema);
    let mut spawner = entity(&schema, "CDOTA_NeutralSpawner", 99);
    for (i, value) in [1, 1, 2, 0].into_iter().enumerate() {
        set(&mut spawner, &[0, i as i32], FieldValue::Signed(value));
    }
    set(&mut spawner, &[1], FieldValue::Signed(3));
    collector.on_entity(0, &schema, &spawner, EntityOp::CREATED_ENTERED);
    // The first position sticks. Distance ties at the 16-unit boundary use the lower ID.
    set(&mut spawner, &[0, 0], FieldValue::Unsigned(100));
    for (tick, tier) in [(5, 3), (21, 1), (21, 2), (31, 9)] {
        set(&mut spawner, &[1], FieldValue::Signed(tier));
        collector.on_entity(tick, &schema, &spawner, EntityOp::UPDATED);
    }
    for (slot, spawned, died) in [
        (9, 10, Some(20)),
        (8, 10, None),
        (7, 20, None),
        (6, 21, None),
        (5, 31, None),
    ] {
        let mut creep = entity(&schema, "Creep", slot);
        set(&mut creep, &[0], FieldValue::Unsigned((7 << 14) | 99));
        set(&mut creep, &[1], FieldValue::Bool(false));
        collector.on_entity(spawned, &schema, &creep, EntityOp::CREATED_ENTERED);
        if let Some(tick) = died {
            set(&mut creep, &[2], FieldValue::Unsigned(1));
            collector.on_entity(tick, &schema, &creep, EntityOp::UPDATED);
        }
    }
    let records = collector.finish();
    assert_eq!(
        records.spawners,
        [NeutralSpawner {
            index: 99,
            position: Some((130., 128.)),
            camp_id: Some(7),
            types: vec![(0, 3), (21, 1), (21, 2), (31, 9)]
        }]
    );
    assert_eq!(records.creeps.len(), 5);
    assert_eq!(
        records.creeps[0],
        NeutralCreep {
            camp_id: Some(7),
            spawned_tick: 10,
            died_tick: Some(20)
        }
    );
    let stacks: Vec<_> = records
        .stacks
        .iter()
        .map(|s| {
            (
                s.tick,
                s.camp_id,
                s.camp_type,
                s.creeps_before,
                s.waves_alive,
            )
        })
        .collect();
    assert_eq!(
        stacks,
        [
            (20, Some(7), Some("ancient"), 1, 2),
            (21, Some(7), Some("large"), 2, 3),
            (31, Some(7), None, 3, 4)
        ]
    );
}

#[test]
fn follows_creep_lifetimes() {
    let schema = schema();
    let mut collector = NeutralCampCollector::new(Vec::new());
    collector.on_schema(&schema);
    let mut creep = entity(&schema, "Creep", 12);
    set(&mut creep, &[0], FieldValue::Unsigned(0xffffff));
    set(&mut creep, &[1], FieldValue::Signed(0));
    collector.on_entity(1, &schema, &creep, EntityOp::CREATED);
    // A float zero cannot clear the waiting flag. Ignore the life state on the spawn callback.
    creep.serial += 1;
    set(&mut creep, &[0], FieldValue::Unsigned(17));
    set(&mut creep, &[1], FieldValue::Float(0.0));
    set(&mut creep, &[2], FieldValue::Signed(1));
    collector.on_entity(2, &schema, &creep, EntityOp::UPDATED);
    set(&mut creep, &[1], FieldValue::Unsigned(0));
    collector.on_entity(3, &schema, &creep, EntityOp::UPDATED);
    collector.on_entity(4, &schema, &creep, EntityOp::DELETED_LEFT);
    collector.on_entity(5, &schema, &creep, EntityOp::LEFT);
    creep.serial += 1;
    collector.on_entity(6, &schema, &creep, EntityOp::CREATED_ENTERED);
    let records = collector.finish();
    assert_eq!(
        records.creeps,
        [
            NeutralCreep {
                camp_id: None,
                spawned_tick: 3,
                died_tick: Some(5)
            },
            NeutralCreep {
                camp_id: None,
                spawned_tick: 6,
                died_tick: None
            },
        ]
    );
    assert!(records.stacks.is_empty());
}

#[test]
fn credits_counter_rises() {
    let schema = schema();
    let mut collector = NeutralCampCollector::new(Vec::new());
    collector.on_schema(&schema);
    let mut team = entity(&schema, "CDOTA_DataDire", 1);
    for (tick, op, values) in [
        (1, EntityOp::CREATED_ENTERED, [Some(3), Some(0)]),
        (2, EntityOp::UPDATED, [Some(5), Some(1)]),
        (3, EntityOp::UPDATED, [None, Some(0)]),
        (4, EntityOp::UPDATED_ENTERED, [None, Some(3)]),
        (5, EntityOp::DELETED_LEFT, [Some(100), Some(90)]),
        (6, EntityOp::UPDATED, [Some(6), Some(5)]),
    ] {
        team.state = FieldState::new();
        for (slot, value) in values.into_iter().enumerate() {
            if let Some(value) = value {
                set(&mut team, &[0, slot as i32, 0], FieldValue::Signed(value));
            }
        }
        collector.on_entity(tick, &schema, &team, op);
    }
    let credits = collector.finish().credits;
    let rows: Vec<_> = credits
        .iter()
        .map(|c| (c.tick, c.team, c.team_slot, c.camps))
        .collect();
    assert_eq!(
        rows,
        [(2, 3, 0, 2), (2, 3, 1, 1), (6, 3, 0, 1), (6, 3, 1, 2)]
    );
}

#[test]
fn preserves_tied_record_order() {
    let schema = schema();
    let mut collector = NeutralCampCollector::new(vec![(4, 0., 0.)]);
    collector.on_schema(&schema);
    for (index, tier) in [(3, 3), (8, 1)] {
        let mut spawner = entity(&schema, "CDOTA_NeutralSpawner", index);
        set(&mut spawner, &[1], FieldValue::Signed(tier));
        collector.on_entity(0, &schema, &spawner, EntityOp::CREATED);
    }

    let create = |index, spawner, waiting| {
        let mut creep = entity(&schema, "Creep", index);
        set(&mut creep, &[0], FieldValue::Unsigned(spawner));
        set(&mut creep, &[1], FieldValue::Bool(waiting));
        creep
    };
    // Discovery order is camp 8, then 3. Both waves spawn in the reverse callback order.
    let mut first = create(11, 8, true);
    let mut second = create(10, 3, true);
    collector.on_entity(1, &schema, &first, EntityOp::CREATED);
    collector.on_entity(2, &schema, &second, EntityOp::CREATED);
    for creep in [&mut second, &mut first] {
        set(creep, &[1], FieldValue::Bool(false));
        collector.on_entity(10, &schema, creep, EntityOp::UPDATED);
    }
    collector.on_entity(20, &schema, &create(12, 3, false), EntityOp::CREATED);
    collector.on_entity(20, &schema, &create(13, 8, false), EntityOp::CREATED);
    set(&mut first, &[2], FieldValue::Signed(1));
    collector.on_entity(21, &schema, &first, EntityOp::UPDATED);
    let records = collector.finish();
    assert_eq!(
        records
            .creeps
            .iter()
            .map(|creep| (creep.spawned_tick, creep.died_tick))
            .collect::<Vec<_>>(),
        [(10, Some(21)), (10, None), (20, None), (20, None)]
    );
    assert_eq!(
        records
            .stacks
            .iter()
            .map(|s| (s.tick, s.camp_id, s.camp_type))
            .collect::<Vec<_>>(),
        [(20, None, Some("medium")), (20, None, Some("ancient"))]
    );
    assert!(
        records
            .spawners
            .iter()
            .all(|s| s.position.is_none() && s.camp_id.is_none())
    );
}
