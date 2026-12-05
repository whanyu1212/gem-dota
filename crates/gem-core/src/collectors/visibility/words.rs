//! Team visibility is a 16,384-bit slot-indexed mask. Each team may omit individual words.

use super::{Entity, EntityOp, FieldPath, Identity, SendTableSchema, VisibilityState};
use crate::schema::{FieldValue, SerializerId};
use crate::state::entities::resolve_field;
use std::collections::HashMap;

const WORD_COUNT: usize = 256;

struct WordPaths {
    root: i32,
    paths: Vec<FieldPath>,
}

impl WordPaths {
    fn word(&self, path: &FieldPath) -> Option<usize> {
        let &[root, word] = path.indices() else {
            return None;
        };
        (root == self.root)
            .then_some(usize::try_from(word).ok()?)
            .filter(|&word| word < WORD_COUNT)
    }
}

pub(super) struct TeamWords {
    paths: HashMap<SerializerId, WordPaths>,
    teams: [Option<Identity>; 2],
    values: [Vec<Option<u64>>; 2],
    sampled: HashMap<u32, [Option<u64>; 2]>,
    pub dirty: bool,
}

impl Default for TeamWords {
    fn default() -> Self {
        Self {
            paths: HashMap::new(),
            teams: [None; 2],
            values: std::array::from_fn(|_| vec![None; WORD_COUNT]),
            sampled: HashMap::new(),
            dirty: false,
        }
    }
}

impl TeamWords {
    pub fn on_schema(&mut self, schema: &SendTableSchema) {
        self.paths.clear();
        for &serializer in schema.roots() {
            let Some(first) = resolve_field(schema, serializer, "m_bNPCVisibleState.0000") else {
                continue;
            };
            let &[root, 0] = first.indices() else {
                continue;
            };
            let paths = (0..WORD_COUNT as i32)
                .map(|word| {
                    FieldPath::try_from(&[root, word][..]).expect("two components fit a field path")
                })
                .collect();
            self.paths.insert(serializer, WordPaths { root, paths });
        }
    }

    pub fn observe(&mut self, side: usize, entity: &Entity, op: EntityOp) -> bool {
        let Some(fields) = entity.serializer.and_then(|id| self.paths.get(&id)) else {
            return false;
        };
        let updated = entity.state.updated_paths();
        let identity = (entity.index, entity.serial);
        let same_entity = self.teams[side] == Some(identity);
        let admitted = op != EntityOp::UPDATED
            || updated.is_none_or(|paths| paths.iter().any(|p| fields.word(p).is_some()));
        let whole_array =
            updated.is_some_and(|paths| paths.iter().any(|p| p.indices() == [fields.root]));
        // A root-only write bypasses the registration's field gate, but a
        // previously tracked team's live array can shrink. Retain that value
        // for the next packet that actually requests a sample of this word.
        if !admitted && !(same_entity && whole_array) {
            return false;
        }
        self.dirty |= admitted;
        let deleted = op.has(EntityOp::DELETED);
        if deleted && !same_entity {
            return admitted;
        }
        self.teams[side] = (!deleted).then_some(identity);
        let mut read_word = |word: usize| {
            self.values[side][word] = if deleted {
                None
            } else {
                entity.state.get(&fields.paths[word]).and_then(bits)
            };
        };
        // A normal delta rewrites only its listed words. Lifecycle events and a
        // write to the whole array can change words absent from the delta paths.
        let delta = updated.filter(|_| same_entity && op == EntityOp::UPDATED && !whole_array);
        if let Some(paths) = delta {
            paths
                .iter()
                .filter_map(|p| fields.word(p))
                .for_each(read_word);
        } else {
            for word in 0..WORD_COUNT {
                read_word(word);
            }
        }
        admitted
    }

    pub fn sampled(&self, word: u32) -> bool {
        self.sampled.contains_key(&word)
    }

    pub fn sample(&mut self, word: u32) -> bool {
        let value = self
            .values
            .each_ref()
            .map(|words| words.get(word as usize).copied().flatten());
        self.sampled.insert(word, value) != Some(value)
    }

    pub fn states(&self, index: u32) -> [VisibilityState; 2] {
        self.sampled
            .get(&(index >> 6))
            .copied()
            .unwrap_or_default()
            .map(|word| match word {
                None => VisibilityState::Unknown,
                Some(value) if value & (1 << (index & 63)) != 0 => VisibilityState::Visible,
                Some(_) => VisibilityState::Hidden,
            })
    }
}

fn bits(value: &FieldValue) -> Option<u64> {
    match value {
        FieldValue::Unsigned(word) => Some(*word),
        FieldValue::Signed(word) => Some(*word as u64),
        FieldValue::Bool(bit) => Some(u64::from(*bit)),
        _ => None,
    }
}
