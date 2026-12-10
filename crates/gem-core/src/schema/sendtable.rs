use std::collections::{HashMap, hash_map::Entry};
use std::fmt;
use std::sync::Arc;

use prost::Message;

use crate::binary::{
    BinaryError, BitReader, COORD_FRACTIONAL_BITS, COORD_INTEGER_BITS, NORMAL_FRACTIONAL_BITS,
};
use crate::proto::{
    CDemoSendTables, CsvcMsgFlattenedSerializer, ProtoCoordSizeParamsT,
    ProtoFlattenedSerializerFieldT, QuantizedFloatEncoderAliasT,
};

use super::decoder::{Decoder, FloatParameters, HotCodec, PRECISE_ANGLE_BITS};
use super::model::{
    Field, FieldDeclaration, FieldId, FieldShape, FieldType, HotField, HotShapeKind,
    SendTableSchema, Serializer, SerializerId,
};
use super::patches::apply_patches;
use super::quantized_float::QuantizedFloatError;

/// An error in the nested send-table payload, its schema, or its codec declarations.
#[derive(Debug)]
#[non_exhaustive]
pub enum SendTableError {
    /// The binary envelope ended before the declared protobuf payload.
    Binary(BinaryError),
    /// Decoding a send-table protobuf failed.
    Protobuf {
        /// Protocol message that could not be decoded.
        message: &'static str,
        /// Underlying protobuf decode error.
        source: prost::DecodeError,
    },
    /// A schema declaration could not be resolved.
    Malformed(String),
    /// The replay declares an encoding the engine does not support.
    Unsupported(String),
    /// A field's quantization settings could not be compiled.
    Quantized {
        /// Name of the field with invalid settings.
        field: Arc<str>,
        /// Underlying codec setup error.
        source: QuantizedFloatError,
    },
}

impl fmt::Display for SendTableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Binary(source) => source.fmt(f),
            Self::Protobuf { message, .. } => write!(f, "invalid {message} payload"),
            Self::Malformed(message) | Self::Unsupported(message) => f.write_str(message),
            Self::Quantized { field, source } => {
                write!(
                    f,
                    "invalid quantized float settings for field {field:?}: {source}"
                )
            }
        }
    }
}

impl std::error::Error for SendTableError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Binary(source) => Some(source),
            Self::Protobuf { source, .. } => Some(source),
            Self::Quantized { source, .. } => Some(source),
            Self::Malformed(_) | Self::Unsupported(_) => None,
        }
    }
}

impl From<BinaryError> for SendTableError {
    fn from(error: BinaryError) -> Self {
        Self::Binary(error)
    }
}

/// Decode a CDemoSendTables payload and compile its schema for the given server build.
///
/// Pass the aliases from the server's game-session configuration, or an empty slice
/// if it supplied none. Build zero retains gem's pre-server-info behavior.
///
/// # Errors
///
/// Returns an error for malformed framing or protobufs, invalid schema references,
/// or unsupported encoding declarations.
pub fn parse_send_tables(
    data: &[u8],
    game_build: i32,
    aliases: &[QuantizedFloatEncoderAliasT],
) -> Result<SendTableSchema, SendTableError> {
    let outer = CDemoSendTables::decode(data).map_err(|source| SendTableError::Protobuf {
        message: "CDemoSendTables",
        source,
    })?;
    let mut reader = BitReader::new(outer.data());
    let size = reader.read_varuint32()? as usize;
    let flattened = CsvcMsgFlattenedSerializer::decode(reader.read_bytes(size)?.as_slice())
        .map_err(|source| SendTableError::Protobuf {
            message: "CSVCMsg_FlattenedSerializer",
            source,
        })?;
    if let Some(params) = flattened.coord_size_params {
        check_coord_sizes(params)?;
    }

    let symbols: Vec<Arc<str>> = flattened.symbols.into_iter().map(Arc::from).collect();
    let mut schema = SendTableSchema {
        serializers: Vec::with_capacity(flattened.serializers.len()),
        ..SendTableSchema::default()
    };
    let mut by_version = HashMap::<Arc<str>, HashMap<i32, SerializerId>>::new();
    let mut root_positions = HashMap::new();

    // Register all versions first so fields can resolve links to later declarations.
    for proto in &flattened.serializers {
        // Gem resolves an omitted serializer name using the protobuf default (symbol zero).
        let name = read_symbol(
            &symbols,
            Some(proto.serializer_name_sym()),
            None,
            "serializer_name",
        )?;
        let version = proto.serializer_version();
        let id = SerializerId(schema.serializers.len());
        schema.by_name.insert(Arc::clone(&name), id);
        by_version
            .entry(Arc::clone(&name))
            .or_default()
            .insert(version, id);
        match root_positions.entry(Arc::clone(&name)) {
            Entry::Vacant(entry) => {
                entry.insert(schema.roots.len());
                schema.roots.push(id);
            }
            Entry::Occupied(entry) => schema.roots[*entry.get()] = id,
        }
        schema.serializers.push(Serializer {
            name,
            version,
            fields: Box::default(),
        });
    }

    let mut field_ids = vec![None; flattened.fields.len()];
    let mut compiler = FieldCompiler {
        symbols: &symbols,
        aliases: aliases.iter().map(|alias| (alias.name(), alias)).collect(),
        by_name: &schema.by_name,
        by_version,
        field_types: HashMap::new(),
        build: game_build,
    };
    for (serializer, proto) in schema.serializers.iter_mut().zip(flattened.serializers) {
        let mut slots = Vec::with_capacity(proto.fields_index.len());
        for wire_index in proto.fields_index {
            let (index, cached) = usize::try_from(wire_index)
                .ok()
                .and_then(|index| field_ids.get_mut(index).map(|slot| (index, slot)))
                .ok_or_else(|| {
                    SendTableError::Malformed(format!(
                        "invalid field index {wire_index} for serializer {:?}",
                        serializer.name
                    ))
                })?;
            let id = if let Some(id) = *cached {
                id
            } else {
                let field = compiler.compile(&flattened.fields[index], &serializer.name)?;
                let id = FieldId(schema.fields.len());
                schema.fields.push(field);
                *cached = Some(id);
                id
            };
            slots.push(id);
        }
        serializer.fields = slots.into_boxed_slice();
    }

    build_hot_tables(&mut schema);
    Ok(schema)
}

