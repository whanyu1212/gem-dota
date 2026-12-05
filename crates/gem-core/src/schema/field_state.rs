use std::fmt;

use super::{FieldPath, FieldValue};

const INITIAL_SLOTS: usize = 8;
// The largest element index supported by Clarity's S2LongFieldPathFormat.
const MAX_SLOT_INDEX: i32 = 4095;
static PRESENT: FieldValue = FieldValue::Bool(true);

/// A slot in a field-state node.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum FieldSlot {
    /// A slot without a decoded value.
    #[default]
    Empty,
    /// A decoded scalar, vector, string, or binary leaf.
    Value(FieldValue),
    /// A nested table or array with its own slots and optional length.
    Child(Box<FieldState>),
}

impl FieldSlot {
    fn child_mut(&mut self) -> &mut FieldState {
        if !matches!(self, Self::Child(_)) {
            let length = match std::mem::take(self) {
                Self::Value(value @ (FieldValue::Unsigned(_) | FieldValue::Signed(_))) => {
                    Some(value)
                }
                _ => None,
            };
            *self = Self::Child(Box::new(FieldState {
                length,
                ..FieldState::default()
            }));
        }
        let Self::Child(child) = self else {
            unreachable!("the field slot was just initialized as a child");
        };
        child
    }

    fn read_value(&self) -> Option<&FieldValue> {
        match self {
            Self::Empty => None,
            Self::Value(value) => Some(value),
            Self::Child(node) => Some(node.length.as_ref().unwrap_or(&PRESENT)),
        }
    }
}

/// The decoded values, nested arrays, and changed paths of an entity.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldState {
    slots: Vec<FieldSlot>,
    length: Option<FieldValue>,
    pub(super) updated_paths: Option<Vec<FieldPath>>,
}

impl Default for FieldState {
    fn default() -> Self {
        Self {
            slots: vec![FieldSlot::Empty; INITIAL_SLOTS],
            length: None,
            updated_paths: None,
        }
    }
}

impl FieldState {
    /// Create an empty entity state with the reference parser's initial capacity.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The ordered paths in the latest decoded update, if an update was read.
    #[must_use]
    pub fn updated_paths(&self) -> Option<&[FieldPath]> {
        self.updated_paths.as_deref()
    }

    /// The node's retained element count when it represents a variable-length field.
    #[must_use]
    pub fn length(&self) -> Option<&FieldValue> {
        self.length.as_ref()
    }

    /// The allocated slots in the node, including empty entries.
    #[must_use]
    pub fn slots(&self) -> &[FieldSlot] {
        &self.slots
    }

    /// Read a field value, a child array's length, or a nested table's presence.
    #[must_use]
    pub fn get(&self, path: &FieldPath) -> Option<&FieldValue> {
        let (leaf, parents) = path.indices().split_last()?;
        let mut node = self;
        for &index in parents {
            let FieldSlot::Child(child) = node.slot(index)? else {
                return None;
            };
            node = child;
        }
        node.slot(*leaf)?.read_value()
    }

    fn slot(&self, index: i32) -> Option<&FieldSlot> {
        let index = usize::try_from(index).ok()?;
        // The last slot is spare, matching the Python and Manta growth rule.
        if index + 2 > self.slots.len() {
            return None;
        }
        self.slots.get(index)
    }

    /// Store a decoded value, allocating intermediate nodes when necessary.
    ///
    /// Writes to existing nodes preserve their children. An integer updates the
    /// length and clears elements at or beyond it without reducing capacity.
    ///
    /// # Errors
    ///
    /// Returns an error for a component outside the supported index range or a
    /// negative length written to an existing node.
    pub fn set(&mut self, path: &FieldPath, value: FieldValue) -> Result<(), FieldStateError> {
        let Some((leaf, parents)) = path.indices().split_last() else {
            return Ok(());
        };
        if let Some(&index) = path
            .indices()
            .iter()
            .find(|index| !(0..=MAX_SLOT_INDEX).contains(index))
        {
            return Err(FieldStateError::Index(index));
        }
        let mut node = self;
        for &index in parents {
            node = node.slot_mut(index as usize).child_mut();
        }
        match node.slot_mut(*leaf as usize) {
            FieldSlot::Child(child) => child.set_length(value),
            slot => {
                *slot = FieldSlot::Value(value);
                Ok(())
            }
        }
    }

    fn slot_mut(&mut self, index: usize) -> &mut FieldSlot {
        if index + 2 > self.slots.len() {
            let size = (index + 2).max(self.slots.len() * 2);
            self.slots.resize_with(size, FieldSlot::default);
        }
        &mut self.slots[index]
    }

