use pyo3::prelude::*;

/// Returns the version of the compiled Rust replay engine.
#[pyfunction]
fn engine_version() -> &'static str {
    gem_core::engine_version()
}

/// Internal PyO3 extension module for gem.
#[pymodule]
fn _gem_native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(engine_version, m)?)?;
    Ok(())
}
