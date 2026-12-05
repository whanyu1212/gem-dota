//! Live ward observations in replay callback order.

use crate::schema::SendTableSchema;
use crate::state::entities::{Entity, EntityOp};

use super::fields::{as_unsigned32, integer, world_position};

/// The network class of a ward.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WardType {
    Observer,
    Sentry,
}

impl WardType {
    /// The ward type name used by the Python result model.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Observer => "observer",
            Self::Sentry => "sentry",
        }
    }
}

/// A live ward's fields at one entity callback.
///
/// This includes repeated observations of the same slot and serial. Team,
/// position and owner handle are absent when their fields cannot be read.
#[derive(Debug, Clone, PartialEq)]
pub struct WardObservation {
    pub tick: u32,
    pub index: u32,
    pub serial: u32,
    pub op: EntityOp,
    pub ward_type: WardType,
    pub team: Option<i64>,
    pub position: Option<(f64, f64)>,
    pub owner_handle: Option<u32>,
}

/// Retains each live observation, including updates to already known slots.
#[derive(Debug, Default)]
pub(super) struct WardCollector {
    pub(super) observations: Vec<WardObservation>,
}

impl WardCollector {
    pub(super) fn on_entity(
        &mut self,
        tick: u32,
        schema: &SendTableSchema,
        entity: &Entity,
        op: EntityOp,
    ) {
        let ward_type = match entity.class_name.as_ref() {
            "CDOTA_NPC_Observer_Ward" => WardType::Observer,
            "CDOTA_NPC_Observer_Ward_TrueSight" => WardType::Sentry,
            _ => return,
        };
        if op.has(EntityOp::DELETED) {
            return;
        }

        // The Python extractor treats a create with no life state as alive.
        let life_state = integer(entity, schema, "m_lifeState")
            .unwrap_or_else(|| if op.has(EntityOp::CREATED) { 0 } else { 2 });
        if life_state != 0 {
            return;
        }
        self.observations.push(WardObservation {
            tick,
            index: entity.index,
            serial: entity.serial,
            op,
            ward_type,
            team: integer(entity, schema, "m_iTeamNum"),
            position: world_position(entity, schema),
            owner_handle: entity.get(schema, "m_hOwnerEntity").and_then(as_unsigned32),
        });
    }
}

#[cfg(test)]
mod tests;
