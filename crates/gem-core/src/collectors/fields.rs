//! Numeric and position reads for collector outputs.

use crate::schema::{FieldPath, FieldValue, SendTableSchema};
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
        FieldValue::Float(value) => Some(*value),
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
