//! Replay message routing follows Manta's packet order and Clarity's Source 1
//! and Source 2 wire paths. Chat clocks follow OpenDota's Parse.java.

use prost::Message;

use crate::proto::{
    CMsgDotaCombatLogEntry, CMsgDotaMatch, CUserMessageSayText2, CdotaMatchMetadataFile,
    CdotaUserMsgChatEvent, CdotaUserMsgChatMessage, CdotaUserMsgCombatLogBulkData,
    CdotaUserMsgFoundNeutralItem, CsvcMsgUserMessage, DotaChatChannelTypeT, DotaChatMessage,
    DotaCombatlogTypes, DotaGameState, EBaseUserMessages, EDotaUserMessages, SvcMessages,
};
use crate::schema::FieldValue;
use crate::state::{
    combat_log::{CombatLogEntry, CombatLogSource},
    entities::EntityManager,
    game_events::{EventValue, GameEvent},
    string_table::StringTables,
};

use super::{Replay, ReplayError, ReplayObserver, decode};

const COMBAT_NAMES: &str = "CombatLogNames";
const LEGACY_COMBAT_EVENT: &str = "dota_combatlog";
pub(super) const SVC_USER_MESSAGE: u32 = SvcMessages::SvcUserMessage as u32;
const COMBAT_BULK_OLD: u32 = EDotaUserMessages::DotaUmCombatLogData as u32;
const COMBAT_BULK: u32 = EDotaUserMessages::DotaUmCombatLogBulkData as u32;
pub(super) const CHAT_EVENT: u32 = EDotaUserMessages::DotaUmChatEvent as u32;
pub(super) const CHAT_MESSAGE: u32 = EDotaUserMessages::DotaUmChatMessage as u32;
pub(super) const MATCH_METADATA: u32 = EDotaUserMessages::DotaUmMatchMetadata as u32;
pub(super) const MATCH_DETAILS: u32 = EDotaUserMessages::DotaUmMatchDetails as u32;
pub(super) const NEUTRAL_ITEM: u32 = EDotaUserMessages::DotaUmFoundNeutralItem as u32;
const GAME_STATE: i32 = DotaCombatlogTypes::DotaCombatlogGameState as i32;
const POST_GAME: i32 = DotaGameState::DotaGamerulesStatePostGame as i32;
const GAME_ALL: u32 = DotaChatChannelTypeT::DotaChannelTypeGameAll as u32;
const GAME_ALLIES: u32 = DotaChatChannelTypeT::DotaChannelTypeGameAllies as u32;

pub(super) const COMBAT_LOG: u32 = EDotaUserMessages::DotaUmCombatLogDataHltv as u32;
pub(super) const SAY_TEXT: u32 = EBaseUserMessages::UmSayText2 as u32;

#[cfg(test)]
pub(super) fn handles(type_id: u32) -> bool {
    matches!(
        type_id,
        SVC_USER_MESSAGE
            | COMBAT_LOG
            | CHAT_EVENT
            | CHAT_MESSAGE
            | MATCH_METADATA
            | MATCH_DETAILS
            | NEUTRAL_ITEM
            | SAY_TEXT
    )
}

/// A text chat line and its replay tick.
#[derive(Debug, PartialEq, Eq)]
pub struct ChatMessage {
    pub tick: u32,
    pub player_slot: i32,
    pub channel: String,
    pub text: String,
}

/// A structured chat event with the raw OpenDota clock from the start of its tick.
#[derive(Debug, PartialEq)]
pub struct ChatEvent {
    pub tick: u32,
    pub tick_start_raw_s: Option<i64>,
    pub message: ReplayMessage<CdotaUserMsgChatEvent>,
}

/// A neutral-item find. The result layer resolves item keys from the wire IDs.
#[derive(Debug, PartialEq, Eq)]
pub struct NeutralItemFound {
    pub tick: u32,
    pub message: ReplayMessage<CdotaUserMsgFoundNeutralItem>,
}

/// A decoded user message and the original protobuf bytes, including unknown fields.
#[derive(Debug, PartialEq, Eq)]
pub struct ReplayMessage<M> {
    pub decoded: M,
    pub payload: Vec<u8>,
}

