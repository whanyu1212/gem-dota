//! Private inspection adapters for cross-language replay-state tests.

use gem_core::state::{
    game_clock::{ClockError, GameClockTracker, GameRules},
    game_events::{EventValue, GameEvents},
    string_table::{StringTables, TableError},
};
use prost::Message;
use pyo3::exceptions::{
    PyEOFError, PyKeyError, PyNotImplementedError, PyOverflowError, PyValueError,
};
use pyo3::{IntoPyObjectExt, prelude::*};

fn decode<M: Message + Default>(data: &[u8]) -> PyResult<M> {
    M::decode(data).map_err(|e| PyValueError::new_err(e.to_string()))
}

fn table_error(error: TableError) -> PyErr {
    let msg = error.to_string();
    match error {
        TableError::Unknown(_) => PyKeyError::new_err(msg),
        TableError::Lzss => PyNotImplementedError::new_err(msg),
        TableError::Truncated { .. } => PyEOFError::new_err(msg),
        _ => PyValueError::new_err(msg),
    }
}

#[pyclass(name = "StringTables")]
#[derive(Default)]
struct NativeTables(StringTables);

type Entry<'a> = (i64, (&'a str, &'a [u8]));

#[pymethods]
impl NativeTables {
    #[new]
    fn new() -> Self {
        Self::default()
    }
    fn clear(&mut self) {
        self.0.clear();
    }
    fn create(&mut self, data: &[u8]) -> PyResult<usize> {
        Ok(self.0.create(&decode(data)?).map_err(table_error)?.index())
    }
    fn update(&mut self, data: &[u8]) -> PyResult<usize> {
        Ok(self.0.update(&decode(data)?).map_err(table_error)?.index())
    }
    fn items(&self, name: &str) -> Option<Vec<Entry<'_>>> {
        self.0.by_name(name).map(|t| {
            t.entries()
                .iter()
                .map(|e| (e.index, (e.key.as_str(), e.value.as_slice())))
                .collect()
        })
    }
}

#[pyclass(name = "GameEvents")]
#[derive(Default)]
struct NativeEvents(GameEvents);

type EventRow<'py> = (String, Vec<(String, Bound<'py, PyAny>)>);

#[pymethods]
impl NativeEvents {
    #[new]
    fn new() -> Self {
        Self::default()
    }
    fn register(&mut self, data: &[u8]) -> PyResult<()> {
        self.0.register(&decode(data)?);
        Ok(())
    }
    fn event<'py>(&self, py: Python<'py>, data: &[u8]) -> PyResult<Option<EventRow<'py>>> {
        let message = decode(data)?;
        let Some(event) = self.0.event(&message) else {
            return Ok(None);
        };
        let mut fields = Vec::new();
        for field in event.fields() {
            let (name, value) = field.map_err(|e| PyValueError::new_err(e.to_string()))?;
            let value = match value {
                EventValue::String(v) => v.into_bound_py_any(py),
                EventValue::Float(v) => v.into_bound_py_any(py),
                EventValue::Int(v) => v.into_bound_py_any(py),
                EventValue::Bool(v) => v.into_bound_py_any(py),
                EventValue::Uint64(v) => v.into_bound_py_any(py),
                _ => return Err(PyValueError::new_err("unknown native event value")),
            }?;
            fields.push((name.to_owned(), value));
        }
        Ok(Some((event.schema.name.clone(), fields)))
    }
}

type Fields = (
    Option<f64>,
    Option<f64>,
    Option<bool>,
    Option<i32>,
    Option<i32>,
);
fn game_rules(
    (game_start_time, game_time, paused, pause_start_tick, total_paused_ticks): Fields,
) -> GameRules {
    GameRules {
        game_start_time,
        game_time,
        paused,
        pause_start_tick,
        total_paused_ticks,
    }
}
pub(crate) fn clock_error(e: ClockError) -> PyErr {
    match e {
        ClockError::Nan => PyValueError::new_err(e.to_string()),
        ClockError::Overflow => PyOverflowError::new_err(e.to_string()),
    }
}

#[pyclass(name = "GameClockTracker")]
#[derive(Default)]
struct NativeClock(GameClockTracker);

#[pymethods]
impl NativeClock {
    #[new]
    fn new() -> Self {
        Self::default()
    }
    fn on_net_tick(&mut self, tick: u32) {
        self.0.on_net_tick(tick);
    }
    fn update(&mut self, fields: Fields, tick: u32) -> PyResult<()> {
        self.0.update(game_rules(fields), tick).map_err(clock_error)
    }
    fn observe_game_start(&mut self, fields: Fields, tick: u32) -> PyResult<bool> {
        self.0
            .observe_game_start(game_rules(fields), tick)
            .map_err(clock_error)
    }
    fn snapshot_tick_start(&mut self, fields: Option<Fields>) -> PyResult<()> {
        self.0
            .snapshot_tick_start(fields.map(game_rules))
            .map_err(clock_error)
    }
    fn combat_log_time(&mut self, time: Option<f64>, state: Option<i32>) -> PyResult<Option<i64>> {
        self.0.combat_log_time(time, state).map_err(clock_error)
    }
    fn finish(&mut self) {
        self.0.finish();
    }
    fn live(&self) -> [Option<i64>; 7] {
        [
            self.0.raw_time_s,
            self.0.game_time_s,
            self.0.tick_start_raw_s,
            self.0.opendota_start_s,
            self.0.combat_log_start_s,
            self.0.combat_log_time_s,
            self.0.duration_s,
        ]
    }
    fn pauses(&self) -> Vec<(i64, Option<i64>)> {
        self.0
            .clock
            .pauses
            .iter()
            .map(|p| (p.start_tick, p.end_tick))
            .collect()
    }
    fn game_time_at(&self, tick: i64) -> Option<f64> {
        self.0.clock.game_time_at(tick)
    }
    fn game_seconds_at(&self, tick: i64) -> PyResult<Option<i64>> {
        self.0.clock.game_seconds_at(tick).map_err(clock_error)
    }
    fn tick_at(&self, seconds: f64) -> PyResult<Option<i64>> {
        self.0.clock.tick_at(seconds).map_err(clock_error)
    }
    fn anchors(&self) -> (Option<u32>, Option<f64>, i64) {
        (
            self.0.clock.game_start_tick,
            self.0.clock.game_start_time_s,
            self.0.clock.net_tick_offset,
        )
    }
}

pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<NativeTables>()?;
    m.add_class::<NativeEvents>()?;
    m.add_class::<NativeClock>()
}
