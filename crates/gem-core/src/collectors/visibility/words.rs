//! Team visibility is a 16,384-bit slot-indexed mask. Each team may omit individual words.

use super::{Entity, EntityOp, FieldPath, Identity, SendTableSchema, VisibilityState};
use crate::schema::FieldValue;
use crate::state::entities::resolve_field;

pub(super) const WORD_COUNT: usize = 256;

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
    paths: Vec<Option<WordPaths>>,
    teams: [Option<Identity>; 2],
    values: [Vec<Option<u64>>; 2],
    sampled: [Option<[Option<u64>; 2]>; WORD_COUNT],
    pub dirty: bool,
}

impl Default for TeamWords {
    fn default() -> Self {
        Self {
            paths: Vec::new(),
            teams: [None; 2],
            values: std::array::from_fn(|_| vec![None; WORD_COUNT]),
            sampled: [None; WORD_COUNT],
            dirty: false,
        }
    }
}

impl TeamWords {
    pub fn on_schema(&mut self, schema: &SendTableSchema) {
        self.paths.clear();
        self.paths.resize_with(schema.serializers().len(), || None);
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
            self.paths[serializer.index()] = Some(WordPaths { root, paths });
        }
    }

    pub fn observe(&mut self, side: usize, entity: &Entity, op: EntityOp) -> bool {
        let Some(fields) = entity
            .serializer
            .and_then(|id| self.paths.get(id.index()).and_then(Option::as_ref))
        else {
            // An alias can replace the team entity at the same slot and serial.
            // Never authorize sightings with its predecessor's mask.
            if op.has(EntityOp::ENTERED) && self.teams[side].take().is_some() {
                self.values[side].fill(None);
                self.dirty = true;
                return true;
            }
            return false;
        };
        let updated = entity.state.updated_paths();
        let identity = (entity.index, entity.serial);
        let same_entity = self.teams[side] == Some(identity);
        let admitted = op != EntityOp::UPDATED
            || updated.is_none_or(|paths| paths.iter().any(|p| fields.word(p).is_some()));
        let whole_array = updated.is_some_and(|paths| {
            paths
                .iter()
                .any(|p| p.first_component() == Some(fields.root) && p.indices().len() == 1)
        });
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

    #[inline]
    pub fn live_visible(
        &self,
        manager: &crate::state::entities::EntityManager,
        side: usize,
        index: u32,
    ) -> bool {
        self.teams[side].is_some_and(|(slot, serial)| {
            manager.find(slot).is_some_and(|team| {
                team.active
                    && team.serial == serial
                    && matches!(
                        (side, team.class_name.as_ref()),
                        (0, "CDOTADataRadiant" | "CDOTA_DataRadiant")
                            | (1, "CDOTADataDire" | "CDOTA_DataDire")
                    )
            })
        }) && self.values[side]
            .get((index >> 6) as usize)
            .copied()
            .flatten()
            .is_some_and(|word| word & (1 << (index & 63)) != 0)
    }

    #[inline]
    pub fn sampled(&self, word: u32) -> bool {
        self.sampled.get(word as usize).is_some_and(Option::is_some)
    }

    /// Sample one 64-entity word and return a bitmask of slots whose visibility state changed.
    #[inline]
    pub fn sample(&mut self, word: u32) -> u64 {
        let idx = word as usize;
        let value = self
            .values
            .each_ref()
            .map(|words| words.get(idx).copied().flatten());
        let Some(slot) = self.sampled.get_mut(idx) else {
            return 0;
        };
        let Some(prev) = slot.replace(value) else {
            return u64::MAX;
        };
        let side_diff = |a: Option<u64>, b: Option<u64>| match (a, b) {
            (Some(x), Some(y)) => x ^ y,
            (None, None) => 0,
            _ => u64::MAX,
        };
        side_diff(prev[0], value[0]) | side_diff(prev[1], value[1])
    }

    #[inline]
    pub fn states(&self, index: u32) -> [VisibilityState; 2] {
        let word_idx = (index >> 6) as usize;
        self.sampled
            .get(word_idx)
            .copied()
            .flatten()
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

#[test]
fn same_serial_replacement_cannot_authorize_enemy_vitals() {
    use crate::collectors::{
        EntityCollectors,
        test_entities::{message, replay},
    };
    use crate::replay::ReplayObserver;

    let mut r = replay(&["CDOTA_DataRadiant", "CDOTADataDire"], &["m_iTeamNum"]);
    let mut c = EntityCollectors::new([], 150);
    c.on_schema(r.entity_manager.as_ref().unwrap().schema());
    message(&mut r, &mut c, 1, 2, 0, 1, &[2]);
    let mut words = TeamWords::default();
    words.teams[0] = Some((1, 1));
    words.values[0][0] = Some(1 << 5);
    assert!(words.live_visible(r.entity_manager.as_ref().unwrap(), 0, 5));
    message(&mut r, &mut c, 1, 2, 1, 1, &[3]);
    assert!(!words.live_visible(r.entity_manager.as_ref().unwrap(), 0, 5));
}