impl<M: Message + Default> ReplayMessage<M> {
    fn decode(data: &[u8], layer: &'static str, type_id: u32) -> Result<Self, ReplayError> {
        Ok(Self {
            decoded: decode(data, layer, type_id)?,
            payload: data.to_vec(),
        })
    }
}

/// Outputs collected by the native core in packet dispatch order.
#[derive(Default)]
pub struct ReplayMessages {
    pub combat_log: Vec<CombatLogEntry>,
    /// Observer clock for untimed smoke entries, keyed by combat dispatch index.
    pub smoke_game_times: Vec<(usize, i64)>,
    pub chat: Vec<ChatMessage>,
    pub chat_events: Vec<ChatEvent>,
    pub neutral_items: Vec<NeutralItemFound>,
    pub match_details: Option<ReplayMessage<CMsgDotaMatch>>,
    pub match_metadata: Option<ReplayMessage<CdotaMatchMetadataFile>>,
    pub post_game_tick: Option<u32>,
}

impl ReplayMessages {
    pub(super) fn on_legacy_event(
        &mut self,
        event: GameEvent<'_>,
        tables: &StringTables,
        tick: u32,
        game_time_s: Option<i64>,
        observer: &mut impl ReplayObserver,
    ) {
        if event.schema.name != LEGACY_COMBAT_EVENT {
            return;
        }
        let Some(names) = tables.by_name(COMBAT_NAMES) else {
            return;
        };
        let line = CombatLogEntry::from_s1(event, names, tick);
        if event.get("type").ok().flatten() == Some(EventValue::Int(GAME_STATE))
            && line.value == POST_GAME
        {
            self.post_game_tick.get_or_insert(tick);
        }
        self.record_combat_log(line, game_time_s, observer);
    }

    fn record_combat_log(
        &mut self,
        line: CombatLogEntry,
        game_time_s: Option<i64>,
        observer: &mut impl ReplayObserver,
    ) {
        if line.game_time_s.is_none()
            && matches!(
                line.inflictor_name.as_ref(),
                "item_smoke_of_deceit" | "modifier_smoke_of_deceit"
            )
        {
            if let Some(time) = game_time_s {
                self.smoke_game_times.push((self.combat_log.len(), time));
            }
        }
        observer.on_combat_log(&line);
        self.combat_log.push(line);
    }
}

