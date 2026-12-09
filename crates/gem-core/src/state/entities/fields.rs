use super::{Entity, EntityOp};
use crate::schema::{FieldPath, FieldShape, MAX_FIELD_PATH_DEPTH, SendTableSchema, SerializerId};

/// Resolve a dotted entity property name into a complete serializer-relative path.
///
/// Array indices use four decimal digits. A variable table row is followed by a
/// nested field name. A collection's own name resolves to its length or presence.
#[must_use]
pub fn resolve_field(
    schema: &SendTableSchema,
    mut root: SerializerId,
    mut name: &str,
) -> Option<FieldPath> {
    let mut indices = [0; MAX_FIELD_PATH_DEPTH];
    let mut depth = 0;
    loop {
        let serializer = schema.serializers().get(root.index())?;
        // The first matching name wins, including duplicate field declarations.
        let (index, field, rest) =
            serializer
                .fields
                .iter()
                .enumerate()
                .find_map(|(index, id)| {
                    let field = &schema.fields()[id.index()];
                    let suffix = name.strip_prefix(&*field.declaration.var_name)?;
                    (suffix.is_empty() || suffix.starts_with('.')).then_some((index, field, suffix))
                })?;
        *indices.get_mut(depth)? = i32::try_from(index).ok()?;
        depth += 1;
        if rest.is_empty() {
            break;
        }
        name = &rest[1..];
        match field.shape {
            FieldShape::Simple(_) => return None,
            FieldShape::FixedTable(nested) => root = nested,
            FieldShape::FixedArray(_) | FieldShape::VariableArray(_) => {
                *indices.get_mut(depth)? = array_index(name)?;
                depth += 1;
                break;
            }
            FieldShape::VariableTable(nested) => {
                let (row, property) = name.split_once('.')?;
                *indices.get_mut(depth)? = array_index(row)?;
                depth += 1;
                root = nested;
                name = property;
            }
        }
    }
    FieldPath::try_from(&indices[..depth]).ok()
}

fn array_index(name: &str) -> Option<i32> {
    (name.len() == 4 && name.bytes().all(|b| b.is_ascii_digit()))
        .then(|| name.parse().ok())
        .flatten()
}

/// A schema-specific event filter compiled once and reused across packet entries.
#[derive(Debug)]
pub struct EntityFieldFilter {
    changed: Vec<Option<Vec<FieldPath>>>,
    changed_sigs: Vec<u64>,
    require_schema: bool,
    gate_updates: bool,
}

impl EntityFieldFilter {
    /// Select serializers containing every required field and resolve their watched paths.
    ///
    /// An empty required list accepts all classes. An empty changed list admits every
    /// operation on a matching class. Use this filter with entities from this schema.
    #[must_use]
    pub fn compile(schema: &SendTableSchema, required: &[&str], changed: &[&str]) -> Self {
        let len = schema.serializers().len();
        let mut paths = vec![None; len];
        let mut sigs = vec![0u64; len];
        for &root in schema.roots() {
            if required
                .iter()
                .all(|name| resolve_field(schema, root, name).is_some())
            {
                let watched: Vec<FieldPath> = changed
                    .iter()
                    .filter_map(|name| resolve_field(schema, root, name))
                    .collect();
                sigs[root.index()] = watched.iter().fold(0u64, |mask, p| mask | p.sig_bit());
                paths[root.index()] = Some(watched);
            }
        }
        Self {
            changed: paths,
            changed_sigs: sigs,
            require_schema: !required.is_empty(),
            gate_updates: !changed.is_empty(),
        }
    }

    /// Return whether a serializer matches the required-field filter.
    #[must_use]
    pub fn matches_serializer(&self, serializer: SerializerId) -> bool {
        self.changed
            .get(serializer.index())
            .is_some_and(Option::is_some)
    }

    /// Admit plain updates only when a watched path was written in full.
    ///
    /// Lifecycle transitions and entities with no decoded update-path signal bypass the
    /// change check. The required-field check still applies to all operations.
    #[must_use]
    pub fn accepts(&self, entity: &Entity, op: EntityOp) -> bool {
        self.accepts_with_sig(entity, op, u64::MAX)
    }

