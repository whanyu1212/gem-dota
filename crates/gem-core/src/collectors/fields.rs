//! Numeric and position reads for collector outputs.

use crate::schema::{FieldPath, FieldValue, SendTableSchema, SerializerId};
use crate::state::entities::{Entity, resolve_field};

pub(super) fn as_integer(value: &FieldValue) -> Option<i64> {
    match value {
        FieldValue::Signed(value) => Some(*value),
        FieldValue::Unsigned(value) => i64::try_from(*value).ok(),
        FieldValue::Bool(value) => Some(i64::from(*value)),
        _ => None,
    }
}

pub(super) fn integer(entity: &Entity, schema: &SendTableSchema, name: &str) -> Option<i64> {
    entity.get(schema, name).and_then(as_integer)
}

pub(super) fn resolve(entity: &Entity, schema: &SendTableSchema, name: &str) -> Option<FieldPath> {
    resolve_field(schema, entity.serializer?, name)
}

pub(super) fn read_integer(entity: &Entity, path: &Option<FieldPath>) -> Option<i64> {
    entity.state.get(path.as_ref()?).and_then(as_integer)
}

pub(super) fn as_unsigned32(value: &FieldValue) -> Option<u32> {
    match value {
        FieldValue::Signed(value) => Some(*value as u32),
        FieldValue::Unsigned(value) => Some(*value as u32),
        FieldValue::Bool(value) => Some(u32::from(*value)),
        _ => None,
    }
}

pub(super) fn as_coordinate(value: &FieldValue) -> Option<f64> {
    match value {
        FieldValue::Float(value) => value.is_finite().then_some(*value),
        FieldValue::Unsigned(value) => Some(*value as f64),
        other => as_integer(other).map(|value| value as f64),
    }
}

/// Source 2 positions combine a 128-unit grid cell with a local offset.
pub(super) fn world_position(entity: &Entity, schema: &SendTableSchema) -> Option<(f64, f64)> {
    let x = as_unsigned32(entity.get(schema, "CBodyComponent.m_cellX")?)?;
    let y = as_unsigned32(entity.get(schema, "CBodyComponent.m_cellY")?)?;
    let offset_x = as_coordinate(entity.get(schema, "CBodyComponent.m_vecX")?)?;
    let offset_y = as_coordinate(entity.get(schema, "CBodyComponent.m_vecY")?)?;
    Some((
        f64::from(x) * 128.0 + offset_x,
        f64::from(y) * 128.0 + offset_y,
    ))
}

/// Pre-resolved `FieldPath`s for reading a Source 2 entity's world position.
#[derive(Debug)]
pub(super) struct PositionPaths {
    cell_x: Option<FieldPath>,
    cell_y: Option<FieldPath>,
    vec_x: Option<FieldPath>,
    vec_y: Option<FieldPath>,
}

impl PositionPaths {
    pub(super) fn resolve(schema: &SendTableSchema, serializer: SerializerId) -> Self {
        let field = |name: &str| resolve_field(schema, serializer, name);
        Self {
            cell_x: field("CBodyComponent.m_cellX"),
            cell_y: field("CBodyComponent.m_cellY"),
            vec_x: field("CBodyComponent.m_vecX"),
            vec_y: field("CBodyComponent.m_vecY"),
        }
    }

    pub(super) fn read(&self, entity: &Entity) -> Option<(f64, f64)> {
        let cx = entity
            .state
            .get(self.cell_x.as_ref()?)
            .and_then(as_unsigned32)?;
        let cy = entity
            .state
            .get(self.cell_y.as_ref()?)
            .and_then(as_unsigned32)?;
        let vx = entity
            .state
            .get(self.vec_x.as_ref()?)
            .and_then(as_coordinate)?;
        let vy = entity
            .state
            .get(self.vec_y.as_ref()?)
            .and_then(as_coordinate)?;
        Some((f64::from(cx) * 128.0 + vx, f64::from(cy) * 128.0 + vy))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{
        CDemoSendTables, CsvcMsgFlattenedSerializer, ProtoFlattenedSerializerFieldT,
        ProtoFlattenedSerializerT,
    };
    use crate::schema::{FieldState, parse_send_tables};
    use prost::Message;

    fn position_schema() -> SendTableSchema {
        let field = |name, ty, nested| ProtoFlattenedSerializerFieldT {
            var_name_sym: Some(name),
            var_type_sym: Some(ty),
            field_serializer_name_sym: nested,
            ..Default::default()
        };
        let flat = CsvcMsgFlattenedSerializer {
            symbols: [
                "Unit",
                "CBodyComponent",
                "m_cellX",
                "m_cellY",
                "m_vecX",
                "m_vecY",
                "uint32",
                "float32",
            ]
            .map(str::to_owned)
            .to_vec(),
            serializers: vec![
                ProtoFlattenedSerializerT {
                    serializer_name_sym: Some(0),
                    fields_index: vec![0],
                    ..Default::default()
                },
                ProtoFlattenedSerializerT {
                    serializer_name_sym: Some(1),
                    fields_index: vec![1, 2, 3, 4],
                    ..Default::default()
                },
            ],
            fields: vec![
                field(1, 1, Some(1)),
                field(2, 6, None),
                field(3, 6, None),
                field(4, 7, None),
                field(5, 7, None),
            ],
            ..Default::default()
        };
        let packet = CDemoSendTables {
            data: Some(flat.encode_length_delimited_to_vec()),
        };
        parse_send_tables(&packet.encode_to_vec(), 7000, &[]).unwrap()
    }

    #[test]
    fn as_coordinate_rejects_non_finite_floats() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(as_coordinate(&FieldValue::Float(bad)), None);
        }
        assert_eq!(as_coordinate(&FieldValue::Float(1.5)), Some(1.5));
        assert_eq!(as_coordinate(&FieldValue::Signed(-3)), Some(-3.0));
        assert_eq!(as_coordinate(&FieldValue::Unsigned(7)), Some(7.0));
    }

    #[test]
    fn world_position_rejects_non_finite_offsets() {
        let schema = position_schema();
        let mut entity = Entity {
            index: 0,
            serial: 1,
            class_id: 0,
            class_name: "Unit".into(),
            serializer: schema.serializer_id("Unit"),
            active: true,
            state: FieldState::new(),
        };
        for (idx, val) in [
            (0, FieldValue::Unsigned(2)),
            (1, FieldValue::Unsigned(3)),
            (2, FieldValue::Float(1.5)),
            (3, FieldValue::Float(2.5)),
        ] {
            entity
                .state
                .set(&FieldPath::try_from(&[0, idx][..]).unwrap(), val)
                .unwrap();
        }
        assert_eq!(world_position(&entity, &schema), Some((257.5, 386.5)));

        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            entity
                .state
                .set(
                    &FieldPath::try_from(&[0, 2][..]).unwrap(),
                    FieldValue::Float(bad),
                )
                .unwrap();
            assert_eq!(world_position(&entity, &schema), None);

            entity
                .state
                .set(
                    &FieldPath::try_from(&[0, 2][..]).unwrap(),
                    FieldValue::Float(1.5),
                )
                .unwrap();
            entity
                .state
                .set(
                    &FieldPath::try_from(&[0, 3][..]).unwrap(),
                    FieldValue::Float(bad),
                )
                .unwrap();
            assert_eq!(world_position(&entity, &schema), None);

            entity
                .state
                .set(
                    &FieldPath::try_from(&[0, 3][..]).unwrap(),
                    FieldValue::Float(2.5),
                )
                .unwrap();
        }
    }
}
