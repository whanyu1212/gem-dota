//! Descriptor-driven Source 1 game events. The descriptor selects the value
//! field, including Clarity's long and short encodings for player IDs (8/9).

use std::collections::{HashMap, HashSet};
use std::fmt;

use crate::proto::{
    CMsgSource1LegacyGameEvent, CMsgSource1LegacyGameEventList,
    c_msg_source1_legacy_game_event::KeyT,
};

/// A value read from a legacy event key.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum EventValue<'a> {
    String(&'a str),
    Float(f32),
    Int(i32),
    Bool(bool),
    Uint64(u64),
}

/// An event field present in the message had an unsupported descriptor type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnsupportedKey(pub i32);

impl fmt::Display for UnsupportedKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unsupported game event key type {}", self.0)
    }
}
impl std::error::Error for UnsupportedKey {}

fn value(key: &KeyT, kind: i32) -> Result<EventValue<'_>, UnsupportedKey> {
    Ok(match kind {
        1 => EventValue::String(key.val_string()),
        2 => EventValue::Float(key.val_float()),
        3 | 8 => EventValue::Int(key.val_long()),
        4 | 9 => EventValue::Int(key.val_short()),
        5 => EventValue::Int(key.val_byte()),
        6 => EventValue::Bool(key.val_bool()),
        7 => EventValue::Uint64(key.val_uint64()),
        other => return Err(UnsupportedKey(other)),
    })
}

/// A registered descriptor with fields in insertion order.
#[derive(Debug)]
pub struct EventSchema {
    pub name: String,
    fields: Vec<(String, usize, i32)>,
}

/// Borrowed event view. Only inspecting a present, unsupported field produces an error.
#[derive(Clone, Copy)]
pub struct GameEvent<'a> {
    pub schema: &'a EventSchema,
    keys: &'a [KeyT],
}

impl<'a> GameEvent<'a> {
    /// Reads a named field. A missing descriptor field or omitted message key returns None.
    ///
    /// # Errors
    /// Returns the type ID if the named key has an unsupported type.
    pub fn get(&self, name: &str) -> Result<Option<EventValue<'a>>, UnsupportedKey> {
        let field = self.schema.fields.iter().find(|(field, ..)| field == name);
        field
            .and_then(|(_, index, kind)| self.keys.get(*index).map(|key| value(key, *kind)))
            .transpose()
    }

    /// Iterates the present keys in descriptor order, decoding values on demand.
    pub fn fields(
        &self,
    ) -> impl Iterator<Item = Result<(&'a str, EventValue<'a>), UnsupportedKey>> {
        self.schema.fields.iter().filter_map(|(name, index, kind)| {
            self.keys
                .get(*index)
                .map(|key| value(key, *kind).map(|v| (name.as_str(), v)))
        })
    }
}

type Handler = Box<dyn FnMut(GameEvent<'_>) -> Result<(), UnsupportedKey> + Send + Sync>;

/// Registry and ordered named-event subscriptions for one replay.
#[derive(Default)]
pub struct GameEvents {
    schemas: HashMap<i32, EventSchema>,
    names: HashSet<String>,
    handlers: HashMap<String, Vec<Handler>>,
}

impl GameEvents {
    /// Registers the descriptors in a game-event list, replacing reused IDs.
    pub fn register(&mut self, list: &CMsgSource1LegacyGameEventList) {
        for descriptor in &list.descriptors {
            let mut fields = Vec::new();
            let mut positions = HashMap::new();
            for (i, key) in descriptor.keys.iter().enumerate() {
                // Repeated names keep their first position but refer to their last key.
                let entry = (key.name().to_owned(), i, key.r#type());
                if let Some(&pos) = positions.get(key.name()) {
                    fields[pos] = entry;
                } else {
                    positions.insert(key.name(), fields.len());
                    fields.push(entry);
                }
            }
            self.names.insert(descriptor.name().to_owned());
            self.schemas.insert(
                descriptor.eventid(),
                EventSchema {
                    name: descriptor.name().to_owned(),
                    fields,
                },
            );
        }
    }

    /// Whether a descriptor with this name has been registered.
    pub fn has_event(&self, name: &str) -> bool {
        self.names.contains(name)
    }

    /// Returns a typed view when the event ID has a registered descriptor.
    pub fn event<'a>(&'a self, msg: &'a CMsgSource1LegacyGameEvent) -> Option<GameEvent<'a>> {
        self.schemas.get(&msg.eventid()).map(|schema| GameEvent {
            schema,
            keys: &msg.keys,
        })
    }

    /// Subscribes a callback, including before the descriptor arrives.
    pub fn on_game_event(
        &mut self,
        name: &str,
        handler: impl FnMut(GameEvent<'_>) -> Result<(), UnsupportedKey> + Send + Sync + 'static,
    ) {
        self.handlers
            .entry(name.to_owned())
            .or_default()
            .push(Box::new(handler));
    }

    /// Sends a typed view to subscribers in registration order. Unobserved events are ignored.
    ///
    /// # Errors
    /// Propagates an unsupported field read by a subscriber.
    pub fn dispatch(&mut self, msg: &CMsgSource1LegacyGameEvent) -> Result<(), UnsupportedKey> {
        if let Some(schema) = self.schemas.get(&msg.eventid()) {
            if let Some(handlers) = self.handlers.get_mut(&schema.name) {
                for handler in handlers {
                    handler(GameEvent {
                        schema,
                        keys: &msg.keys,
                    })?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::c_msg_source1_legacy_game_event_list::{DescriptorT, KeyT as KeyDescriptor};
    use std::sync::{Arc, Mutex};

    #[test]
    fn dispatches_subscribers_in_order() {
        let mut events = GameEvents::default();
        let seen = Arc::new(Mutex::new(Vec::new()));
        for n in 1..=2 {
            let seen = Arc::clone(&seen);
            events.on_game_event("hit", move |e| {
                assert_eq!(e.get("absent")?, None);
                assert_eq!(e.get("userid")?, Some(EventValue::Int(42)));
                seen.lock().unwrap().push(n);
                Ok(())
            });
        }
        let schema = DescriptorT {
            eventid: Some(7),
            name: Some("hit".into()),
            keys: [(8, "userid"), (99, "ignored"), (9, "userid")]
                .map(|(kind, name)| KeyDescriptor {
                    r#type: Some(kind),
                    name: Some(name.into()),
                })
                .to_vec(),
        };
        let msg = CMsgSource1LegacyGameEvent {
            eventid: Some(7),
            keys: vec![
                KeyT::default(),
                KeyT::default(),
                KeyT {
                    val_short: Some(42),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        events.dispatch(&msg).unwrap();
        assert!(seen.lock().unwrap().is_empty());
        events.register(&CMsgSource1LegacyGameEventList {
            descriptors: vec![schema],
        });
        assert!(events.has_event("hit"));
        events.dispatch(&msg).unwrap();
        assert_eq!(*seen.lock().unwrap(), vec![1, 2]);
        let view = events.event(&msg).unwrap();
        assert_eq!(
            view.fields().collect::<Vec<_>>(),
            vec![Ok(("userid", EventValue::Int(42))), Err(UnsupportedKey(99))]
        );
    }
}
