//! Rune lifetimes from entity callbacks and their matching rune chat events.

mod pairing;

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use crate::proto::DotaChatMessage;
use crate::replay::ChatEvent;
use crate::state::entities::{Entity, EntityManager, EntityOp};

use super::fields::{integer, world_position};

/// How a rune's time on the map ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuneOutcome {
    PickedUp,
    Bottled,
    Denied,
    NotTaken,
    StillThere,
}

impl RuneOutcome {
    /// The outcome name used by the Python result model.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PickedUp => "picked_up",
            Self::Bottled => "bottled",
            Self::Denied => "denied",
            Self::NotTaken => "not_taken",
            Self::StillThere => "still_there",
        }
    }
}

/// A spawned rune and the removal and bottle use observed for it.
#[derive(Debug, Clone, PartialEq)]
pub struct Rune {
    pub spawn_tick: u32,
    pub rune_type: i64,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub end_tick: Option<u32>,
    pub outcome: RuneOutcome,
    pub player_id: Option<i32>,
    pub used_tick: Option<u32>,
}

#[derive(Debug)]
struct RuneChat {
    tick: u32,
    outcome: RuneOutcome,
    player_id: i32,
    rune_type: i64,
    matched: bool,
}

impl RuneChat {
    fn from_chat(event: &ChatEvent) -> Option<Self> {
        let chat = &event.message.decoded;
        let outcome = match chat.r#type() {
            DotaChatMessage::ChatMessageRunePickup => RuneOutcome::PickedUp,
            DotaChatMessage::ChatMessageRuneBottle => RuneOutcome::Bottled,
            DotaChatMessage::ChatMessageRuneDeny => RuneOutcome::Denied,
            _ => return None,
        };
        Some(Self {
            tick: event.tick,
            outcome,
            player_id: chat.playerid_1(),
            rune_type: i64::from(chat.value()),
            matched: false,
        })
    }
}

/// Tracks rune entities by slot and matches removed runes against the chat stream.
#[derive(Debug, Default)]
pub struct RuneCollector {
    live: HashMap<u32, usize>,
    runes: Vec<Rune>,
}

impl RuneCollector {
    /// Capture the first appearance and eventual deletion of each rune in a slot.
    pub fn on_entity(&mut self, tick: u32, manager: &EntityManager, entity: &Entity, op: EntityOp) {
        if entity.class_name.as_ref() != "CDOTA_Item_Rune" {
            return;
        }
        if op.has(EntityOp::DELETED) {
            if let Some(index) = self.live.remove(&entity.index) {
                self.runes[index].end_tick = Some(tick);
                self.runes[index].outcome = RuneOutcome::NotTaken;
            }
        } else if let Entry::Vacant(slot) = self.live.entry(entity.index) {
            let schema = manager.schema();
            let (x, y) = world_position(entity, schema).unzip();
            slot.insert(self.runes.len());
            self.runes.push(Rune {
                spawn_tick: tick,
                rune_type: integer(entity, schema, "m_iRuneType").unwrap_or(-1),
                x,
                y,
                end_tick: None,
                outcome: RuneOutcome::StillThere,
                player_id: None,
                used_tick: None,
            });
        }
    }

    /// Return every spawned rune, matching entity removals before assigning bottle uses.
    #[must_use]
    pub fn finish(mut self, chat_events: &[ChatEvent]) -> Vec<Rune> {
        let mut chats: Vec<_> = chat_events.iter().filter_map(RuneChat::from_chat).collect();
        chats.sort_by_key(|chat| chat.tick);
        pairing::match_removals(&mut self.runes, &mut chats);
        for chat in chats {
            if chat.matched || chat.outcome != RuneOutcome::PickedUp {
                continue;
            }
            // Reverse iteration makes max_by_key pick the first spawned record on a tie,
            // matching Python's max over the original insertion order.
            let bottled = self
                .runes
                .iter_mut()
                .rev()
                .filter(|rune| {
                    rune.outcome == RuneOutcome::Bottled
                        && rune.player_id == Some(chat.player_id)
                        && rune.rune_type == chat.rune_type
                        && rune.used_tick.is_none()
                        && rune.end_tick.is_some_and(|end| end <= chat.tick)
                })
                .max_by_key(|rune| rune.end_tick);
            if let Some(rune) = bottled {
                rune.used_tick = Some(chat.tick);
            }
        }
        self.runes.sort_by_key(|rune| rune.spawn_tick);
        self.runes
    }
}

#[cfg(test)]
mod tests;
