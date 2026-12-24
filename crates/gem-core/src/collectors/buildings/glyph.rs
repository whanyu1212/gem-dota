//! Team resources from live GameRules deltas and uses from ChatEvent
//! (pinned OpenDota Parse.java). Charges and active ends first seen on 7.42.

use super::{
    Changes, Entity, EntityReplayState, FieldPath, SendTableSchema, SerializerId, latest,
    read_integer, record, resolve_field,
};
use crate::proto::DotaChatMessage;
use crate::replay::ChatEvent;
use crate::schema::FieldValue;

#[derive(Debug, Clone, PartialEq)]
pub struct GlyphState {
    pub team: i32,
    pub last_use_tick: Option<u32>,
    pub charges: Option<i64>,
    pub cooldown_end_s: Option<f64>,
    pub active_end_s: Option<f64>,
    pub observed_tick: u32,
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct Resources {
    charges: Option<i64>,
    cooldown: Option<f64>,
    active: Option<f64>,
}

#[derive(Debug, Default, Clone)]
pub struct GlyphHistory {
    resources: [Changes<Resources>; 2],
    uses: [Changes<u32>; 2],
}

const TEAMS: [i32; 2] = [2, 3];

impl GlyphHistory {
    pub(crate) fn export_ticks(&self) -> impl Iterator<Item = (i32, u32)> + '_ {
        TEAMS.into_iter().enumerate().flat_map(|(i, team)| {
            let resources = self.resources[i].iter().map(|r| r.0);
            let uses = self.uses[i].iter().map(|r| r.0);
            super::merge_ticks(resources, uses).map(move |tick| (team, tick))
        })
    }

    pub(crate) fn at_tick(&self, tick: u32) -> Vec<GlyphState> {
        TEAMS
            .into_iter()
            .enumerate()
            .filter_map(|(i, team)| {
                let (change, resources) = latest(&self.resources[i], tick);
                let (_, last_use_tick) = latest(&self.uses[i], tick);
                let resources =
                    resources.or_else(|| last_use_tick.map(|_| Resources::default()))?;
                Some(GlyphState {
                    team,
                    last_use_tick,
                    charges: resources.charges,
                    cooldown_end_s: resources.cooldown,
                    active_end_s: resources.active,
                    observed_tick: change.max(last_use_tick.unwrap_or_default()),
                })
            })
            .collect()
    }
}

#[derive(Default)]
pub(in crate::collectors) struct GlyphTracker {
    pub(in crate::collectors) history: GlyphHistory,
    serializer: Option<SerializerId>,
    handle: Option<u32>,
    paths: [[Option<FieldPath>; 3]; 2],
}

impl GlyphTracker {
    pub(super) fn on_schema(&mut self, schema: &SendTableSchema) {
        self.handle = None;
        self.serializer = schema.serializer_id("CDOTAGamerulesProxy");
        self.paths = ["Good", "Bad"].map(|side| {
            [
                format!("m_i{side}GlyphCharges"),
                format!("m_f{side}GlyphCooldown"),
                format!("m_f{side}GlyphActiveEndTime"),
            ]
            .map(|field| resolve_field(schema, self.serializer?, &format!("m_pGameRules.{field}")))
        });
    }

    pub(super) fn on_entity(&mut self, entity: &Entity) {
        if self.serializer.is_some() && self.serializer == entity.serializer {
            self.handle = Some(entity.handle());
        }
    }

    pub(super) fn on_chat_event(&mut self, event: &ChatEvent) {
        let msg = &event.message.decoded;
        if msg.r#type() == DotaChatMessage::ChatMessageGlyphUsed
            && let Some(i) = TEAMS.iter().position(|&team| team == msg.playerid_1())
        {
            let uses = &mut self.history.uses[i];
            if uses.last().is_none_or(|(last, _)| *last <= event.tick) {
                record(uses, event.tick, Some(event.tick));
            }
        }
    }

    pub(super) fn finish(&mut self, state: EntityReplayState<'_>) {
        let entity = self
            .handle
            .and_then(|h| state.manager.find_by_handle(h))
            .filter(|e| e.active);
        for (paths, log) in self.paths.iter().zip(&mut self.history.resources) {
            let value = entity
                .map(|e| read_resources(e, paths))
                .filter(|r| *r != Resources::default());
            record(log, state.tick, value);
        }
    }
}

fn read_resources(e: &Entity, [charges, cooldown, active]: &[Option<FieldPath>; 3]) -> Resources {
    let deadline = |path: &Option<FieldPath>| match e.state.get(path.as_ref()?)? {
        FieldValue::Float(s) if s.is_finite() => Some(*s),
        _ => None,
    };
    Resources {
        charges: read_integer(e, charges).filter(|&n| n >= 0),
        cooldown: deadline(cooldown),
        active: deadline(active),
    }
}

#[cfg(test)]
#[test]
fn resource_fields_are_independent_and_preserve_reported_zeros() {
    use crate::schema::FieldState;

    let mut rules = Entity {
        index: 1,
        serial: 1,
        class_id: 0,
        serializer: None,
        active: true,
        class_name: "CDOTAGamerulesProxy".into(),
        state: FieldState::new(),
    };
    let paths = [0, 1, 2].map(|i| Some(FieldPath::try_from(&[i][..]).unwrap()));
    let [charges, cooldown, active] = paths.each_ref().map(|p| p.as_ref().unwrap());

    rules.state.set(cooldown, FieldValue::Float(0.0)).unwrap();
    let legacy = Resources {
        cooldown: Some(0.0),
        ..Resources::default()
    };
    assert_eq!(read_resources(&rules, &paths), legacy);
    rules.state.set(charges, FieldValue::Signed(-1)).unwrap();
    rules
        .state
        .set(active, FieldValue::Float(f64::NAN))
        .unwrap();
    assert_eq!(read_resources(&rules, &paths), legacy);

    rules.state.set(charges, FieldValue::Unsigned(0)).unwrap();
    rules.state.set(active, FieldValue::Float(42.5)).unwrap();
    assert_eq!(
        read_resources(&rules, &paths),
        Resources {
            charges: Some(0),
            active: Some(42.5),
            ..legacy
        }
    );
}
