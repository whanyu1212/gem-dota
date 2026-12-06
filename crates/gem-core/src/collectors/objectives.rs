//! Objective deaths, their observed item drops, and related chat and banner events.
//! Entity lifetimes follow Manta's entity.go and Clarity's Entities.java. Chat uses
//! the player and value fields read by OpenDota's Parse.java and CreateParsedDataBlob.java.

mod records;
mod tormentor;

use std::collections::{HashMap, HashSet};

use super::fields::{as_unsigned32, integer, world_position};
use crate::proto::DotaChatMessage;
use crate::replay::ChatEvent;
use crate::schema::SendTableSchema;
use crate::state::{
    combat_log::{CombatLogEntry, CombatLogType},
    entities::{Entity, EntityManager, EntityOp},
};
pub use records::{
    AegisEvent, BannerPlant, BarracksKill, CourierDeath, ObjectiveRecords, RoshanKill, ShrineKill,
    TormentorKill, TowerKill,
};
use tormentor::Tormentors;

#[derive(Debug, Default)]
pub(super) struct ObjectiveCollector {
    records: ObjectiveRecords,
    // Keep the first observation tick across updates: held drops outlive their Roshan.
    roshan_items: HashMap<u32, (u32, &'static str)>,
    tormentors: Tormentors,
    live_banners: HashSet<u32>,
    banner_plants_seen: HashSet<(u32, u32)>,
}

impl ObjectiveCollector {
    pub(super) fn on_schema(&mut self, schema: &SendTableSchema) {
        self.tormentors.on_schema(schema);
    }

    pub(super) fn on_entity(
        &mut self,
        tick: u32,
        manager: &EntityManager,
        entity: &Entity,
        op: EntityOp,
    ) {
        let drop_name = match entity.class_name.as_ref() {
            "CDOTA_Unit_Roshans_Banner" => return self.on_banner(tick, manager, entity, op),
            tormentor::CLASS => return self.tormentors.on_entity(manager, entity, op),
            "CDOTA_Item_Aegis" => "aegis",
            "CDOTA_Item_Cheese" => "cheese",
            "CDOTA_Item_RefresherOrb_Shard" => "refresher_shard",
            "CDOTA_Item_Roshans_Banner" => "banner",
            _ => return,
        };
        if op.has(EntityOp::DELETED) {
            self.roshan_items.remove(&entity.index);
        } else if op.has(EntityOp::CREATED) {
            self.roshan_items.insert(entity.index, (tick, drop_name));
        } else {
            self.roshan_items
                .entry(entity.index)
                .or_insert((tick, drop_name));
        }
    }

    fn on_banner(&mut self, tick: u32, manager: &EntityManager, entity: &Entity, op: EntityOp) {
        if op.has(EntityOp::DELETED) {
            self.live_banners.remove(&entity.index);
            return;
        }
        let schema = manager.schema();
        let alive = integer(entity, schema, "m_lifeState")
            .map_or_else(|| op.has(EntityOp::CREATED), |state| state == 0);
        if !alive {
            self.live_banners.remove(&entity.index);
            return;
        }
        if !self.live_banners.insert(entity.index)
            || !self.banner_plants_seen.insert((entity.index, tick))
        {
            return;
        }
        let owner = entity
            .get(schema, "m_hOwnerEntity")
            .and_then(as_unsigned32)
            .and_then(|handle| manager.find_by_handle(handle));
        let player_id = owner.and_then(|owner| {
            ["m_nPlayerID", "m_iPlayerID", "m_iPlayerOwnerID"]
                .iter()
                .find_map(|name| integer(owner, schema, name).filter(|&id| id >= 0))
        });
        let (x, y) = world_position(entity, schema).unzip();
        self.records.banner_plants.push(BannerPlant {
            tick,
            team: integer(entity, schema, "m_iTeamNum").unwrap_or_default(),
            player_id: player_id.unwrap_or(-1),
            x,
            y,
        });
    }

    pub(super) fn on_chat_event(&mut self, event: &ChatEvent) {
        use DotaChatMessage::{
            ChatMessageAegis, ChatMessageAegisStolen, ChatMessageDeniedAegis,
            ChatMessageMinibossKill, ChatMessageShrineKilled,
        };
        let msg = &event.message.decoded;
        let tick = event.tick;
        let player_id = msg.playerid_1();
        let event_type = match msg.r#type() {
            ChatMessageAegis => "pickup",
            ChatMessageAegisStolen => "stolen",
            ChatMessageDeniedAegis => "denied",
            ChatMessageShrineKilled => {
                self.records.shrine_kills.push(ShrineKill {
                    tick,
                    team: msg.value(),
                });
                return;
            }
            ChatMessageMinibossKill => {
                self.tormentors
                    .on_chat(tick, player_id, &mut self.records.tormentor_kills);
                return;
            }
            _ => return,
        };
        self.records.aegis_events.push(AegisEvent {
            tick,
            player_id,
            event_type,
        });
    }

    pub(super) fn on_combat_log(&mut self, entry: &CombatLogEntry) {
        if entry.log_type != CombatLogType::Death {
            return;
        }
        let killer_team = entry.attacker_team.filter(|team| matches!(team, 2 | 3));
        match entry.target_name.as_ref() {
            "npc_dota_roshan" => self.on_roshan_death(entry, killer_team),
            "npc_dota_miniboss" => {
                self.tormentors
                    .on_death(entry, killer_team, &mut self.records.tormentor_kills)
            }
            target if target.starts_with("npc_dota_courier") => {
                self.records.courier_deaths.push(CourierDeath {
                    tick: entry.tick,
                    killer: entry.attacker_name.to_string(),
                    killer_source: entry.damage_source_name.to_string(),
                })
            }
            other => self.on_building_death(other, entry, killer_team),
        }
    }

    fn on_building_death(
        &mut self,
        target: &str,
        entry: &CombatLogEntry,
        killer_team: Option<u32>,
    ) {
        let (team, structure) = if let Some(name) = target.strip_prefix("npc_dota_goodguys_") {
            (2, name)
        } else if let Some(name) = target.strip_prefix("npc_dota_badguys_") {
            (3, name)
        } else {
            return;
        };
        if structure.starts_with("tower") {
            self.records.tower_kills.push(TowerKill {
                tick: entry.tick,
                team,
                killer: entry.attacker_name.to_string(),
                tower_name: target.to_owned(),
                killer_source: entry.damage_source_name.to_string(),
                killer_team,
            });
        } else if structure.starts_with("melee_rax") || structure.starts_with("range_rax") {
            self.records.barracks_kills.push(BarracksKill {
                tick: entry.tick,
                team,
                killer: entry.attacker_name.to_string(),
                barracks_name: target.to_owned(),
                killer_source: entry.damage_source_name.to_string(),
                killer_team,
            });
        }
    }

    fn on_roshan_death(&mut self, entry: &CombatLogEntry, killer_team: Option<u32>) {
        let kills = &mut self.records.roshan_kills;
        let mut drops: Vec<_> = self
            .roshan_items
            .values()
            .filter(|(created, _)| kills.last().is_none_or(|last| *created > last.tick))
            .map(|(_, name)| *name)
            .collect();
        drops.sort_unstable();
        kills.push(RoshanKill {
            tick: entry.tick,
            killer: entry.attacker_name.to_string(),
            kill_number: kills.len() + 1,
            drops,
            killer_source: entry.damage_source_name.to_string(),
            killer_team,
        });
    }

    pub(super) fn finish(self) -> ObjectiveRecords {
        self.records
    }
}

#[cfg(test)]
mod tests;
