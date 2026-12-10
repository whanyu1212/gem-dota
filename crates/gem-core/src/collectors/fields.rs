//! Numeric and position reads for collector outputs.

use std::sync::Arc;

use crate::schema::{FieldPath, FieldValue, SendTableSchema, SerializerId};
use crate::state::entities::{Entity, resolve_field};
use crate::state::string_table::StringTable;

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

    pub(super) fn paths(&self) -> [&Option<FieldPath>; 4] {
        [&self.cell_x, &self.cell_y, &self.vec_x, &self.vec_y]
    }
}

/// 64-bit signature bit for a [`FieldPath`] based on its length and top three components.
#[cfg(test)]
#[inline(always)]
pub(super) fn field_path_sig_bit(path: &FieldPath) -> u64 {
    path.sig_bit()
}

/// Combined 64-bit signature mask over a set of watched [`FieldPath`]s.
#[inline]
pub(super) fn sig_mask<'a>(paths: impl IntoIterator<Item = &'a FieldPath>) -> u64 {
    let mut mask = 0u64;
    for path in paths {
        mask |= path.sig_bit();
    }
    mask
}

/// Returns whether any updated path matches the precomputed 64-bit signature mask.
#[inline]
pub(super) fn updated_hits_sig(updated: &[FieldPath], mask: u64) -> bool {
    mask != 0 && updated.iter().any(|path| (path.sig_bit() & mask) != 0)
}

/// Sentinel indicating no precomputed path signature was provided.
pub(super) const UNCOMPUTED_SIG: u64 = u64::MAX;

/// Precomputed 64-bit path signature over `entity.state.updated_paths()`.
#[inline]
pub(super) fn paths_sig_mask(updated: &[FieldPath]) -> u64 {
    if let [only] = updated {
        return only.sig_bit();
    }
    let mut mask = 0u64;
    for path in updated {
        mask |= path.sig_bit();
    }
    mask
}

/// Returns whether any updated path matches `mask`, using a precomputed `path_sig` when available.
#[inline(always)]
pub(super) fn updated_hits_sig_with(updated: &[FieldPath], path_sig: u64, mask: u64) -> bool {
    if mask == 0 {
        return false;
    }
    if path_sig != UNCOMPUTED_SIG {
        return (path_sig & mask) != 0;
    }
    updated_hits_sig(updated, mask)
}

const MAX_DIRECT_STRING_INDEX: usize = 8192;

/// Direct-indexed cache over a `StringTable` whose existing entry keys never mutate.
#[derive(Debug, Default)]
pub(super) struct EntityNamesCache {
    table_index: usize,
    first_key: Option<Arc<str>>,
    entries: Vec<Option<Arc<str>>>,
}

impl EntityNamesCache {
    fn validate_table(&mut self, table: &StringTable) {
        let first_key = table.entries().first().map(|entry| Arc::clone(&entry.key));
        let same_first = match (&self.first_key, &first_key) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if table.index() != self.table_index || !same_first {
            self.entries.clear();
            self.table_index = table.index();
            self.first_key = first_key;
        }
    }

    pub(super) fn get(&mut self, table: &StringTable, index: i64) -> Option<Arc<str>> {
        self.validate_table(table);
        let idx = usize::try_from(index).ok()?;
        if idx < MAX_DIRECT_STRING_INDEX {
            if let Some(cached) = self.entries.get(idx).and_then(Option::as_ref) {
                return Some(Arc::clone(cached));
            }
            let entry = table.get(index)?;
            if idx >= self.entries.len() {
                self.entries.resize_with(idx + 1, || None);
            }
            self.entries[idx] = Some(Arc::clone(&entry.key));
            Some(Arc::clone(&entry.key))
        } else {
            table.get(index).map(|entry| Arc::clone(&entry.key))
        }
    }