    #[inline]
    pub(crate) fn accepts_with_sig(&self, entity: &Entity, op: EntityOp, path_sig: u64) -> bool {
        let (watched, watched_sig) = match entity.serializer {
            Some(root) => match (
                self.changed.get(root.index()).and_then(Option::as_deref),
                self.changed_sigs.get(root.index()).copied(),
            ) {
                (Some(paths), Some(sig)) => (paths, sig),
                _ => return false,
            },
            None if self.require_schema => return false,
            None => (&[][..], 0),
        };
        if op != EntityOp::UPDATED || !self.gate_updates {
            return true;
        }
        let Some(updated) = entity.state.updated_paths() else {
            return true;
        };
        if watched_sig == 0 || (path_sig != u64::MAX && (path_sig & watched_sig) == 0) {
            return false;
        }
        updated
            .iter()
            .any(|path| (path.sig_bit() & watched_sig) != 0 && watched.contains(path))
    }
}

#[cfg(test)]
mod tests {
    use prost::Message;

    use super::*;
    use crate::binary::BitReader;
    use crate::proto::{
        CDemoSendTables, CsvcMsgFlattenedSerializer, ProtoFlattenedSerializerFieldT,
        ProtoFlattenedSerializerT,
    };
    use crate::schema::{FieldReader, FieldState, parse_send_tables};

    #[test]
    fn field_filter_signature_matches_exact_accepts_and_none_bypass() {
        let field = |name, ty| ProtoFlattenedSerializerFieldT {
            var_name_sym: Some(name),
            var_type_sym: Some(ty),
            ..Default::default()
        };
        let flat = CsvcMsgFlattenedSerializer {
            symbols: ["Hero", "int32", "m_a", "m_b"].map(str::to_owned).to_vec(),
            serializers: vec![ProtoFlattenedSerializerT {
                serializer_name_sym: Some(0),
                fields_index: vec![0, 1],
                ..Default::default()
            }],
            fields: vec![field(2, 1), field(3, 1)],
            ..Default::default()
        };
        let tables = CDemoSendTables {
            data: Some(flat.encode_length_delimited_to_vec()),
        };
        let schema = parse_send_tables(&tables.encode_to_vec(), 7000, &[]).unwrap();
        let serializer = schema.serializer_id("Hero").unwrap();
        let filter = EntityFieldFilter::compile(&schema, &["m_a"], &["m_a"]);
        let p_a = resolve_field(&schema, serializer, "m_a").unwrap();
        let p_b = resolve_field(&schema, serializer, "m_b").unwrap();

        let mut entity = Entity {
            index: 0,
            serial: 1,
            class_id: 0,
            class_name: "Hero".into(),
            serializer: Some(serializer),
            active: true,
            state: FieldState::new(),
        };
        // updated_paths() == None bypasses gate.
        assert!(filter.accepts(&entity, EntityOp::UPDATED));
        assert!(filter.accepts_with_sig(&entity, EntityOp::UPDATED, 0));

        let mut reader = FieldReader::new();
        // Empty paths: Finish = bits [1, 0] = 0x01.
        reader
            .read_fields(
                &mut BitReader::new(&[0x01]),
                &schema,
                serializer,
                &mut entity.state,
            )
            .unwrap();
        assert!(!filter.accepts(&entity, EntityOp::UPDATED));
        assert!(!filter.accepts_with_sig(&entity, EntityOp::UPDATED, p_b.sig_bit()));
        assert!(filter.accepts(&entity, EntityOp::CREATED));

        // Write field 0 (`m_a`): PlusOne -> [0], Finish(1,0), varint32(1) => 11 bits total.
        reader
            .read_fields(
                &mut BitReader::new(&[0x12, 0x00]),
                &schema,
                serializer,
                &mut entity.state,
            )
            .unwrap();
        assert!(filter.accepts(&entity, EntityOp::UPDATED));
        assert!(filter.accepts_with_sig(&entity, EntityOp::UPDATED, p_a.sig_bit()));
        assert!(!filter.accepts_with_sig(&entity, EntityOp::UPDATED, 0));
    }
}
