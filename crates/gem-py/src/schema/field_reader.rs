use gem_core::schema::{
    FieldPath, FieldPathError, FieldReadError, FieldReader, FieldSlot, FieldState, read_field_paths,
};
use pyo3::IntoPyObjectExt;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyList;

use super::{NativeSendTables, field_value_to_py};
use crate::{NativeBitReader, binary_err_to_py};

fn path_error_to_py(error: FieldPathError) -> PyErr {
    match error {
        FieldPathError::Binary(source) => binary_err_to_py(source),
        other => PyValueError::new_err(other.to_string()),
    }
}

fn field_error_to_py(error: FieldReadError) -> PyErr {
    match error {
        FieldReadError::Path(source) => path_error_to_py(source),
        FieldReadError::Value(source) => binary_err_to_py(source),
        other => PyValueError::new_err(other.to_string()),
    }
}

#[pyfunction(name = "read_field_paths")]
fn read_native_paths(reader: &mut NativeBitReader) -> PyResult<Vec<Vec<i32>>> {
    let paths = reader
        .with_reader_result(read_field_paths)
        .map_err(path_error_to_py)?;
    Ok(paths
        .into_iter()
        .map(|path| path.indices().to_vec())
        .collect())
}

#[pyclass(name = "FieldState")]
#[derive(Default)]
struct NativeFieldState {
    tree: FieldState,
    fields: FieldReader,
}

#[pymethods]
impl NativeFieldState {
    #[new]
    fn new() -> Self {
        Self::default()
    }

    fn read_fields(
        &mut self,
        reader: &mut NativeBitReader,
        schema: &NativeSendTables,
        serializer: &str,
    ) -> PyResult<()> {
        let schema = &schema.0;
        let id = schema
            .serializer_id(serializer)
            .ok_or_else(|| PyValueError::new_err(format!("unknown serializer {serializer:?}")))?;
        reader
            .with_reader_result(|reader| {
                self.fields.read_fields(reader, schema, id, &mut self.tree)
            })
            .map_err(field_error_to_py)
    }

    fn get<'py>(&self, py: Python<'py>, indices: Vec<i32>) -> PyResult<Option<Bound<'py, PyAny>>> {
        let path = FieldPath::try_from(indices.as_slice()).map_err(path_error_to_py)?;
        self.tree
            .get(&path)
            .map(|value| field_value_to_py(py, value))
            .transpose()
    }

    fn updated_paths(&self) -> Option<Vec<Vec<i32>>> {
        self.tree
            .updated_paths()
            .map(|paths| paths.iter().map(|path| path.indices().to_vec()).collect())
    }

    fn snapshot<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        snapshot(py, &self.tree)
    }
}

pub(crate) fn snapshot<'py>(py: Python<'py>, state: &FieldState) -> PyResult<Bound<'py, PyAny>> {
    let length = state
        .length()
        .map(|value| field_value_to_py(py, value))
        .transpose()?;
    let slots = PyList::empty(py);
    for slot in state.slots() {
        match slot {
            FieldSlot::Empty => slots.append(py.None())?,
            FieldSlot::Value(value) => slots.append(field_value_to_py(py, value)?)?,
            FieldSlot::Child(child) => slots.append(snapshot(py, child)?)?,
        }
    }
    (length, slots).into_bound_py_any(py)
}

pub(super) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<NativeFieldState>()?;
    module.add_function(wrap_pyfunction!(read_native_paths, module)?)?;
    Ok(())
}
