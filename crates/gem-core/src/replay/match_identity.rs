//! Core match identifiers from demo metadata and the OpenDota GameRules fallback.

use prost::{
    DecodeError, Message,
    encoding::{
        DecodeContext, WireType, decode_key, decode_length_delimiter, encode_key, encode_varint,
        skip_field,
    },
};

use crate::proto::{CDemoFileInfo, EMatchOutcome};
use crate::schema::FieldValue;

use super::{GAME_RULES_CLASS, Replay};

pub(super) fn decode_file_info(data: &[u8]) -> Result<CDemoFileInfo, DecodeError> {
    CDemoFileInfo::decode(data).or_else(|original| {
        // The path leads to CDemoFileInfo.game_info.dota.player_info.player_name.
        // Proto2 readers can expose the name as bytes, while Rust needs UTF-8.
        let Some(repaired) = repair_legacy_fields(data, &[4, 4, 4, 2]) else {
            return Err(original);
        };
        CDemoFileInfo::decode(repaired.as_slice())
    })
}

fn repair_legacy_fields(mut data: &[u8], path: &[u32]) -> Option<Vec<u8>> {
    let (&selected, nested) = path.split_first()?;
    let mut repaired = Vec::with_capacity(data.len());
    while !data.is_empty() {
        let start = data;
        let (tag, wire_type) = decode_key(&mut data).ok()?;
        if tag != selected || wire_type != WireType::LengthDelimited {
            skip_field(wire_type, tag, &mut data, DecodeContext::default()).ok()?;
            // At CDotaGameInfo, the remaining path is player_info.player_name.
            // Match Python's treatment of a well-formed, wrong-wire game_winner.
            let ignore_winner = path == [4, 2] && tag == 3 && wire_type != WireType::Varint;
            if !ignore_winner {
                repaired.extend_from_slice(&start[..start.len() - data.len()]);
            }
            continue;
        }
        let size = decode_length_delimiter(&mut data).ok()?;
        let (payload, rest) = data.split_at_checked(size)?;
        let replacement = if nested.is_empty() {
            String::from_utf8_lossy(payload).into_owned().into_bytes()
        } else {
            repair_legacy_fields(payload, nested)?
        };
        encode_key(tag, wire_type, &mut repaired);
        encode_varint(replacement.len() as u64, &mut repaired);
        repaired.extend_from_slice(&replacement);
        data = rest;
    }
    Some(repaired)
}

/// Match identity available after the end of a replay or a partial parse.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct MatchIdentity {
    pub match_id: u64,
    pub game_mode: i32,
    pub league_id: u32,
    pub radiant_win: Option<bool>,
}

impl MatchIdentity {
    pub(super) fn apply_file_info(&mut self, info: &CDemoFileInfo) {
        let dota = info.game_info.as_ref().and_then(|info| info.dota.as_ref());
        self.match_id = dota.map_or(0, |info| info.match_id());
        self.game_mode = dota.map_or(0, |info| info.game_mode());
        self.league_id = dota.map_or(0, |info| info.leagueid());
        if let Some(winner) = dota.and_then(|info| radiant_win(info.game_winner())) {
            self.radiant_win = Some(winner);
        }
    }
}

impl Replay {
    pub(super) fn fill_match_identity(&mut self) {
        let Some(manager) = &self.entity_manager else {
            return;
        };
        let Some(entity) = manager.find_by_class_name(GAME_RULES_CLASS) else {
            return;
        };
        let schema = manager.schema();
        let get = |name| entity.get(schema, name).and_then(integer);
        if self.match_identity.match_id == 0 {
            self.match_identity.match_id = match entity.get(schema, "m_pGameRules.m_unMatchID64") {
                Some(FieldValue::Unsigned(id)) => *id,
                Some(FieldValue::Signed(id)) => u64::try_from(*id).unwrap_or_default(),
                _ => 0,
            };
        }
        if self.match_identity.game_mode == 0 {
            self.match_identity.game_mode =
                get("m_pGameRules.m_iGameMode").unwrap_or_default() as i32;
        }
        if self.match_identity.league_id == 0 {
            self.match_identity.league_id =
                get("m_pGameRules.m_unLeagueID").unwrap_or_default() as u32;
        }
        if self.match_identity.radiant_win.is_none() {
            self.match_identity.radiant_win =
                get("m_pGameRules.m_nGameWinner").and_then(|value| radiant_win(value as i32));
        }
    }
}

fn radiant_win(value: i32) -> Option<bool> {
    match EMatchOutcome::try_from(value).ok()? {
        EMatchOutcome::KEMatchOutcomeRadVictory => Some(true),
        EMatchOutcome::KEMatchOutcomeDireVictory => Some(false),
        _ => None,
    }
}

fn integer(value: &FieldValue) -> Option<i64> {
    match value {
        FieldValue::Signed(value) => Some(*value),
        FieldValue::Unsigned(value) => Some(*value as i64),
        FieldValue::Bool(value) => Some(i64::from(*value)),
        _ => None,
    }
}