    fn set_length(&mut self, value: FieldValue) -> Result<(), FieldStateError> {
        let length = match &value {
            FieldValue::Unsigned(length) => *length,
            FieldValue::Signed(length) => {
                u64::try_from(*length).map_err(|_| FieldStateError::NegativeLength(*length))?
            }
            _ => return Ok(()),
        };
        self.length = Some(value);
        if let Some(trimmed) = usize::try_from(length)
            .ok()
            .and_then(|length| self.slots.get_mut(length..))
        {
            trimmed.fill_with(FieldSlot::default);
        }
        Ok(())
    }
}

/// An invalid component or length in an entity state update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FieldStateError {
    /// The field index is negative or exceeds the reference format's storage range.
    Index(i32),
    /// An existing collection received a negative length.
    NegativeLength(i64),
}

impl fmt::Display for FieldStateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Index(index) => write!(
                f,
                "field state index {index} is outside 0..={MAX_SLOT_INDEX}"
            ),
            Self::NegativeLength(length) => write!(f, "negative field state length {length}"),
        }
    }
}

impl std::error::Error for FieldStateError {}

#[cfg(test)]
mod tests {
    use super::{FieldPath, FieldSlot, FieldState, FieldStateError, FieldValue};

    fn path(indices: &[i32]) -> FieldPath {
        FieldPath::try_from(indices).unwrap()
    }

    #[test]
    fn grows_sparse_nested_slots() {
        let mut state = FieldState::new();
        state
            .set(&path(&[7, 100, 2]), FieldValue::Unsigned(42))
            .unwrap();
        assert_eq!(state.slots().len(), 16);
        let FieldSlot::Child(child) = &state.slots()[7] else {
            panic!("expected a nested table at slot 7");
        };
        assert_eq!(child.slots().len(), 102);
        assert_eq!(
            state.get(&path(&[7, 100, 2])),
            Some(&FieldValue::Unsigned(42))
        );
        assert_eq!(state.get(&path(&[7, 100])), Some(&FieldValue::Bool(true)));
        assert_eq!(state.get(&path(&[7, 101, 2])), None);
    }

    #[test]
    fn length_preserves_and_trims_children() {
        let mut state = FieldState::new();
        let array = path(&[0]);
        let keep = path(&[0, 0, 0]);
        let discard = path(&[0, 1, 0]);
        state.set(&array, FieldValue::Unsigned(2)).unwrap();
        state.set(&keep, FieldValue::Bool(true)).unwrap();
        state.set(&discard, FieldValue::Bool(false)).unwrap();
        assert_eq!(state.get(&array), Some(&FieldValue::Unsigned(2)));

        state.set(&array, FieldValue::Bool(false)).unwrap();
        assert_eq!(state.get(&discard), Some(&FieldValue::Bool(false)));

        state.set(&array, FieldValue::Unsigned(1)).unwrap();
        assert_eq!(state.get(&array), Some(&FieldValue::Unsigned(1)));
        assert_eq!(state.get(&discard), None);
        state.set(&array, FieldValue::Unsigned(2)).unwrap();
        assert_eq!(state.get(&keep), Some(&FieldValue::Bool(true)));
        assert_eq!(state.get(&discard), None);
        let FieldSlot::Child(child) = &state.slots()[0] else {
            panic!("the array must retain its child allocation");
        };
        assert_eq!(child.slots().len(), 8);
    }

    #[test]
    fn rejects_nested_path_atomically() {
        let mut state = FieldState::new();
        state.set(&path(&[0]), FieldValue::Bool(false)).unwrap();
        let before = state.clone();
        assert_eq!(
            state.set(&path(&[0, 4096]), FieldValue::Unsigned(42)),
            Err(FieldStateError::Index(4096))
        );
        assert_eq!(state, before);
        assert_eq!(state.get(&path(&[0])), Some(&FieldValue::Bool(false)));
    }

    #[test]
    fn empty_path_is_noop() {
        let mut state = FieldState::new();
        let empty = path(&[]);
        state.set(&empty, FieldValue::Bool(true)).unwrap();
        assert!(state.get(&empty).is_none());
        assert_eq!(state, FieldState::new());
    }

    #[test]
    fn rejects_invalid_sparse_indices() {
        let mut state = FieldState::new();
        for index in [-1, 4096, i32::MAX] {
            assert_eq!(
                state.set(&path(&[index]), FieldValue::Bool(true)),
                Err(FieldStateError::Index(index))
            );
            assert_eq!(state.slots().len(), 8);
        }
    }
}
