//! Live teleport evidence from dota_modifiers.proto (Manta modifier.go and
//! Clarity Modifiers.java). Only the modifier history determines membership.

use std::sync::Arc;

use super::{ActiveModifier, NULL_HANDLE};
use crate::proto::{CMsgVector, CdotaModifierBuffTableEntry as Buff};

/// A reported channel plan. Its destination can differ from the eventual landing.
#[derive(Clone, Debug, PartialEq)]
pub struct Teleport {
    pub parent_handle: u32,
    pub index: i32,
    pub serial_num: i32,
    pub first_observed_tick: u32,
    pub observed_tick: u32,
    pub ability_handle: Option<u32>,
    pub ability_name: Option<Arc<str>>,
    pub creation_time_s: Option<f32>,
    pub channel_time_s: Option<f32>,
    pub reported_start: Option<(f64, f64)>,
    pub planned_destination: Option<(f64, f64)>,
    pub target_handle: Option<u32>,
    pub elapsed_s: Option<f64>,
    pub remaining_s: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Incoming {
    pub caster: u32,
    ability: u32,
    creation: u32,
    target: u32,
}

impl Incoming {
    pub fn from_buff(buff: &Buff, target: u32) -> Option<Self> {
        let caster = buff.caster.filter(|&h| h != NULL_HANDLE && h != target)?;
        Some(Self {
            caster,
            ability: buff.ability.filter(|&h| h != NULL_HANDLE)?,
            creation: buff.creation_time.filter(|t| t.is_finite())?.to_bits(),
            target,
        })
    }

    pub fn target_for(self, modifier: &ActiveModifier) -> Option<u32> {
        (self.caster == modifier.parent_handle
            && Some(self.caster) == modifier.caster_handle
            && Some(self.ability) == modifier.ability_handle
            && Some(self.creation) == modifier.creation_time_s().map(f32::to_bits))
        .then_some(self.target)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Channel {
    seconds: Option<u32>,
    start: Option<[u32; 2]>,
    end: Option<[u32; 2]>,
}

fn xy(v: CMsgVector) -> Option<[u32; 2]> {
    let (x, y) = (v.x?, v.y?);
    (x.is_finite() && y.is_finite()).then(|| [x.to_bits(), y.to_bits()])
}

fn world([x, y]: [u32; 2]) -> (f64, f64) {
    // Signed map coordinates share the scale of cell * 128 + offset, with
    // the origin at cell 128 on both axes. Verified against 7.41/7.42 packets.
    let axis = |bits| f64::from(f32::from_bits(bits)) + 16384.0;
    (axis(x), axis(y))
}

impl Channel {
    pub fn from_buff(buff: &Buff) -> Self {
        Self {
            seconds: buff
                .channel_time
                .filter(|t| t.is_finite() && *t > 0.0)
                .map(f32::to_bits),
            start: buff.v_start.and_then(xy),
            end: buff.v_end.and_then(xy),
        }
    }

    pub fn at(&self, m: &ActiveModifier, target_handle: Option<u32>, now: Option<f64>) -> Teleport {
        let creation_time_s = m.creation_time_s();
        let channel_time_s = self.seconds.map(f32::from_bits);
        let elapsed_s = now
            .zip(creation_time_s)
            .map(|(t, start)| (t - f64::from(start)).max(0.0));
        let remaining_s = channel_time_s
            .zip(elapsed_s)
            .map(|(duration, elapsed)| (f64::from(duration) - elapsed).max(0.0));
        Teleport {
            parent_handle: m.parent_handle,
            index: m.index,
            serial_num: m.serial_num,
            first_observed_tick: m.first_observed_tick,
            observed_tick: m.observed_tick,
            ability_handle: m.ability_handle,
            ability_name: m.ability_name.clone(),
            creation_time_s,
            channel_time_s,
            reported_start: self.start.map(world),
            planned_destination: self.end.map(world),
            target_handle,
            elapsed_s,
            remaining_s,
        }
    }
}
