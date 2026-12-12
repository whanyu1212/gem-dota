mod assembled_bridge;
mod collectors;
mod match_bridge;
mod replay;
mod schema;
mod state;
mod world_bridge;

use std::collections::HashSet;

use gem_core::binary::{
    BinaryError, BitReader, DemoStream, read_inner_messages as core_read_inner_messages,
    read_inner_messages_filtered, read_replay_file,
};
use pyo3::exceptions::{PyEOFError, PyOSError, PyOverflowError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyType};

fn binary_err_to_py(err: BinaryError) -> PyErr {
    let msg = err.to_string();
    match err {
        BinaryError::BufferRead(_) | BinaryError::TruncatedReplay(_) => PyEOFError::new_err(msg),
        BinaryError::VarintOverflow(_) => PyOverflowError::new_err(msg),
        BinaryError::Io(_) => PyOSError::new_err(msg),
        BinaryError::InvalidMagic { .. }
        | BinaryError::EmptyReplay
        | BinaryError::CorruptSnappy(_)
        | BinaryError::OversizedFrame(_)
        | BinaryError::InvalidBitWidth(_) => PyValueError::new_err(msg),
    }
}

/// Returns the version of the compiled Rust replay engine.
#[pyfunction]
fn engine_version() -> &'static str {
    gem_core::engine_version()
}

/// Internal PyO3 wrapper around `gem_core::binary::BitReader` for differential tests.
#[pyclass(name = "BitReader")]
struct NativeBitReader {
    buf: Vec<u8>,
    pos: usize,
    bit_val: u64,
    bit_count: u32,
}

impl NativeBitReader {
    fn with_reader<T>(
        &mut self,
        f: impl FnOnce(&mut BitReader<'_>) -> Result<T, BinaryError>,
    ) -> PyResult<T> {
        self.with_reader_result(f).map_err(binary_err_to_py)
    }

    fn with_reader_result<T, E>(
        &mut self,
        f: impl FnOnce(&mut BitReader<'_>) -> Result<T, E>,
    ) -> Result<T, E> {
        let mut reader = self.as_reader();
        let result = f(&mut reader);
        let (pos, bit_val, bit_count) = reader.parts();
        self.pos = pos;
        self.bit_val = bit_val;
        self.bit_count = bit_count;
        result
    }

    fn as_reader(&self) -> BitReader<'_> {
        BitReader::from_parts(&self.buf, self.pos, self.bit_val, self.bit_count)
    }
}

#[pymethods]
impl NativeBitReader {
    #[new]
    fn new(buf: &[u8]) -> Self {
        Self {
            buf: buf.to_vec(),
            pos: 0,
            bit_val: 0,
            bit_count: 0,
        }
    }

    fn read_bits(&mut self, n: u32) -> PyResult<u32> {
        self.with_reader(|r| r.read_bits(n))
    }

    fn read_boolean(&mut self) -> PyResult<bool> {
        self.with_reader(|r| r.read_boolean())
    }

