//! Exact-tick evidence is independent of active intervals and modeled paths.
use super::{ExportBatch, StateIndex};
use crate::collectors::projectiles::Evidence;

impl StateIndex {
    pub(super) fn projectile_page(&self, table: &str, offset: usize) -> Option<ExportBatch> {
        let events = self.projectiles.iter().flat_map(|p| &p.events);
        let flights = self
            .projectiles
            .iter()
            .flat_map(|p| p.flights.iter().map(|f| (&p.events[f.event], f)));
        Some(match table {
            "projectile_pauses" => {
                let rows = self
                    .projectiles
                    .iter()
                    .flat_map(|p| &p.observed_clock.pauses);
                batch!(offset, rows, |p| {
                    start_tick: i64 = p.start_tick,
                    end_tick: i64 = p.end_tick,
                })
            }
            "projectile_events" => {
                let rows = events.map(|e| {
                    let (msg, handle, entity, attacks, point, vector) = match &e.data {
                        Evidence::Linear(l) => {
                            (471, Some(l.handle), l.entity_index, None, None, None)
                        }
                        Evidence::Tracking(s) => (
                            if s.from_location { 519 } else { 518 },
                            Some(s.handle),
                            None,
                            None,
                            None,
                            None,
                        ),
                        Evidence::Destroy { handle, tracking } => (
                            if *tracking { 571 } else { 472 },
                            Some(*handle),
                            None,
                            None,
                            None,
                            None,
                        ),
                        Evidence::Dodge {
                            entity_index,
                            attacks_only,
                        } => (473, None, Some(*entity_index), *attacks_only, None, None),
                        Evidence::ControlPoint {
                            handle,
                            point,
                            vector,
                        } => (622, Some(*handle), None, None, *point, *vector),
                    };
                    (e, msg, handle, entity, attacks, point, vector)
                });
                batch!(offset, rows, |(e, msg, h, idx, attacks, point, v)| {
                    event_id: u64 = e.id as u64,
                    tick: u32 = e.tick,
                    message_id: i32 = msg,
                    handle: i32 = h,
                    entity_index: i32 = idx,
                    attacks_only: bool = attacks,
                    control_point: i32 = point,
                    vector_x: f32 = v.map(|p| p.0),
                    vector_y: f32 = v.map(|p| p.1),
                    vector_z: f32 = v.map(|p| p.2),
                })
            }
            "linear_launches" => {
                let rows = flights.filter_map(|(e, f)| match &e.data {
                    Evidence::Linear(l) => Some((e, f, l)),
                    _ => None,
                });
                batch!(offset, rows, |(e, f, l)| {
                    event_id: u64 = e.id as u64,
                    tick: u32 = e.tick,
                    handle: i32 = l.handle,
                    entity_index: i32 = l.entity_index,
                    entity_handle: u32 = l.entity_handle,
                    origin_x: f32 = l.origin.map(|p| p.0),
                    origin_y: f32 = l.origin.map(|p| p.1),
                    origin_z: f32 = l.origin_z,
                    velocity_x: f32 = l.velocity.map(|p| p.0),
                    velocity_y: f32 = l.velocity.map(|p| p.1),
                    acceleration_x: f32 = l.acceleration.map(|p| p.0),
                    acceleration_y: f32 = l.acceleration.map(|p| p.1),
                    max_speed: f32 = l.max_speed,
                    distance: f32 = l.distance,
                    particle_index: u64 = l.particle_index,
                    supported: bool = l.supported,
                    end_tick: u32 = f.end,
                })
            }
            "tracking_launches" => {
                let rows = events.filter_map(|e| match &e.data {
                    Evidence::Tracking(s) => Some((e, s)),
                    _ => None,
                });
                batch!(offset, rows, |(e, s)| {
                    event_id: u64 = e.id as u64,
                    tick: u32 = e.tick,
                    handle: i32 = s.handle,
                    from_location: bool = s.from_location,
                    launch_tick: i32 = s.launch_tick,
                    source_handle: u32 = s.source_handle,
                    source_attachment: i32 = s.source_attachment,
                    target_handle: u32 = s.target_handle,
                    target_projectile_handle: i32 = s.target_projectile_handle,
                    ability_handle: u32 = s.ability_handle,
                    ability_class: &str = s.ability_class.as_deref(),
                    source_x: f32 = s.source_position.map(|p| p.0),
                    source_y: f32 = s.source_position.map(|p| p.1),
                    target_x: f32 = s.target_position.map(|p| p.0),
                    target_y: f32 = s.target_position.map(|p| p.1),
                    speed: i32 = s.speed,
                    is_attack: bool = s.is_attack,
                    dodgeable: bool = s.dodgeable,
                    particle_system_handle: i64 = s.particle,
                    expire_time: f32 = s.expire_time,
                    max_impact_time: f32 = s.max_impact_time,
                })
            }
            "tracking_estimates" => {
                let rows = flights.filter_map(|(e, f)| Some((e, f, f.path?)));
                batch!(offset, rows, |(e, f, p)| {
                    event_id: u64 = e.id as u64,
                    tick: u32 = e.tick,
                    end_tick: u32 = f.end,
                    origin_x: f32 = p.origin.0,
                    origin_y: f32 = p.origin.1,
                    destination_x: f32 = p.destination.0,
                    destination_y: f32 = p.destination.1,
                    duration_ticks: f64 = p.duration,
                    source_before_delta: bool = p.source_before_delta,
                })
            }
            _ => return None,
        })
    }
}
