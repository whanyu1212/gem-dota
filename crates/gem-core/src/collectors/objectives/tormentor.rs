//! Pair each Tormentor death with its inventory and at most one chat message.
use std::collections::{HashMap, HashSet, VecDeque};

use super::TormentorKill;
use crate::collectors::fields::{as_unsigned32, read_integer};
use crate::schema::{FieldPath, SendTableSchema};
use crate::state::{
    combat_log::CombatLogEntry,
    entities::{Entity, EntityManager, EntityOp, resolve_field},
};

pub(super) const CLASS: &str = "CDOTA_Unit_Miniboss";
const CHAT_WINDOW_TICKS: u32 = 90;
const ITEM_SLOTS: usize = 25;
const NULL_HANDLE: u32 = 0xffffff;

#[derive(Debug, Default)]
pub(super) struct Tormentors {
    life_state: Option<FieldPath>,
    slots: Vec<FieldPath>,
    inventories: HashMap<u32, Vec<&'static str>>,
    dying: VecDeque<Vec<&'static str>>,
    pending_chats: VecDeque<(u32, i32)>,
    // A chat with player -1 still consumes its matching kill.
    paired: HashSet<usize>,
}

impl Tormentors {
    pub(super) fn on_schema(&mut self, schema: &SendTableSchema) {
        let serializer = schema.serializer_id(CLASS);
        self.life_state = serializer.and_then(|id| resolve_field(schema, id, "m_lifeState"));
        self.slots = serializer
            .into_iter()
            .flat_map(|id| {
                (0..ITEM_SLOTS).filter_map(move |slot| {
                    resolve_field(schema, id, &format!("m_hItems.{slot:04}"))
                })
            })
            .collect();
    }

    pub(super) fn on_entity(&mut self, manager: &EntityManager, entity: &Entity, op: EntityOp) {
        if op.has(EntityOp::DELETED) {
            self.inventories.remove(&entity.index);
        } else if read_integer(entity, &self.life_state) == Some(0) {
            let mut drops: Vec<_> = self
                .slots
                .iter()
                .filter_map(|path| entity.state.get(path).and_then(as_unsigned32))
                .filter(|&handle| handle != NULL_HANDLE)
                .filter_map(|handle| manager.find_by_handle(handle))
                .filter_map(|item| match item.class_name.as_ref() {
                    "CDOTA_Item_Aghanims_Shard" => Some("aghanims_shard"),
                    "CDOTA_Item_Horn_Of_Battle_Greater" => Some("horn_of_battle_greater"),
                    _ => None,
                })
                .collect();
            drops.sort_unstable();
            self.inventories.insert(entity.index, drops);
        } else if let Some(inventory) = self.inventories.remove(&entity.index) {
            // Items can disappear on the dying update. Keep the last live snapshot.
            self.dying.push_back(inventory);
        }
    }

    pub(super) fn on_chat(&mut self, tick: u32, player: i32, kills: &mut [TormentorKill]) {
        for kill in kills.iter_mut().rev() {
            if tick.saturating_sub(kill.tick) > CHAT_WINDOW_TICKS {
                break;
            }
            if self.paired.insert(kill.kill_number) {
                kill.killer_player_id = player;
                return;
            }
        }
        self.pending_chats.push_back((tick, player));
    }

    pub(super) fn on_death(
        &mut self,
        entry: &CombatLogEntry,
        killer_team: Option<u32>,
        kills: &mut Vec<TormentorKill>,
    ) {
        let kill_number = kills.len() + 1;
        while self
            .pending_chats
            .front()
            .is_some_and(|(tick, _)| entry.tick.saturating_sub(*tick) > CHAT_WINDOW_TICKS)
        {
            self.pending_chats.pop_front();
        }
        let killer_player_id = if let Some((_, player)) = self.pending_chats.pop_front() {
            self.paired.insert(kill_number);
            player
        } else {
            -1
        };
        kills.push(TormentorKill {
            tick: entry.tick,
            killer: entry.attacker_name.to_string(),
            killer_player_id,
            kill_number,
            killer_team,
            drops: self.dying.pop_front().unwrap_or_default(),
        });
    }
}