fn build_hot_tables(schema: &mut SendTableSchema) {
    let mut hot_fields = Vec::new();
    let mut hot_spans = Vec::with_capacity(schema.serializers.len());
    let mut hot_quantized = Vec::new();
    let mut hot_cold_decoders = Vec::new();
    for serializer in &schema.serializers {
        let start = hot_fields.len() as u32;
        for &field_id in &serializer.fields {
            let hf = match schema.fields[field_id.index()].shape {
                FieldShape::Simple(dec) => {
                    let (codec, arg) = dec.compile_hot(&mut hot_quantized, &mut hot_cold_decoders);
                    HotField {
                        shape: HotShapeKind::Simple,
                        codec,
                        arg,
                    }
                }
                FieldShape::FixedArray(dec) => {
                    let (codec, arg) = dec.compile_hot(&mut hot_quantized, &mut hot_cold_decoders);
                    HotField {
                        shape: HotShapeKind::FixedArray,
                        codec,
                        arg,
                    }
                }
                FieldShape::VariableArray(dec) => {
                    let (codec, arg) = dec.compile_hot(&mut hot_quantized, &mut hot_cold_decoders);
                    HotField {
                        shape: HotShapeKind::VariableArray,
                        codec,
                        arg,
                    }
                }
                FieldShape::FixedTable(sid) => HotField {
                    shape: HotShapeKind::FixedTable,
                    codec: HotCodec::Bool,
                    arg: sid.index() as u32,
                },
                FieldShape::VariableTable(sid) => HotField {
                    shape: HotShapeKind::VariableTable,
                    codec: HotCodec::VarU32,
                    arg: sid.index() as u32,
                },
            };
            hot_fields.push(hf);
        }
        let end = hot_fields.len() as u32;
        hot_spans.push((start, end));
    }
    schema.hot_fields = hot_fields.into_boxed_slice();
    schema.hot_spans = hot_spans.into_boxed_slice();
    schema.hot_quantized = hot_quantized.into_boxed_slice();
    schema.hot_cold_decoders = hot_cold_decoders.into_boxed_slice();
}

struct FieldCompiler<'schema> {
    symbols: &'schema [Arc<str>],
    aliases: HashMap<&'schema str, &'schema QuantizedFloatEncoderAliasT>,
    by_name: &'schema HashMap<Arc<str>, SerializerId>,
    by_version: HashMap<Arc<str>, HashMap<i32, SerializerId>>,
    field_types: HashMap<Arc<str>, Arc<FieldType>>,
    build: i32,
}

