use crate::schema::{FieldPath, FieldValue, SendTableSchema, SerializerId};
use crate::state::{
    entities::{Entity, resolve_field},
    game_clock::GameRules,
};

pub(super) const GAME_RULES_CLASS: &str = "CDOTAGamerulesProxy";
const NAMES: [&str; 5] = [
    "m_pGameRules.m_flGameStartTime",
    "m_pGameRules.m_fGameTime",
    "m_pGameRules.m_bGamePaused",
    "m_pGameRules.m_nPauseStartTick",
    "m_pGameRules.m_nTotalPausedTicks",
];

/// Resolved paths shared by tick-start samples and GameRules entity updates.
#[derive(Default)]
pub(super) struct GameRulesFields {
    serializer: Option<SerializerId>,
    paths: [Option<FieldPath>; NAMES.len()],
}

impl GameRulesFields {
    pub(super) fn read(&mut self, schema: &SendTableSchema, entity: &Entity) -> GameRules {
        let Some(serializer) = entity.serializer else {
            return GameRules::default();
        };
        if self.serializer != Some(serializer) {
            self.serializer = Some(serializer);
            self.paths = NAMES.map(|name| resolve_field(schema, serializer, name));
        }
        let [start, time, paused, pause_start, total_paused] = self
            .paths
            .each_ref()
            .map(|path| path.as_ref().and_then(|path| entity.state.get(path)));

        GameRules {
            game_start_time: float(start),
            game_time: float(time),
            paused: match paused {
                Some(FieldValue::Bool(value)) => Some(*value),
                value => integer(value).map(|value| value != 0),
            },
            pause_start_tick: integer(pause_start),
            total_paused_ticks: integer(total_paused),
        }
    }
}

fn float(value: Option<&FieldValue>) -> Option<f64> {
    match value? {
        FieldValue::Float(value) => Some(*value),
        FieldValue::Signed(value) => Some(*value as f64),
        FieldValue::Unsigned(value) => Some(*value as f64),
        FieldValue::Bool(value) => Some(f64::from(*value)),
        _ => None,
    }
}

fn integer(value: Option<&FieldValue>) -> Option<i32> {
    match value? {
        FieldValue::Signed(value) => i32::try_from(*value).ok(),
        FieldValue::Unsigned(value) => i32::try_from(*value).ok(),
        FieldValue::Bool(value) => Some(i32::from(*value)),
        _ => None,
    }
}