impl Replay {
    pub(super) fn dispatch_user_message(
        &mut self,
        type_id: u32,
        data: &[u8],
        observer: &mut impl ReplayObserver,
    ) -> Result<(), ReplayError> {
        match type_id {
            SVC_USER_MESSAGE => {
                self.on_wrapped_user_message(decode(data, "inner", type_id)?, observer)?;
            }
            COMBAT_LOG => {
                let entry = decode(data, "inner", type_id)?;
                self.on_combat_entry(&entry, CombatLogSource::S2Direct, observer)?;
            }
            CHAT_EVENT => {
                let message: ReplayMessage<CdotaUserMsgChatEvent> =
                    ReplayMessage::decode(data, "inner", type_id)?;
                let chat = &message.decoded;
                if chat.r#type() == DotaChatMessage::ChatMessageRunePickup {
                    let entry =
                        CombatLogEntry::rune_pickup(chat.playerid_1(), chat.value(), self.tick);
                    self.messages
                        .record_combat_log(entry, self.clock.game_time_s, observer);
                }
                let event = ChatEvent {
                    tick: self.tick,
                    tick_start_raw_s: self.clock.tick_start_raw_s,
                    message,
                };
                observer.on_chat_event(&event);
                self.messages.chat_events.push(event);
            }
            CHAT_MESSAGE => {
                let mut message: CdotaUserMsgChatMessage = decode(data, "inner", type_id)?;
                self.messages.chat.push(ChatMessage {
                    tick: self.tick,
                    player_slot: message.source_player_id(),
                    channel: match message.channel_type() {
                        GAME_ALL => "all".to_owned(),
                        GAME_ALLIES => "team".to_owned(),
                        channel => channel.to_string(),
                    },
                    text: message.message_text.take().unwrap_or_default(),
                });
            }
            NEUTRAL_ITEM => self.messages.neutral_items.push(NeutralItemFound {
                tick: self.tick,
                message: ReplayMessage::decode(data, "inner", type_id)?,
            }),
            MATCH_METADATA | MATCH_DETAILS => self.on_summary(type_id, data, "inner")?,
            SAY_TEXT => self.on_say_text(decode(data, "inner", type_id)?),
            _ => (),
        }
        Ok(())
    }

    fn on_wrapped_user_message(
        &mut self,
        packet: CsvcMsgUserMessage,
        observer: &mut impl ReplayObserver,
    ) -> Result<(), ReplayError> {
        let type_id = packet.msg_type() as u32;
        let data = packet.msg_data();
        match type_id {
            COMBAT_BULK_OLD | COMBAT_BULK => {
                let bulk: CdotaUserMsgCombatLogBulkData = decode(data, "wrapped", type_id)?;
                // Python ignores bulk state and entries when the name table is absent.
                if self.string_tables.by_name(COMBAT_NAMES).is_some() {
                    for entry in &bulk.combat_entries {
                        self.on_combat_entry(entry, CombatLogSource::S2Bulk, observer)?;
                    }
                }
            }
            MATCH_METADATA | MATCH_DETAILS => self.on_summary(type_id, data, "wrapped")?,
            SAY_TEXT => self.on_say_text(decode(data, "wrapped", type_id)?),
            _ => (),
        }
        Ok(())
    }

    fn on_combat_entry(
        &mut self,
        msg: &CMsgDotaCombatLogEntry,
        source: CombatLogSource,
        observer: &mut impl ReplayObserver,
    ) -> Result<(), ReplayError> {
        let state = (msg.r#type() == DotaCombatlogTypes::DotaCombatlogGameState)
            .then(|| msg.value() as i32);
        let game_time = self
            .clock
            .combat_log_time(msg.timestamp.map(f64::from), state)
            .map_err(ReplayError::Clock)?;
        if let Some(names) = self.string_tables.by_name(COMBAT_NAMES) {
            let line = CombatLogEntry::from_s2(msg, names, self.tick, game_time, source);
            self.messages
                .record_combat_log(line, self.clock.game_time_s, observer);
        }
        if state == Some(POST_GAME) {
            self.messages.post_game_tick.get_or_insert(self.tick);
        }
        Ok(())
    }

    fn on_say_text(&mut self, mut message: CUserMessageSayText2) {
        self.messages.chat.push(ChatMessage {
            tick: self.tick,
            player_slot: say_text_player(self.entity_manager.as_ref(), message.entityindex()),
            channel: "all".to_owned(),
            text: message.param2.take().unwrap_or_default(),
        });
    }

    fn on_summary(
        &mut self,
        type_id: u32,
        data: &[u8],
        layer: &'static str,
    ) -> Result<(), ReplayError> {
        if type_id == MATCH_DETAILS {
            let details: ReplayMessage<CMsgDotaMatch> =
                ReplayMessage::decode(data, layer, type_id)?;
            if self.match_identity.match_id == 0 {
                self.match_identity.match_id = details.decoded.match_id();
            }
            self.messages.match_details = Some(details);
        } else {
            self.messages.match_metadata = Some(ReplayMessage::decode(data, layer, type_id)?);
        }
        Ok(())
    }
}

fn say_text_player(manager: Option<&EntityManager>, index: i32) -> i32 {
    let entity_and_schema = manager.and_then(|manager| {
        let entity = manager.find(u32::try_from(index).ok()?)?;
        Some((entity, manager.schema()))
    });
    entity_and_schema
        .and_then(|(entity, schema)| {
            ["m_nPlayerID", "m_iPlayerID", "m_iPlayerOwnerID"]
                .into_iter()
                .find_map(|field| match entity.get(schema, field)? {
                    FieldValue::Signed(value) if *value >= 0 => i32::try_from(*value).ok(),
                    FieldValue::Unsigned(value) => i32::try_from(*value).ok(),
                    FieldValue::Bool(value) => Some(i32::from(*value)),
                    _ => None,
                })
        })
        .unwrap_or(-1)
}