impl FieldCompiler<'_> {
    fn compile(
        &mut self,
        proto: &ProtoFlattenedSerializerFieldT,
        owner: &Arc<str>,
    ) -> Result<Field, SendTableError> {
        let mut declaration = self.read_declaration(proto, owner)?;
        if let Some(alias) = self.aliases.get(declaration.encoder.as_ref()) {
            apply_alias(&mut declaration, alias)?;
        }
        let field_type = match self.field_types.entry(Arc::clone(&declaration.var_type)) {
            Entry::Occupied(entry) => Arc::clone(entry.get()),
            Entry::Vacant(entry) => {
                let ty = parse_field_type(entry.key(), 0)?;
                Arc::clone(entry.insert(Arc::new(ty)))
            }
        };
        let link = self.resolve_link(&declaration, owner)?;
        apply_patches(&mut declaration, self.build);
        let shape = compile_shape(&declaration, &field_type, link)?;
        if proto
            .var_enum_info
            .is_some_and(|info| info.is_signed_enum())
        {
            check_signed_enum(&declaration, shape)?;
        }
        Ok(Field {
            declaration,
            field_type,
            shape,
        })
    }

    fn read_declaration(
        &self,
        proto: &ProtoFlattenedSerializerFieldT,
        owner: &Arc<str>,
    ) -> Result<FieldDeclaration, SendTableError> {
        let symbol = |index, label| read_symbol(self.symbols, index, Some(owner), label);
        let mut send_node = symbol(proto.send_node_sym, "send_node")?;
        if send_node.as_ref() == "(root)" {
            send_node = Arc::default();
        }
        Ok(FieldDeclaration {
            var_name: symbol(proto.var_name_sym, "var_name")?,
            var_type: symbol(proto.var_type_sym, "var_type")?,
            send_node,
            serializer_name: symbol(proto.field_serializer_name_sym, "field_serializer_name")?,
            serializer_version: proto.field_serializer_version(),
            encoder: symbol(proto.var_encoder_sym, "var_encoder")?,
            float_parameters: FloatParameters {
                bit_count: proto.bit_count,
                flags: proto.encode_flags,
                low: proto.low_value.map(f64::from),
                high: proto.high_value.map(f64::from),
            },
            parent_name: if self.build <= 990 {
                Arc::clone(owner)
            } else {
                Arc::default()
            },
        })
    }

    fn resolve_link(
        &self,
        field: &FieldDeclaration,
        owner: &str,
    ) -> Result<Option<SerializerId>, SendTableError> {
        if field.serializer_name.is_empty() {
            return Ok(None);
        }
        let id = self
            .by_version
            .get(&field.serializer_name)
            .and_then(|versions| versions.get(&field.serializer_version))
            .or_else(|| self.by_name.get(&field.serializer_name))
            .copied()
            .ok_or_else(|| {
                SendTableError::Malformed(format!(
                    "unresolved serializer reference {:?} (version {}) for {owner}.{}",
                    field.serializer_name, field.serializer_version, field.var_name,
                ))
            })?;
        Ok(Some(id))
    }
}

fn read_symbol(
    symbols: &[Arc<str>],
    index: Option<i32>,
    owner: Option<&str>,
    label: &str,
) -> Result<Arc<str>, SendTableError> {
    let Some(index) = index else {
        return Ok(Arc::default());
    };
    usize::try_from(index)
        .ok()
        .and_then(|index| symbols.get(index))
        .cloned()
        .ok_or_else(|| {
            let context = owner.map_or_else(|| label.to_owned(), |name| format!("{name}.{label}"));
            SendTableError::Malformed(format!(
                "invalid symbol index {index} for {context}; symbols={}",
                symbols.len()
            ))
        })
}

fn parse_field_type(declaration: &str, depth: usize) -> Result<FieldType, SendTableError> {
    // Bound stack usage when decoding and dropping untrusted nested declarations.
    if depth == 64 {
        return Err(SendTableError::Malformed(
            "field type nests 64 or more generic levels".into(),
        ));
    }

    let base_end = declaration
        .find(['<', '[', '*'])
        .unwrap_or(declaration.len());
    if base_end == 0 {
        return Err(SendTableError::Malformed(format!(
            "cannot parse field type: {declaration:?}"
        )));
    }

    let (base, mut rest) = declaration.split_at(base_end);
    let mut generic_type = None;
    if let Some((argument, following)) = rest
        .strip_prefix('<')
        .and_then(|tail| tail.rsplit_once('>'))
        .and_then(|(arg, following)| {
            let arg = arg
                .strip_prefix(char::is_whitespace)?
                .strip_suffix(char::is_whitespace)?;
            (!arg.contains('\n')).then_some((arg, following))
        })
    {
        if !argument.is_empty() {
            generic_type = Some(Box::new(parse_field_type(argument, depth + 1)?));
        }
        rest = following;
    }

    let pointer = rest.starts_with('*');
    if pointer {
        rest = &rest[1..];
    }
    let count = match rest.strip_prefix('[').and_then(|tail| tail.split_once(']')) {
        None | Some(("", _)) => 0,
        Some(("MAX_ITEM_STOCKS", _)) => 8,
        Some(("MAX_ABILITY_DRAFT_ABILITIES", _)) => 48,
        // Unknown engine constants retain Python's fixed bound for traversal.
        Some((count, _)) => count.trim().parse().unwrap_or(1024),
    };

    Ok(FieldType {
        base_type: base.trim().into(),
        generic_type,
        pointer,
        count,
    })
}

