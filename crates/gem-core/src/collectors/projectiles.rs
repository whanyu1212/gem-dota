//! Direct messages from dota_usermessages.proto (pinned Manta callbacks.go,
//! demo_packet.go and Clarity DotaS2EngineType.java). Same-priority messages
//! keep wire order. Only completed packets contribute entity anchors.

use std::{collections::HashMap, sync::Arc};

use prost::Message;

use super::fields::PositionPaths;
use crate::proto::{
    CMsgVector, CMsgVector2D, CdotaUserMsgCreateLinearProjectile as Create,
    CdotaUserMsgDestroyLinearProjectile as Destroy, CdotaUserMsgDodgeTrackingProjectiles as Dodge,
    CdotaUserMsgTeDestroyProjectile as End, CdotaUserMsgTeProjectile as Shot,
    CdotaUserMsgTeProjectileLoc as Loc, CdotaUserMsgUpdateLinearProjectileCpData as Update,
    EDotaUserMessages as Id,
};
use crate::replay::Replay;
use crate::state::entities::Entity;
use crate::state::game_clock::{GameClock, TICKS_PER_SECOND};

mod history;
use history::Path;
pub use history::{History, LinearFlight, ProjectileState, TrackingEstimate};
#[cfg(test)]
mod tests;

type Xy = (f32, f32);

const CREATE: u32 = Id::DotaUmCreateLinearProjectile as u32;
const DESTROY: u32 = Id::DotaUmDestroyLinearProjectile as u32;
const DODGE: u32 = Id::DotaUmDodgeTrackingProjectiles as u32;
const SHOT: u32 = Id::DotaUmTeProjectile as u32;
const LOC: u32 = Id::DotaUmTeProjectileLoc as u32;
const END: u32 = Id::DotaUmTeDestroyProjectile as u32;
const UPDATE: u32 = Id::DotaUmUpdateLinearProjectileCpData as u32;

pub(super) const fn accepts(id: u32) -> bool {
    matches!(id, CREATE | DESTROY | DODGE | SHOT | LOC | END | UPDATE)
}