    pub(super) fn first_non_empty(
        &mut self,
        table: &StringTable,
        indices: [Option<i64>; 2],
    ) -> Option<Arc<str>> {
        for index in indices.into_iter().flatten() {
            if index < 0 {
                continue;
            }
            if let Some(name) = self.get(table, index) {
                if !name.is_empty() {
                    return Some(name);
                }
            }
        }
        None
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

    #[test]
    fn signature_has_no_false_negatives_across_depths() {
        let p1 = FieldPath::try_from(&[140][..]).unwrap();
        let p2 = FieldPath::try_from(&[0, 42][..]).unwrap();
        let p3 = FieldPath::try_from(&[5, 12, 3][..]).unwrap();
        let p3_alt = FieldPath::try_from(&[5, 12, 4][..]).unwrap();
        let p5 = FieldPath::try_from(&[5, 12, 3, 1, 9][..]).unwrap();
        let unrelated = FieldPath::try_from(&[99, 1][..]).unwrap();
        let mask = sig_mask([&p1, &p2, &p3, &p5]);

        assert_ne!(field_path_sig_bit(&p3), field_path_sig_bit(&p3_alt));
        assert!(updated_hits_sig(&[p1], mask));
        assert!(updated_hits_sig(&[unrelated, p2], mask));
        assert!(updated_hits_sig(&[p3], mask));
        assert!(updated_hits_sig(&[p5], mask));
        assert!(!updated_hits_sig(&[], mask));
        assert!(!updated_hits_sig(&[p1], 0));

        assert_eq!(
            paths_sig_mask(&[unrelated, p3]),
            unrelated.sig_bit() | p3.sig_bit()
        );
        let sig = paths_sig_mask(&[unrelated, p3]);
        assert!(updated_hits_sig_with(&[unrelated, p3], sig, mask));
        assert!(updated_hits_sig_with(
            &[unrelated, p3],
            UNCOMPUTED_SIG,
            mask
        ));
        assert!(!updated_hits_sig_with(
            &[unrelated],
            unrelated.sig_bit(),
            mask
        ));
    }

    #[test]
    fn entity_names_cache_tracks_updates_and_table_resets() {
        use crate::proto::{CsvcMsgCreateStringTable, CsvcMsgUpdateStringTable};
        use crate::state::string_table::StringTables;

        let mut tables = StringTables::default();
        let create_table = |tables: &mut StringTables, string_data: Vec<u8>, num_entries: i32| {
            tables
                .create(&CsvcMsgCreateStringTable {
                    name: Some("EntityNames".into()),
                    num_entries: Some(num_entries),
                    string_data: Some(string_data),
                    ..Default::default()
                })
                .unwrap();
        };
        // Entry 0: "a" -> bit 0:1 (incr), bit 1:1 (key), bit 2:0 (raw), 'a'=0x61, 0x00, no value(0)
        let entry_a = vec![0x03 | (0x61 << 3), 0x61 >> 5, 0x00];
        create_table(&mut tables, entry_a, 1);

        let mut cache = EntityNamesCache::default();
        {
            let table = tables.by_name("EntityNames").unwrap();
            assert_eq!(cache.get(table, 0).as_deref(), Some("a"));
            // Second read hits cache.
            assert_eq!(cache.get(table, 0).as_deref(), Some("a"));
            // Negative / missing index returns None without poisoning future updates.
            assert_eq!(cache.get(table, -1), None);
            assert_eq!(cache.get(table, 1), None);
        }

        // Update table adding entry 1: "c" (incr=false, varuint=0 -> index 1, key="c", no value).
        // Bits: 0 (incr), 0x00 (8 bits varuint=0), 1 (has_key), 0 (raw), 0x63 ('c'), 0x00, 0 (no val)
        let mut update_bits = vec![0u8; 4];
        let mut bit_pos = 0usize;
        let mut push_bits = |val: u32, count: usize| {
            for b in 0..count {
                if (val >> b) & 1 != 0 {
                    update_bits[bit_pos / 8] |= 1 << (bit_pos % 8);
                }
                bit_pos += 1;
            }
        };
        push_bits(0, 1); // incr = false
        push_bits(0, 8); // varuint32 = 0 -> index = -1 + 0 + 2 = 1
        push_bits(1, 1); // has_key = true
        push_bits(0, 1); // history = false
        push_bits(u32::from(b'c'), 8);
        push_bits(0, 8);
        push_bits(0, 1); // has_value = false
        tables
            .update(&CsvcMsgUpdateStringTable {
                table_id: Some(0),
                num_changed_entries: Some(1),
                string_data: Some(update_bits),
            })
            .unwrap();
        assert_eq!(
            cache
                .get(tables.by_name("EntityNames").unwrap(), 1)
                .as_deref(),
            Some("c")
        );

        // ClearAllStringTables + recreate with same index 0 and different key "b":
        tables.clear();
        let create_b = vec![0x03 | (0x62 << 3), 0x62 >> 5, 0x00];
        create_table(&mut tables, create_b, 1);
        let table = tables.by_name("EntityNames").unwrap();
        assert_eq!(table.index(), 0);
        assert_eq!(cache.get(table, 0).as_deref(), Some("b"));
        assert_eq!(
            cache.first_non_empty(table, [Some(-1), Some(0)]).as_deref(),
            Some("b")
        );
    }
}