fn compile_shape(
    declaration: &FieldDeclaration,
    ty: &FieldType,
    link: Option<SerializerId>,
) -> Result<FieldShape, SendTableError> {
    let base_type = ty.base_type.as_ref();
    if let Some(id) = link {
        let pointer_type = matches!(
            base_type,
            "PhysicsRagdollPose_t"
                | "CBodyComponent"
                | "CEntityIdentity"
                | "CPhysicsComponent"
                | "CRenderComponent"
                | "CDOTAGamerules"
                | "CDOTAGameManager"
                | "CDOTASpectatorGraphManager"
                | "CPlayerLocalData"
                | "CPlayer_CameraServices"
                | "CDOTAGameRules"
        );
        return Ok(if ty.pointer || pointer_type {
            FieldShape::FixedTable(id)
        } else {
            FieldShape::VariableTable(id)
        });
    }

    let fixed_array = ty.count > 0 && base_type != "char";
    if !fixed_array && matches!(base_type, "CUtlVector" | "CNetworkUtlVectorBase") {
        let generic = ty.generic_type.as_ref().ok_or_else(|| {
            SendTableError::Malformed(format!(
                "variable-array field {:?} has no generic type (var_type={:?})",
                declaration.var_name, declaration.var_type,
            ))
        })?;
        return Ok(FieldShape::VariableArray(Decoder::for_array_element(
            &generic.base_type,
            &declaration.encoder,
        )));
    }

    let decoder = Decoder::for_field(
        base_type,
        &declaration.encoder,
        declaration.float_parameters,
    )
    .map_err(|source| SendTableError::Quantized {
        field: Arc::clone(&declaration.var_name),
        source,
    })?;
    Ok(if fixed_array {
        FieldShape::FixedArray(decoder)
    } else {
        FieldShape::Simple(decoder)
    })
}

fn check_signed_enum(field: &FieldDeclaration, shape: FieldShape) -> Result<(), SendTableError> {
    if matches!(shape, FieldShape::Simple(decoder) | FieldShape::FixedArray(decoder)
        | FieldShape::VariableArray(decoder) if decoder.reads_unsigned_varint())
    {
        return Err(SendTableError::Unsupported(format!(
            "field {:?} ({}) is a signed enum, which gem reads unsigned",
            field.var_name, field.var_type,
        )));
    }
    Ok(())
}

fn apply_alias(
    field: &mut FieldDeclaration,
    alias: &QuantizedFloatEncoderAliasT,
) -> Result<(), SendTableError> {
    let alias_params = FloatParameters {
        bit_count: Some(alias.bit_count()),
        flags: Some(alias.encode_flags()),
        low: Some(f64::from(alias.min_value())),
        high: Some(f64::from(alias.max_value())),
    };
    let own = field.float_parameters;
    if own.bit_count.is_none() {
        field.float_parameters = alias_params;
    } else if own != alias_params {
        let mut differences = Vec::new();
        alias_diff(
            &mut differences,
            "bit_count",
            own.bit_count,
            alias_params.bit_count,
        );
        alias_diff(
            &mut differences,
            "encode_flags",
            own.flags,
            alias_params.flags,
        );
        alias_diff(&mut differences, "low_value", own.low, alias_params.low);
        alias_diff(&mut differences, "high_value", own.high, alias_params.high);
        return Err(SendTableError::Unsupported(format!(
            "field {:?} names quantized-float alias {:?} but declares {}",
            field.var_name,
            alias.name(),
            differences.join(", "),
        )));
    }
    Ok(())
}

fn alias_diff<T: fmt::Display + PartialEq>(
    differences: &mut Vec<String>,
    key: &str,
    own: Option<T>,
    alias: Option<T>,
) {
    if own != alias {
        let show = |value: Option<T>| value.map_or_else(|| "None".into(), |v| v.to_string());
        differences.push(format!("{key}={} (the alias: {})", show(own), show(alias)));
    }
}

fn check_coord_sizes(params: ProtoCoordSizeParamsT) -> Result<(), SendTableError> {
    for (name, declared, expected) in [
        (
            "coord_integer_bits",
            params.coord_integer_bits,
            COORD_INTEGER_BITS,
        ),
        (
            "coord_fractional_bits",
            params.coord_fractional_bits,
            COORD_FRACTIONAL_BITS,
        ),
        (
            "normal_fractional_bits",
            params.normal_fractional_bits,
            NORMAL_FRACTIONAL_BITS,
        ),
        ("angle_bits", params.angle_bits, PRECISE_ANGLE_BITS),
    ] {
        if let Some(declared) = declared {
            if u32::try_from(declared) != Ok(expected) {
                return Err(SendTableError::Unsupported(format!(
                    "send tables declare {name}={declared}; gem decodes {name}={expected}"
                )));
            }
        }
    }
    Ok(())
}