/// The index in the ordered observation stream distinguishes handle generations.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub id: usize,
    pub tick: u32,
    pub data: Evidence,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Evidence {
    Linear(LinearLaunch),
    Tracking(TrackingLaunch),
    Destroy {
        handle: i32,
        tracking: bool,
    },
    Dodge {
        entity_index: i32,
        attacks_only: Option<bool>,
    },
    ControlPoint {
        handle: i32,
        point: Option<i32>,
        vector: Option<(f32, f32, f32)>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct LinearLaunch {
    pub handle: i32,
    pub entity_index: Option<i32>,
    pub entity_handle: Option<u32>,
    pub origin: Option<Xy>,
    pub origin_z: Option<f32>,
    pub velocity: Option<Xy>,
    pub acceleration: Option<Xy>,
    pub max_speed: Option<f32>,
    pub distance: Option<f32>,
    pub particle_index: Option<u64>,
    pub(crate) supported: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrackingLaunch {
    pub handle: i32,
    pub from_location: bool,
    pub launch_tick: Option<i32>,
    pub source_handle: Option<u32>,
    pub source_attachment: Option<i32>,
    pub target_handle: Option<u32>,
    pub target_projectile_handle: Option<i32>,
    pub ability_handle: Option<u32>,
    pub ability_class: Option<Arc<str>>,
    pub source_position: Option<Xy>,
    pub target_position: Option<Xy>,
    pub speed: Option<i32>,
    pub is_attack: Option<bool>,
    pub dodgeable: Option<bool>,
    pub particle: Option<i64>,
    pub expire_time: Option<f32>,
    pub max_impact_time: Option<f32>,
}

fn handle(value: Option<u32>) -> Option<u32> {
    value.filter(|&h| h != 0xff_ffff && h != u32::MAX)
}

fn number(value: Option<f32>) -> Option<f32> {
    value.filter(|v| v.abs() < f32::MAX)
}

fn vector(v: CMsgVector2D) -> Option<Xy> {
    Some((number(v.x)?, number(v.y)?))
}

fn position(v: CMsgVector) -> Option<Xy> {
    // Signed map space to the same XY used by CBodyComponent.
    let (x, y) = (v.x?, v.y?);
    (x.abs() <= 16384.0 && y.abs() <= 16384.0).then_some((x + 16384.0, y + 16384.0))
}

fn decode(id: u32, bytes: &[u8]) -> Result<Option<Evidence>, prost::DecodeError> {
    Ok(match id {
        CREATE => {
            let m = Create::decode(bytes)?;
            let acceleration = m.acceleration.and_then(vector);
            let supported =
                (m.acceleration.is_none() || acceleration == Some((0., 0.))) && m.max_speed() == 0.;
            m.handle.map(|handle| {
                Evidence::Linear(LinearLaunch {
                    handle,
                    entity_index: m.entindex.filter(|i| (0..16384).contains(i)),
                    entity_handle: None,
                    origin: m.origin.and_then(position),
                    origin_z: number(m.origin.and_then(|v| v.z)),
                    velocity: m.velocity.and_then(vector),
                    acceleration,
                    max_speed: number(m.max_speed),
                    distance: number(m.distance),
                    particle_index: m.particle_index,
                    supported,
                })
            })
        }
        DESTROY => Destroy::decode(bytes)?
            .handle
            .map(|handle| Evidence::Destroy {
                handle,
                tracking: false,
            }),
        END => End::decode(bytes)?.handle.map(|handle| Evidence::Destroy {
            handle,
            tracking: true,
        }),
        DODGE => {
            let m = Dodge::decode(bytes)?;
            m.entindex
                .filter(|i| (0..16384).contains(i))
                .map(|entity_index| Evidence::Dodge {
                    entity_index,
                    attacks_only: m.attacks_only,
                })
        }
        UPDATE => {
            let m = Update::decode(bytes)?;
            m.handle.map(|handle| Evidence::ControlPoint {
                handle,
                point: m.control_point,
                vector: m
                    .vector
                    .and_then(|v| Some((number(v.x)?, number(v.y)?, number(v.z)?))),
            })
        }
        SHOT => {
            let m = Shot::decode(bytes)?;
            m.handle.map(|h| {
                Evidence::Tracking(TrackingLaunch {
                    handle: h,
                    from_location: false,
                    launch_tick: m.launch_tick,
                    source_handle: handle(m.source),
                    source_attachment: m.source_attachment,
                    target_handle: handle(m.target),
                    target_projectile_handle: m.target_projectile_handle,
                    ability_handle: handle(m.ability),
                    ability_class: None,
                    source_position: None,
                    target_position: m.target_loc.and_then(position),
                    speed: m.move_speed,
                    is_attack: m.is_attack,
                    dodgeable: m.dodgeable,
                    particle: m.particle_system_handle,
                    expire_time: number(m.expire_time),
                    max_impact_time: number(m.maximpacttime),
                })
            })
        }
        LOC => {
            let m = Loc::decode(bytes)?;
            m.handle.map(|h| {
                Evidence::Tracking(TrackingLaunch {
                    handle: h,
                    from_location: true,
                    launch_tick: m.launch_tick,
                    source_handle: handle(m.source),
                    source_attachment: m.source_attachment,
                    target_handle: handle(m.target),
                    target_projectile_handle: None,
                    ability_handle: None,
                    ability_class: None,
                    source_position: m.source_loc.and_then(position),
                    target_position: m.target_loc.and_then(position),
                    speed: m.move_speed,
                    is_attack: m.is_attack,
                    dodgeable: m.dodgeable,
                    particle: m.particle_system_handle,
                    expire_time: number(m.expire_time),
                    max_impact_time: None,
                })
            })
        }
        _ => None,
    })
}

fn entity(replay: &Replay, h: Option<u32>) -> Option<&Entity> {
    replay
        .entity_manager
        .as_ref()?
        .find_by_handle(h?)
        .filter(|e| e.active)
}

#[derive(Default)]
struct Positions(HashMap<i32, PositionPaths>);

impl Positions {
    fn read(&mut self, replay: &Replay, h: Option<u32>) -> Option<Xy> {
        let e = entity(replay, h)?;
        let schema = replay.entity_manager.as_ref()?.schema();
        let serializer = e.serializer?;
        let (x, y) = self
            .0
            .entry(e.class_id)
            .or_insert_with(|| PositionPaths::resolve(schema, serializer))
            .read(e)?;
        ((0.0..=32768.).contains(&x) && (0.0..=32768.).contains(&y)).then_some((x as f32, y as f32))
    }
}

#[derive(Default)]
pub(super) struct Tracker {
    history: History,
    pending: Vec<(Evidence, Option<Xy>)>,
    positions: Option<Positions>,
    linear: HashMap<i32, usize>,
    tracking: HashMap<i32, usize>,
}

impl Tracker {
    pub(super) fn new(estimate: bool) -> Self {
        Self {
            positions: estimate.then(Positions::default),
            ..Self::default()
        }
    }

    pub(super) fn on_schema(&mut self) {
        if let Some(positions) = &mut self.positions {
            positions.0.clear();
        }
    }

    pub(super) fn observe(
        &mut self,
        replay: &Replay,
        id: u32,
        bytes: &[u8],
    ) -> Result<(), prost::DecodeError> {
        if let Some(data) = decode(id, bytes)? {
            // A source can leave in this very packet. Use only an exact serial
            // match and only as a fallback if packet-end resolution fails.
            let before = match (&data, &mut self.positions) {
                (Evidence::Tracking(shot), Some(p)) if !shot.from_location => {
                    p.read(replay, shot.source_handle)
                }
                _ => None,
            };
            self.pending.push((data, before));
        }
        Ok(())
    }

    pub(super) fn packet_end(&mut self, replay: &Replay) {
        let tick = replay.tick;
        self.history.observe_clock(tick, replay.clock.is_paused());
        for (mut data, before) in self.pending.drain(..) {
            let id = self.history.events.len();
            match &mut data {
                Evidence::Linear(l) => {
                    if let Some(i) = l.entity_index
                        && let Some(m) = &replay.entity_manager
                        && let Some(e) = m.find(i as u32).filter(|e| e.active)
                    {
                        l.entity_handle = Some(e.handle());
                    }
                    self.history.close(self.linear.remove(&l.handle), tick);
                    self.linear.insert(l.handle, self.history.open(id, None));
                }
                Evidence::Tracking(s) => {
                    s.ability_class =
                        entity(replay, s.ability_handle).map(|e| e.class_name.clone());
                    if let Some(p) = &mut self.positions {
                        self.history.close(self.tracking.remove(&s.handle), tick);
                        if let Some(path) = Path::resolve(s, replay, p, before) {
                            self.tracking
                                .insert(s.handle, self.history.open(id, Some(path)));
                        }
                    }
                }
                Evidence::Destroy { handle, tracking } => {
                    let active = if *tracking {
                        &mut self.tracking
                    } else {
                        &mut self.linear
                    };
                    self.history.close(active.remove(handle), tick);
                }
                Evidence::Dodge { .. } | Evidence::ControlPoint { .. } => {}
            }
            self.history.events.push(Event { id, tick, data });
        }
    }

    pub(super) fn finish(mut self, replay: &Replay) -> History {
        self.history.index(replay);
        self.history
    }
}
