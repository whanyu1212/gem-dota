//! Core match identifiers from demo metadata and the OpenDota GameRules fallback.

use crate::proto::{CDemoFileInfo, EMatchOutcome};
use crate::schema::FieldValue;

use super::{GAME_RULES_CLASS, Replay};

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
            // Python's GameRules fallback reads the match ID as a uint32.
            self.match_identity.match_id =
                u64::from(get("m_pGameRules.m_unMatchID64").unwrap_or_default() as u32);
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
