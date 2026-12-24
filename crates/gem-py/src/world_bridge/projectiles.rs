//! Materialize only the projectile observations and flights selected by Rust.
use gem_core::collectors::projectiles::{Event, Evidence, ProjectileState};
use pyo3::prelude::*;
use pyo3::types::{PyList, PyTuple};

fn event(py: Python<'_>, row: Event) -> PyResult<Bound<'_, PyTuple>> {
    let id = row.id;
    let tick = row.tick;
    match row.data {
        Evidence::Linear(l) => (
            "linear",
            (
                id,
                tick,
                l.handle,
                l.entity_index,
                l.entity_handle,
                l.origin,
                l.origin_z,
                l.velocity,
                l.acceleration,
                l.max_speed,
                l.distance,
                l.particle_index,
            ),
        )
            .into_pyobject(py),
        Evidence::Tracking(s) => (
            "tracking",
            (
                id,
                tick,
                s.handle,
                s.from_location,
                s.launch_tick,
                s.source_handle,
                s.source_attachment,
                s.target_handle,
                s.target_projectile_handle,
                s.ability_handle,
                s.ability_class.as_deref(),
            ),
            (
                s.source_position,
                s.target_position,
                s.speed,
                s.is_attack,
                s.dodgeable,
                s.particle,
                s.expire_time,
                s.max_impact_time,
            ),
        )
            .into_pyobject(py),
        Evidence::Dodge {
            entity_index,
            attacks_only,
        } => ("dodge", (id, tick, entity_index, attacks_only)).into_pyobject(py),
        Evidence::Destroy { handle, tracking } => {
            ("destroy", (id, tick, handle, tracking)).into_pyobject(py)
        }
        Evidence::ControlPoint {
            handle,
            point,
            vector,
        } => ("control", (id, tick, handle, point, vector)).into_pyobject(py),
    }
}

pub(super) fn materialize(py: Python<'_>, state: ProjectileState) -> PyResult<Bound<'_, PyTuple>> {
    let events = PyList::empty(py);
    for e in state.events {
        events.append(event(py, e)?)?;
    }
    let linear = PyList::empty(py);
    for f in state.linear {
        linear.append((event(py, f.launch)?, f.estimated_position))?;
    }
    let estimates = if let Some(flights) = state.estimated_tracking {
        let rows = PyList::empty(py);
        for f in flights {
            rows.append((
                event(py, f.launch)?,
                f.origin,
                f.destination,
                f.position,
                f.source_before_delta,
            ))?;
        }
        Some(rows)
    } else {
        None
    };
    (events, linear, estimates).into_pyobject(py)
}
