use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use super::decoder::{Decoder, FloatParameters, HotCodec};
use super::quantized_float::QuantizedFloatDecoder;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum HotShapeKind {
    Simple,
    FixedArray,
    FixedTable,
    VariableArray,
    VariableTable,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct HotField {
    pub(super) shape: HotShapeKind,
    pub(super) codec: HotCodec,
    pub(super) arg: u32,
}

const _: () = assert!(std::mem::size_of::<HotField>() == 8);

/// A serializer's index in the schema that produced it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SerializerId(pub(super) usize);

impl SerializerId {
    /// Index into the schema's serializer definitions.
    #[must_use]
    pub const fn index(self) -> usize {
        self.0
    }
}

/// A shared field definition's index in the schema that produced it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FieldId(pub(super) usize);

impl FieldId {
    /// Index into the schema's field definitions.
    #[must_use]
    pub const fn index(self) -> usize {
        self.0
    }
}

/// Parsed C++ type declaration used to choose a field's shape and decoder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldType {
    /// The base type, such as CHandle or CUtlVector.
    pub base_type: Box<str>,
    /// The generic argument when one was declared.
    pub generic_type: Option<Box<FieldType>>,
    /// Whether the declaration explicitly marks a pointer.
    pub pointer: bool,
    /// Declared fixed-array count or zero when absent.
    pub count: i64,
}

impl fmt::Display for FieldType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.base_type)?;
        if let Some(generic) = &self.generic_type {
            write!(f, "<{generic}>")?;
        }
        if self.pointer {
            f.write_str("*")?;
        }
        if self.count != 0 {
            write!(f, "[{}]", self.count)?;
        }
        Ok(())
    }
}

/// The field-path shape and the codecs available at each level of that shape.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum FieldShape {
    /// A scalar field with one codec.
    Simple(Decoder),
    /// A fixed-size array whose elements share a codec.
    FixedArray(Decoder),
    /// A nested serializer whose base path carries a presence bit.
    FixedTable(SerializerId),
    /// A variable-size array with a varint length and a shared element codec.
    VariableArray(Decoder),
    /// An array of nested serializers whose base path carries a varint length.
    VariableTable(SerializerId),
}

impl FieldShape {
    /// The shape name used by the Python schema diagnostics.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Simple(_) => "simple",
            Self::FixedArray(_) => "fixed-array",
            Self::FixedTable(_) => "fixed-table",
            Self::VariableArray(_) => "variable-array",
            Self::VariableTable(_) => "variable-table",
        }
    }

    /// The linked serializer for a nested table.
    #[must_use]
    pub const fn serializer(self) -> Option<SerializerId> {
        match self {
            Self::FixedTable(id) | Self::VariableTable(id) => Some(id),
            _ => None,
        }
    }
}

/// A field's wire declarations after alias resolution and build patches.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct FieldDeclaration {
    /// Field name in the send table.
    pub var_name: Arc<str>,
    /// Original C++ type string.
    pub var_type: Arc<str>,
    /// Send node, with the root marker normalized to an empty string.
    pub send_node: Arc<str>,
    /// Declared nested serializer name, or empty for a leaf.
    pub serializer_name: Arc<str>,
    /// Declared nested serializer version, defaulting to zero.
    pub serializer_version: i32,
    /// Patched wire encoder name.
    pub encoder: Arc<str>,
    /// Float wire settings, including presence or absence of each setting.
    pub float_parameters: FloatParameters,
    /// First owning serializer's name in builds through 990 and empty on later builds.
    pub parent_name: Arc<str>,
}

/// Immutable metadata and compiled decoding shape for one shared wire field.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Field {
    /// Wire declarations normalized for this build.
    pub declaration: FieldDeclaration,
    /// Parsed C++ field type, shared by fields with the same declaration.
    pub field_type: Arc<FieldType>,
    /// Compiled field-path shape and codec.
    pub shape: FieldShape,
}

/// Ordered field layout for one named and versioned serializer.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Serializer {
    /// Serializer class name.
    pub name: Arc<str>,
    /// Version declared by the send tables.
    pub version: i32,
    /// Ordered field slots, indexing shared definitions in the schema.
    pub fields: Box<[FieldId]>,
}

/// Owns all serializer versions and shared field definitions from one set of send tables.
///
/// Links use indices so forward and cyclic references do not require recursive ownership.
#[derive(Debug, Clone, Default)]
pub struct SendTableSchema {
    pub(super) serializers: Vec<Serializer>,
    pub(super) fields: Vec<Field>,
    pub(super) by_name: HashMap<Arc<str>, SerializerId>,
    pub(super) roots: Vec<SerializerId>,
    pub(super) hot_fields: Box<[HotField]>,
    pub(super) hot_spans: Box<[(u32, u32)]>,
    pub(super) hot_quantized: Box<[QuantizedFloatDecoder]>,
    pub(super) hot_cold_decoders: Box<[Decoder]>,
}

impl SendTableSchema {
    #[inline]
    pub(super) fn hot_serializer_fields(&self, id: SerializerId) -> Option<&[HotField]> {
        let &(start, end) = self.hot_spans.get(id.index())?;
        Some(&self.hot_fields[start as usize..end as usize])
    }
    /// The last declaration for a name, as used for entity-class lookup.
    #[must_use]
    pub fn serializer_id(&self, name: &str) -> Option<SerializerId> {
        self.by_name.get(name).copied()
    }

    /// Top-level serializer IDs in first-name declaration order.
    #[must_use]
    pub fn roots(&self) -> &[SerializerId] {
        &self.roots
    }

    /// All serializer versions in wire order.
    #[must_use]
    pub fn serializers(&self) -> &[Serializer] {
        &self.serializers
    }

    /// Referenced field definitions in order of first use.
    #[must_use]
    pub fn fields(&self) -> &[Field] {
        &self.fields
    }
}
