//! Ward lifecycle and live observations in replay callback order.
//! References: OpenDota's Wards.java and Parse.java (buildWardEntry).

mod identity;

use std::collections::{HashMap, VecDeque};

use crate::schema::{FieldPath, SendTableSchema, SerializerId};
use crate::state::{
    combat_log::{CombatLogEntry, CombatLogType},
    entities::{Entity, EntityManager, EntityOp, resolve_field},
    string_table::StringTables,
};

use super::fields::{PositionPaths, UNCOMPUTED_SIG, as_unsigned32, read_integer};
use super::visibility::HERO_PREFIX;
use identity::WardOwners;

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

    fn from_target(name: &str) -> Option<Self> {
        match name {
            "npc_dota_observer_wards" => Some(Self::Observer),
            "npc_dota_sentry_wards" => Some(Self::Sentry),
            _ => None,
        }
    }

    fn lifespan_ticks(self) -> u32 {
        match self {
            Self::Observer => 360 * 30,
            Self::Sentry => 420 * 30,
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

/// One placement in callback order, including its eventual departure if observed.
#[derive(Debug, Clone, PartialEq)]
pub struct WardEvent {
    pub tick: u32,
    /// Owner's player slot at placement, or -1 for an unresolved owner.
    pub player_id: i64,
    pub placer: String,
    /// True when the final player map supplied the name after placement.
    pub placer_backfilled: bool,
    pub ward_type: WardType,
    pub team: i64,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub expires_tick: Option<u32>,
    pub killed_tick: Option<u32>,
    pub killer: String,
    /// Damage source of the combat-log death paired with the departure.
    pub left_attacker: Option<String>,
    /// Owner's player slot at departure, or -1 when it no longer resolves.
    pub left_player_id: Option<i64>,
}

#[derive(Debug)]
struct Departure {
    tick: u32,
    event: usize,
    ward_type: WardType,
    owner_id: i64,
}

#[derive(Debug)]
struct WardDeath {
    attacker: String,
    source: String,
}

impl WardEvent {
    fn record_departure(&mut self, left: &Departure, death: Option<WardDeath>) {
        self.left_player_id = Some(left.owner_id);
        let expired = match death {
            Some(death) => {
                self.left_attacker = Some(death.source);
                if WardType::from_target(&death.attacker).is_some() {
                    true
                } else {
                    self.killer = death.attacker;
                    false
                }
            }
            None => left.tick.saturating_sub(self.tick) >= self.ward_type.lifespan_ticks() - 30,
        };
        if expired {
            self.expires_tick = Some(left.tick);
        } else {
            self.killed_tick = Some(left.tick);
        }
    }
}

#[derive(Debug)]
struct WardPaths {
    life_state: Option<FieldPath>,
    owner_handle: Option<FieldPath>,
    team: Option<FieldPath>,
    position: PositionPaths,
}

impl WardPaths {
    fn resolve(schema: &SendTableSchema, serializer: SerializerId) -> Self {
        let field = |name: &str| resolve_field(schema, serializer, name);
        Self {
            life_state: field("m_lifeState"),
            owner_handle: field("m_hOwnerEntity"),
            team: field("m_iTeamNum"),
            position: PositionPaths::resolve(schema, serializer),
        }
    }

    fn position(&self, entity: &Entity) -> Option<(f64, f64)> {
        self.position.read(entity)
    }
}

#[derive(Debug, Default)]
pub(super) struct WardCollector {
    observations: Vec<WardObservation>,
    events: Vec<WardEvent>,
    /// The placement record for each slot whose previous life state was alive.
    active: HashMap<u32, usize>,
    ward_paths: Vec<Option<WardPaths>>,
    owners: WardOwners,
    pending: Vec<Departure>,
    deaths: [VecDeque<WardDeath>; 2],
}

impl WardCollector {
    pub(super) fn on_schema(&mut self) {
        self.ward_paths.clear();
        self.owners.on_schema();
    }

    pub(super) fn on_entity(
        &mut self,
        tick: u32,
        manager: &EntityManager,
        tables: Option<&StringTables>,
        entity: &Entity,
        op: EntityOp,
    ) {
        self.on_entity_with_sig(tick, manager, tables, entity, op, UNCOMPUTED_SIG);
    }

    pub(super) fn on_entity_with_sig(
        &mut self,
        tick: u32,
        manager: &EntityManager,
        tables: Option<&StringTables>,
        entity: &Entity,
        op: EntityOp,
        path_sig: u64,
    ) {
        let schema = manager.schema();
        let ward_type = match entity.class_name.as_ref() {
            "CDOTA_NPC_Observer_Ward" => WardType::Observer,
            "CDOTA_NPC_Observer_Ward_TrueSight" => WardType::Sentry,
            name if name.starts_with(HERO_PREFIX) => {
                self.owners
                    .observe_hero(schema, tables, entity, op, path_sig);
                return;
            }
            _ => return,
        };
        self.flush(Some(tick));
        if op.has(EntityOp::DELETED) {
            self.active.remove(&entity.index);
            return;
        }
        let paths = entity.serializer.map(|serializer| {
            let idx = serializer.index();
            if idx >= self.ward_paths.len() {
                self.ward_paths.resize_with(idx + 1, || None);
            }
            self.ward_paths[idx].get_or_insert_with(|| WardPaths::resolve(schema, serializer))
        });
        let life_state = paths
            .as_ref()
            .and_then(|p| read_integer(entity, &p.life_state))
            .unwrap_or_else(|| if op.has(EntityOp::CREATED) { 0 } else { 2 });
        let owner_handle = paths
            .as_ref()
            .and_then(|p| p.owner_handle.as_ref())
            .and_then(|path| entity.state.get(path))
            .and_then(as_unsigned32);
        if life_state == 0 {
            let observation = WardObservation {
                tick,
                index: entity.index,
                serial: entity.serial,
                op,
                ward_type,
                team: paths.as_ref().and_then(|p| read_integer(entity, &p.team)),
                position: paths.as_ref().and_then(|p| p.position(entity)),
                owner_handle,
            };
            if !self.active.contains_key(&entity.index) {
                self.place(manager, tables, &observation);
            }
            self.observations.push(observation);
        } else if let Some(event) = self.active.remove(&entity.index) {
            if life_state == 1 {
                let owner = owner_handle.and_then(|handle| manager.find_by_handle(handle));
                self.pending.push(Departure {
                    tick,
                    event,
                    ward_type,
                    owner_id: self.owners.owner_id(schema, owner),
                });
            }
        }
    }

    fn place(
        &mut self,
        manager: &EntityManager,
        tables: Option<&StringTables>,
        row: &WardObservation,
    ) {
        let owner = row
            .owner_handle
            .and_then(|handle| manager.find_by_handle(handle));
        let player_id = self.owners.owner_id(manager.schema(), owner);
        let placer = owner
            .and_then(|entity| self.owners.hero_name(manager.schema(), tables, entity))
            .map(|name| name.to_string())
            .unwrap_or_default();
        let (x, y) = row.position.unzip();
        self.active.insert(row.index, self.events.len());
        self.events.push(WardEvent {
            tick: row.tick,
            player_id,
            placer,
            placer_backfilled: false,
            ward_type: row.ward_type,
            team: row.team.unwrap_or_default(),
            x,
            y,
            expires_tick: None,
            killed_tick: None,
            killer: String::new(),
            left_attacker: None,
            left_player_id: None,
        });
    }

    pub(super) fn on_combat_log(&mut self, entry: &CombatLogEntry) {
        self.flush(Some(entry.tick));
        if entry.log_type == CombatLogType::Death {
            if let Some(ward_type) = WardType::from_target(&entry.target_name) {
                self.deaths[ward_type as usize].push_back(WardDeath {
                    attacker: entry.attacker_name.to_string(),
                    source: if entry.damage_source_name.is_empty() {
                        "dota_unknown".into()
                    } else {
                        entry.damage_source_name.to_string()
                    },
                });
            }
        }
    }

    fn flush(&mut self, before: Option<u32>) {
        self.pending.retain(|left| {
            if before.is_some_and(|tick| left.tick >= tick) {
                return true;
            }
            let death = self.deaths[left.ward_type as usize].pop_front();
            self.events[left.event].record_departure(left, death);
            false
        });
    }

    pub(super) fn finish(mut self) -> (Vec<WardObservation>, Vec<WardEvent>) {
        self.flush(None);
        for event in &mut self.events {
            if event.placer.is_empty() {
                if let Some(name) = self.owners.player_name(event.player_id) {
                    name.clone_into(&mut event.placer);
                    event.placer_backfilled = true;
                }
            }
        }
        (self.observations, self.events)
    }
}

#[cfg(test)]
mod tests;