    fn read_bytes<'py>(&mut self, py: Python<'py>, n: usize) -> PyResult<Bound<'py, PyBytes>> {
        let bytes = self.with_reader(|r| r.read_bytes(n))?;
        Ok(PyBytes::new(py, &bytes))
    }

    fn skip_bytes(&mut self, n: usize) -> PyResult<()> {
        self.with_reader(|r| r.skip_bytes(n))
    }

    fn read_bits_as_bytes<'py>(
        &mut self,
        py: Python<'py>,
        n: usize,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let bytes = self.with_reader(|r| r.read_bits_as_bytes(n))?;
        Ok(PyBytes::new(py, &bytes))
    }

    fn read_le_uint32(&mut self) -> PyResult<u32> {
        self.with_reader(|r| r.read_le_uint32())
    }

    fn read_le_uint64(&mut self) -> PyResult<u64> {
        self.with_reader(|r| r.read_le_uint64())
    }

    fn read_varuint32(&mut self) -> PyResult<u32> {
        self.with_reader(|r| r.read_varuint32())
    }

    fn read_varint32(&mut self) -> PyResult<i32> {
        self.with_reader(|r| r.read_varint32())
    }

    fn read_varuint64(&mut self) -> PyResult<u64> {
        self.with_reader(|r| r.read_varuint64())
    }

    fn read_varint64(&mut self) -> PyResult<i64> {
        self.with_reader(|r| r.read_varint64())
    }

    fn read_ubit_var(&mut self) -> PyResult<u32> {
        self.with_reader(|r| r.read_ubit_var())
    }

    fn read_ubit_var_fp(&mut self) -> PyResult<u32> {
        self.with_reader(|r| r.read_ubit_var_fp())
    }

    fn read_float(&mut self) -> PyResult<f32> {
        self.with_reader(|r| r.read_float())
    }

    fn read_coord(&mut self) -> PyResult<f64> {
        self.with_reader(|r| r.read_coord())
    }

    fn read_angle(&mut self, n: u32) -> PyResult<f64> {
        self.with_reader(|r| r.read_angle(n))
    }

    fn read_normal(&mut self) -> PyResult<f64> {
        self.with_reader(|r| r.read_normal())
    }

    fn read_3bit_normal(&mut self) -> PyResult<[f64; 3]> {
        self.with_reader(|r| r.read_3bit_normal())
    }

    fn read_string(&mut self) -> PyResult<String> {
        self.with_reader(|r| r.read_string())
    }

    fn peek_bits(&mut self, n: u32) -> PyResult<u32> {
        self.with_reader(|r| r.peek_bits(n))
    }

    fn skip_bits(&mut self, n: u32) -> PyResult<()> {
        self.with_reader(|r| r.skip_bits(n))
    }

    fn rem_bits(&self) -> u64 {
        self.as_reader().rem_bits()
    }

    fn position(&self) -> String {
        self.as_reader().position()
    }
}

/// Internal PyO3 wrapper around `gem_core::binary::DemoStream` for differential tests.
#[pyclass(name = "DemoStream")]
struct NativeDemoStream {
    buf: Vec<u8>,
    pos: usize,
}

#[pymethods]
impl NativeDemoStream {
    #[classmethod]
    fn from_bytes(_cls: &Bound<'_, PyType>, data: &[u8]) -> PyResult<Self> {
        let buf = data.to_vec();
        let stream = DemoStream::new(&buf).map_err(binary_err_to_py)?;
        let pos = stream.pos();
        Ok(Self { buf, pos })
    }

    #[classmethod]
    fn from_path(_cls: &Bound<'_, PyType>, path: &str) -> PyResult<Self> {
        let buf = read_replay_file(path).map_err(binary_err_to_py)?;
        let stream = DemoStream::new(&buf).map_err(binary_err_to_py)?;
        let pos = stream.pos();
        Ok(Self { buf, pos })
    }

    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__<'py>(
        &mut self,
        py: Python<'py>,
    ) -> PyResult<Option<(u32, u32, Bound<'py, PyBytes>)>> {
        let mut stream = DemoStream::from_raw_parts(&self.buf, self.pos);
        let next = stream.next_message();
        self.pos = stream.pos();
        match next.map_err(binary_err_to_py)? {
            Some(msg) => Ok(Some((
                msg.tick,
                msg.msg_type,
                PyBytes::new(py, msg.data.as_ref()),
            ))),
            None => Ok(None),
        }
    }

    fn close(&mut self) {
        self.buf.clear();
        self.pos = 0;
    }
}

/// Unpacks `CDemoPacket.data` into `(type_id, payload)` pairs, optionally filtering kept IDs.
#[pyfunction]
#[pyo3(signature = (data, keep_types = None))]
fn read_inner_messages<'py>(
    py: Python<'py>,
    data: &[u8],
    keep_types: Option<HashSet<u32>>,
) -> PyResult<Vec<(u32, Bound<'py, PyBytes>)>> {
    let msgs = match keep_types {
        Some(ref kept) => read_inner_messages_filtered(data, |id| kept.contains(&id)),
        None => core_read_inner_messages(data),
    }
    .map_err(binary_err_to_py)?;

    Ok(msgs
        .into_iter()
        .map(|m| (m.type_id, PyBytes::new(py, &m.data)))
        .collect())
}

/// Internal PyO3 extension module for gem.
#[pymodule]
fn _gem_native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(engine_version, m)?)?;
    m.add_function(wrap_pyfunction!(read_inner_messages, m)?)?;
    m.add_class::<NativeBitReader>()?;
    m.add_class::<NativeDemoStream>()?;
    replay::register(m)?;
    collectors::register(m)?;
    match_bridge::register(m)?;
    assembled_bridge::register(m)?;
    schema::register(m)?;
    state::register(m)?;
    world_bridge::register(m)?;
    Ok(())
}
