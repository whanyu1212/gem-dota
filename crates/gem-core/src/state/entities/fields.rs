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
        let mut paths = vec![None; schema.serializers().len()];
        for &root in schema.roots() {
            if required
                .iter()
                .all(|name| resolve_field(schema, root, name).is_some())
            {
                paths[root.index()] = Some(
                    changed
                        .iter()
                        .filter_map(|name| resolve_field(schema, root, name))
                        .collect(),
                );
            }
        }
        Self {
            changed: paths,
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
        let watched = match entity.serializer {
            Some(root) => match self.changed.get(root.index()).and_then(Option::as_deref) {
                Some(paths) => paths,
                None => return false,
            },
            None if self.require_schema => return false,
            None => &[],
        };
        op != EntityOp::UPDATED
            || !self.gate_updates
            || entity
                .state
                .updated_paths()
                .is_none_or(|updated| updated.iter().any(|path| watched.contains(path)))
    }
}
