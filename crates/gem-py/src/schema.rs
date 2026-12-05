mod field_reader;

pub(crate) use field_reader::snapshot;

use gem_core::binary::BitReader;
use gem_core::proto::QuantizedFloatEncoderAliasT;
use gem_core::schema::{
    Decoder, FieldShape, FieldValue, FloatParameters, QuantizedFloatDecoder, SendTableError,
    SendTableSchema,
};
use pyo3::IntoPyObjectExt;
use pyo3::exceptions::{PyIndexError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::PyBytes;

use crate::binary_err_to_py;

type Alias = (String, i32, i32, f32, f32);
type Settings = (Option<i32>, Option<i32>, Option<f64>, Option<f64>);
type FieldMetadata<'a> = (
    &'a str,
    &'a str,
    &'a str,
    &'a str,
    i32,
    &'a str,
    Settings,
    &'a str,
    String,
    &'static str,
);

fn decode_value<'py>(
    py: Python<'py>,
    decoder: Decoder,
    data: &[u8],
) -> PyResult<(Bound<'py, PyAny>, u64)> {
    let mut reader = BitReader::new(data);
    let value = decoder.decode(&mut reader).map_err(binary_err_to_py)?;
    Ok((field_value_to_py(py, &value)?, reader.bit_pos()))
}

fn field_value_to_py<'py>(py: Python<'py>, value: &FieldValue) -> PyResult<Bound<'py, PyAny>> {
    match value {
        FieldValue::Bool(value) => (*value).into_bound_py_any(py),
        FieldValue::Signed(value) => (*value).into_bound_py_any(py),
        FieldValue::Unsigned(value) => (*value).into_bound_py_any(py),
        FieldValue::Float(value) => (*value).into_bound_py_any(py),
        FieldValue::String(value) => value.as_str().into_bound_py_any(py),
        FieldValue::Bytes(value) => Ok(PyBytes::new(py, value).into_any()),
        FieldValue::Vector2(value) => value.as_slice().into_bound_py_any(py),
        FieldValue::Vector3(value) => value.as_slice().into_bound_py_any(py),
        FieldValue::Vector4(value) => value.as_slice().into_bound_py_any(py),
        _ => Err(PyValueError::new_err("unknown native field value type")),
    }
}

/// Internal schema inspection for Python differential tests.
#[pyclass(name = "SendTableSchema")]
struct NativeSendTables(SendTableSchema);

#[pymethods]
impl NativeSendTables {
    fn roots(&self) -> Vec<(&str, usize)> {
        self.0
            .roots()
            .iter()
            .map(|id| {
                let index = id.index();
                (self.0.serializers()[index].name.as_ref(), index)
            })
            .collect()
    }

    fn serializer(&self, index: usize) -> PyResult<(&str, i32, Vec<usize>)> {
        let serializer = self
            .0
            .serializers()
            .get(index)
            .ok_or_else(|| PyIndexError::new_err("serializer index out of range"))?;
        let fields = serializer.fields.iter().map(|id| id.index()).collect();
        Ok((&serializer.name, serializer.version, fields))
    }

    fn field(&self, index: usize) -> PyResult<(FieldMetadata<'_>, Option<usize>)> {
        let field = self
            .0
            .fields()
            .get(index)
            .ok_or_else(|| PyIndexError::new_err("field index out of range"))?;
        let declaration = &field.declaration;
        let params = declaration.float_parameters;
        Ok((
            (
                &declaration.var_name,
                &declaration.var_type,
                &declaration.send_node,
                &declaration.serializer_name,
                declaration.serializer_version,
                &declaration.encoder,
                (params.bit_count, params.flags, params.low, params.high),
                &declaration.parent_name,
                field.field_type.to_string(),
                field.shape.name(),
            ),
            field.shape.serializer().map(|id| id.index()),
        ))
    }

