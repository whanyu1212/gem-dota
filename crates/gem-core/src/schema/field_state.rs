use std::fmt;

use super::field_path::MAX_FIELD_PATH_DEPTH;
use super::{FieldPath, FieldValue};

const INITIAL_SLOTS: usize = 8;
// The largest element index supported by Clarity's S2LongFieldPathFormat.
const MAX_SLOT_INDEX: i32 = 4095;
const SLOT_INDEX_MASK: usize = MAX_SLOT_INDEX as usize;
static PRESENT: FieldValue = FieldValue::Bool(true);

/// Compact scalar decoded value avoiding the 40-byte `FieldValue` stack copy on hot writes.
#[derive(Debug, Clone, Copy)]
pub(super) enum HotValue {
    Bool(bool),
    Signed(i64),
    Unsigned(u64),
    Float(f64),
}

const _: () = assert!(std::mem::size_of::<HotValue>() == 16);

impl HotValue {
    #[inline(always)]
    pub(super) fn into_field_value(self) -> FieldValue {
        match self {
            Self::Bool(value) => FieldValue::Bool(value),
            Self::Signed(value) => FieldValue::Signed(value),
            Self::Unsigned(value) => FieldValue::Unsigned(value),
            Self::Float(value) => FieldValue::Float(value),
        }
    }
}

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
    #[inline(always)]
    fn child_mut(&mut self) -> &mut FieldState {
        if let Self::Child(child) = self {
            return child;
        }
        self.init_child()
    }

    #[cold]
    #[inline(never)]
    fn init_child(&mut self) -> &mut FieldState {
        let length = match std::mem::take(self) {
            Self::Value(value @ (FieldValue::Unsigned(_) | FieldValue::Signed(_))) => Some(value),
            _ => None,
        };
        *self = Self::Child(Box::new(FieldState {
            length,
            ..FieldState::default()
        }));
        let Self::Child(child) = self else {
            unreachable!("the field slot was just initialized as a child");
        };
        child
    }

    #[inline(always)]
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

    /// Create an empty entity state with pre-reserved slot capacity while preserving
    /// the initial logical length of 8 slots.
    #[must_use]
    pub(crate) fn with_capacity(capacity: usize) -> Self {
        let mut slots = Vec::with_capacity(capacity.max(INITIAL_SLOTS));
        slots.resize_with(INITIAL_SLOTS, FieldSlot::default);
        Self {
            slots,
            length: None,
            updated_paths: None,
        }
    }

    /// The ordered paths in the latest decoded update, if an update was read.
    #[inline]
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
        let len = usize::from(path.len).min(MAX_FIELD_PATH_DEPTH);
        if len == 0 {
            return None;
        }
        let mut node = self;
        for &index in &path.indices[..len - 1] {
            let FieldSlot::Child(child) = node.slot(index)? else {
                return None;
            };
            node = child;
        }
        node.slot(path.indices[len - 1])?.read_value()
    }

    #[inline(always)]
    fn slot(&self, index: i32) -> Option<&FieldSlot> {
        if index >= 0 {
            let idx = index as usize;
            // The last slot is spare, matching the Python and Manta growth rule.
            if idx + 1 < self.slots.len() {
                return Some(&self.slots[idx]);
            }
        }
        None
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
    #[inline]
    pub fn set(&mut self, path: &FieldPath, value: FieldValue) -> Result<(), FieldStateError> {
        let Some(slot) = self.leaf_slot_mut(path)? else {
            return Ok(());
        };
        write_leaf(slot, value)
    }

    #[inline]
    pub(super) fn set_hot(
        &mut self,
        path: &FieldPath,
        value: HotValue,
    ) -> Result<(), FieldStateError> {
        let Some(slot) = self.leaf_slot_mut(path)? else {
            return Ok(());
        };
        write_hot_leaf(slot, value)
    }

    #[inline(always)]
    fn leaf_slot_mut(
        &mut self,
        path: &FieldPath,
    ) -> Result<Option<&mut FieldSlot>, FieldStateError> {
        match path.len {
            1 => {
                let i0 = path.indices[0];
                if (i0 as u32) > MAX_SLOT_INDEX as u32 {
                    return Err(err_index(i0));
                }
                Ok(Some(self.slot_mut(i0 as usize)))
            }
            2 => {
                let (i0, i1) = (path.indices[0], path.indices[1]);
                if ((i0 as u32) | (i1 as u32)) > MAX_SLOT_INDEX as u32 {
                    return Err(first_invalid_index(&path.indices[..2]));
                }
                let n1 = self.slot_mut(i0 as usize).child_mut();
                Ok(Some(n1.slot_mut(i1 as usize)))
            }
            3 => {
                let (i0, i1, i2) = (path.indices[0], path.indices[1], path.indices[2]);
                if ((i0 as u32) | (i1 as u32) | (i2 as u32)) > MAX_SLOT_INDEX as u32 {
                    return Err(first_invalid_index(&path.indices[..3]));
                }
                let n1 = self.slot_mut(i0 as usize).child_mut();
                let n2 = n1.slot_mut(i1 as usize).child_mut();
                Ok(Some(n2.slot_mut(i2 as usize)))
            }
            0 => Ok(None),
            _ => self.leaf_slot_mut_deep(path).map(Some),
        }
    }

    #[cold]
    #[inline(never)]
    fn leaf_slot_mut_deep(&mut self, path: &FieldPath) -> Result<&mut FieldSlot, FieldStateError> {
        let indices = path.indices();
        let Some((&leaf, parents)) = indices.split_last() else {
            unreachable!("empty path handled by caller");
        };
        if let Some(&bad) = indices
            .iter()
            .find(|&&index| (index as u32) > MAX_SLOT_INDEX as u32)
        {
            return Err(err_index(bad));
        }
        let mut node = self;
        for &index in parents {
            node = node.slot_mut(index as usize).child_mut();
        }
        Ok(node.slot_mut(leaf as usize))
    }

    #[inline(always)]
    fn slot_mut(&mut self, index: usize) -> &mut FieldSlot {
        let idx = index & SLOT_INDEX_MASK;
        if idx + 2 <= self.slots.len() {
            &mut self.slots[idx]
        } else {
            self.grow_and_slot_mut(idx)
        }
    }

    #[cold]
    #[inline(never)]
    fn grow_and_slot_mut(&mut self, index: usize) -> &mut FieldSlot {
        let size = (index + 2).max(self.slots.len() * 2);
        self.slots.resize_with(size, FieldSlot::default);
        &mut self.slots[index]
    }

    #[cold]
    #[inline(never)]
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

#[inline(always)]
fn write_leaf(slot: &mut FieldSlot, value: FieldValue) -> Result<(), FieldStateError> {
    match (slot, value) {
        (FieldSlot::Value(FieldValue::Float(dst)), FieldValue::Float(v)) => {
            *dst = v;
            Ok(())
        }
        (FieldSlot::Value(FieldValue::Unsigned(dst)), FieldValue::Unsigned(v)) => {
            *dst = v;
            Ok(())
        }
        (FieldSlot::Value(FieldValue::Signed(dst)), FieldValue::Signed(v)) => {
            *dst = v;
            Ok(())
        }
        (FieldSlot::Value(FieldValue::Bool(dst)), FieldValue::Bool(v)) => {
            *dst = v;
            Ok(())
        }
        (slot @ FieldSlot::Empty, v) => {
            *slot = FieldSlot::Value(v);
            Ok(())
        }
        (slot, v) => write_leaf_cold(slot, v),
    }
}

#[cold]
#[inline(never)]
fn write_leaf_cold(slot: &mut FieldSlot, value: FieldValue) -> Result<(), FieldStateError> {
    match slot {
        FieldSlot::Child(child) => child.set_length(value),
        _ => {
            *slot = FieldSlot::Value(value);
            Ok(())
        }
    }
}

#[inline(always)]
fn write_hot_leaf(slot: &mut FieldSlot, value: HotValue) -> Result<(), FieldStateError> {
    match value {
        HotValue::Float(v) => {
            if let FieldSlot::Value(FieldValue::Float(dst)) = slot {
                *dst = v;
                return Ok(());
            }
        }
        HotValue::Unsigned(v) => {
            if let FieldSlot::Value(FieldValue::Unsigned(dst)) = slot {
                *dst = v;
                return Ok(());
            }
        }
        HotValue::Signed(v) => {
            if let FieldSlot::Value(FieldValue::Signed(dst)) = slot {
                *dst = v;
                return Ok(());
            }
        }
        HotValue::Bool(v) => {
            if let FieldSlot::Value(FieldValue::Bool(dst)) = slot {
                *dst = v;
                return Ok(());
            }
        }
    }
    write_hot_leaf_cold(slot, value)
}

#[cold]
#[inline(never)]
fn write_hot_leaf_cold(slot: &mut FieldSlot, value: HotValue) -> Result<(), FieldStateError> {
    match slot {
        FieldSlot::Child(child) => child.set_length(value.into_field_value()),
        _ => {
            *slot = FieldSlot::Value(value.into_field_value());
            Ok(())
        }
    }
}

#[cold]
#[inline(never)]
fn err_index(index: i32) -> FieldStateError {
    FieldStateError::Index(index)
}

#[cold]
#[inline(never)]
fn first_invalid_index(indices: &[i32]) -> FieldStateError {
    let bad = indices
        .iter()
        .copied()
        .find(|&index| (index as u32) > MAX_SLOT_INDEX as u32)
        .unwrap_or(-1);
    FieldStateError::Index(bad)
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
    use super::{FieldPath, FieldSlot, FieldState, FieldStateError, FieldValue, HotValue};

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

    #[test]
    fn depth_four_plus_set_get_and_atomic_reject() {
        let mut state = FieldState::new();
        let deep = path(&[1, 2, 3, 4, 5]);
        state.set_hot(&deep, HotValue::Signed(-77)).unwrap();
        assert_eq!(state.get(&deep), Some(&FieldValue::Signed(-77)));

        let snap = state.clone();
        for bad_path in [
            vec![1, -1],
            vec![1, 2, 4096],
            vec![1, 2, 3, -5],
            vec![1, 2, 3, 4, 5, 4096],
        ] {
            assert!(matches!(
                state.set(&path(&bad_path), FieldValue::Bool(true)),
                Err(FieldStateError::Index(_))
            ));
            assert_eq!(state, snap);
        }
    }

    #[test]
    fn with_capacity_preserves_logical_slot_growth() {
        let mut state = FieldState::with_capacity(64);
        assert_eq!(state.slots().len(), 8);
        assert_eq!(state, FieldState::new());
        state.set(&path(&[7]), FieldValue::Unsigned(1)).unwrap();
        assert_eq!(state.slots().len(), 16);
        assert_eq!(state.get(&path(&[7])), Some(&FieldValue::Unsigned(1)));
    }

    #[test]
    fn hot_in_place_overwrites_and_variant_switches() {
        let mut state = FieldState::new();
        let p = path(&[2, 1]);

        state.set_hot(&p, HotValue::Float(1.5)).unwrap();
        state.set_hot(&p, HotValue::Float(2.5)).unwrap();
        assert_eq!(state.get(&p), Some(&FieldValue::Float(2.5)));

        state.set_hot(&p, HotValue::Unsigned(9)).unwrap();
        state.set_hot(&p, HotValue::Unsigned(10)).unwrap();
        assert_eq!(state.get(&p), Some(&FieldValue::Unsigned(10)));

        state.set_hot(&p, HotValue::Signed(-3)).unwrap();
        state.set_hot(&p, HotValue::Signed(-4)).unwrap();
        assert_eq!(state.get(&p), Some(&FieldValue::Signed(-4)));

        state.set_hot(&p, HotValue::Bool(true)).unwrap();
        state.set_hot(&p, HotValue::Bool(false)).unwrap();
        assert_eq!(state.get(&p), Some(&FieldValue::Bool(false)));

        state
            .set(&p, FieldValue::String("hero".to_owned()))
            .unwrap();
        assert_eq!(state.get(&p), Some(&FieldValue::String("hero".to_owned())));
        state.set_hot(&p, HotValue::Unsigned(1)).unwrap();
        assert_eq!(state.get(&p), Some(&FieldValue::Unsigned(1)));

        // Writing hot length to a Child node preserves/trims and rejects negative length.
        let parent = path(&[2]);
        state.set_hot(&parent, HotValue::Unsigned(1)).unwrap();
        assert_eq!(state.get(&p), None);
        assert_eq!(
            state.set_hot(&parent, HotValue::Signed(-1)),
            Err(FieldStateError::NegativeLength(-1))
        );
    }
}