    fn decode<'py>(
        &self,
        py: Python<'py>,
        index: usize,
        role: &str,
        data: &[u8],
    ) -> PyResult<(Bound<'py, PyAny>, u64)> {
        let field = self
            .0
            .fields()
            .get(index)
            .ok_or_else(|| PyIndexError::new_err("field index out of range"))?;
        let decoder = match (field.shape, role) {
            (FieldShape::Simple(decoder) | FieldShape::FixedArray(decoder), "value")
            | (FieldShape::VariableArray(decoder), "child") => decoder,
            (FieldShape::FixedTable(_), "base") => Decoder::BOOLEAN,
            (FieldShape::VariableTable(_) | FieldShape::VariableArray(_), "base") => {
                Decoder::UNSIGNED
            }
            _ => {
                return Err(PyValueError::new_err(
                    "field does not have a decoder for that role",
                ));
            }
        };
        decode_value(py, decoder, data)
    }
}

#[pyfunction]
#[pyo3(signature = (data, game_build=0, aliases=None))]
fn parse_send_tables(
    data: &[u8],
    game_build: i32,
    aliases: Option<Vec<Alias>>,
) -> PyResult<NativeSendTables> {
    let aliases: Vec<_> = aliases
        .unwrap_or_default()
        .into_iter()
        .map(
            |(name, bit_count, encode_flags, min_value, max_value)| QuantizedFloatEncoderAliasT {
                name: Some(name),
                bit_count: Some(bit_count),
                encode_flags: Some(encode_flags),
                min_value: Some(min_value),
                max_value: Some(max_value),
                validate: None,
            },
        )
        .collect();
    gem_core::schema::parse_send_tables(data, game_build, &aliases)
        .map(NativeSendTables)
        .map_err(|error| match error {
            SendTableError::Binary(source) => binary_err_to_py(source),
            other => PyValueError::new_err(other.to_string()),
        })
}

#[pyfunction]
#[pyo3(signature = (base_type, data, encoder = "", bit_count = None))]
fn decode_field<'py>(
    py: Python<'py>,
    base_type: &str,
    data: &[u8],
    encoder: &str,
    bit_count: Option<i32>,
) -> PyResult<(Bound<'py, PyAny>, u64)> {
    let params = FloatParameters {
        bit_count,
        ..FloatParameters::default()
    };
    let decoder = Decoder::for_field(base_type, encoder, params)
        .map_err(|error| PyValueError::new_err(error.to_string()))?;
    decode_value(py, decoder, data)
}

/// Internal quantized-float inspection for Python differential tests.
#[pyclass(name = "QuantizedFloatDecoder")]
struct NativeQuantizedFloat(QuantizedFloatDecoder);

#[pymethods]
impl NativeQuantizedFloat {
    #[new]
    #[pyo3(signature = (bit_count=None, flags=None, low=None, high=None))]
    fn new(
        bit_count: Option<i32>,
        flags: Option<i32>,
        low: Option<f64>,
        high: Option<f64>,
    ) -> PyResult<Self> {
        QuantizedFloatDecoder::new(
            bit_count.unwrap_or_default(),
            flags.unwrap_or_default(),
            low.unwrap_or(0.0),
            high.unwrap_or(1.0),
        )
        .map(Self)
        .map_err(|error| PyValueError::new_err(error.to_string()))
    }

    fn settings(&self) -> (u32, i32, f64, f64) {
        (
            self.0.bit_count(),
            self.0.flags(),
            self.0.low(),
            self.0.high(),
        )
    }

    fn decode(&self, data: &[u8], offset: u32) -> PyResult<(f64, u64)> {
        let mut reader = BitReader::new(data);
        reader
            .skip_bytes((offset / 8) as usize)
            .map_err(binary_err_to_py)?;
        reader.read_bits(offset % 8).map_err(binary_err_to_py)?;
        let value = self.0.decode(&mut reader).map_err(binary_err_to_py)?;
        Ok((value, reader.bit_pos()))
    }
}

pub(super) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<NativeSendTables>()?;
    module.add_class::<NativeQuantizedFloat>()?;
    module.add_function(wrap_pyfunction!(parse_send_tables, module)?)?;
    module.add_function(wrap_pyfunction!(decode_field, module)?)?;
    field_reader::register(module)
}
