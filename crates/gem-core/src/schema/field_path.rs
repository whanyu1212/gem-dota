use std::fmt;

use crate::binary::{BinaryError, BitReader};

/// Maximum number of indexed components in a Source 2 field path.
pub const MAX_FIELD_PATH_DEPTH: usize = 7;

// Clarity's FieldReader reserves this many property slots for a single update.
const MAX_UPDATED_FIELDS: usize = 0x3fff;

/// A compact path from an entity's root serializer to a field value.
///
/// An empty path is allowed for direct state lookups and writes, where it is a
/// miss or no-op. Decoded entity paths always contain at least one component.
#[derive(Debug, Clone, Copy, Eq)]
pub struct FieldPath {
    pub(super) indices: [i32; MAX_FIELD_PATH_DEPTH],
    pub(super) len: u8,
}

impl std::hash::Hash for FieldPath {
    #[inline]
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.indices().hash(state);
    }
}

impl PartialEq for FieldPath {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        if self.len != other.len {
            return false;
        }
        let n = usize::from(self.len);
        // Check first component immediately to reject ~98% of mismatches without memcmp.
        if n > 0 && self.indices[0] != other.indices[0] {
            return false;
        }
        let mut i = 1;
        while i < n {
            if self.indices[i] != other.indices[i] {
                return false;
            }
            i += 1;
        }
        true
    }
}

impl FieldPath {
    /// Read the active components in traversal order.
    #[inline]
    #[must_use]
    pub fn indices(&self) -> &[i32] {
        let len = usize::from(self.len).min(MAX_FIELD_PATH_DEPTH);
        &self.indices[..len]
    }

    /// 64-bit signature bit over the path's length and top three components.
    ///
    /// Relies on the invariant that inactive slots (`indices[len..]`) are zeroed.
    #[inline(always)]
    pub(crate) fn sig_bit(&self) -> u64 {
        let a = self.indices[0] as u32;
        let b = self.indices[1] as u32;
        let c = self.indices[2] as u32;
        let h = a.wrapping_mul(0x9E37_79B1)
            ^ b.wrapping_mul(0x85EB_CA77)
            ^ c.wrapping_mul(0xC2B2_AE3D)
            ^ (u32::from(self.len) << 24);
        1u64 << ((h ^ (h >> 16)) & 63)
    }

    /// First path component, if non-empty.
    #[inline(always)]
    pub(crate) fn first_component(&self) -> Option<i32> {
        (self.len > 0).then_some(self.indices[0])
    }

    /// Exact 3-component tuple for depth-3 fast matching.
    #[inline(always)]
    pub(crate) fn components3(&self) -> Option<(i32, i32, i32)> {
        (self.len == 3).then_some((self.indices[0], self.indices[1], self.indices[2]))
    }

    fn initial() -> Self {
        Self {
            indices: [-1, 0, 0, 0, 0, 0, 0],
            len: 1,
        }
    }

    fn increment_at(&mut self, level: usize, delta: i64) -> Result<(), FieldPathError> {
        let value = self.indices[level];
        self.indices[level] = i32::try_from(i64::from(value) + delta)
            .map_err(|_| FieldPathError::IndexOverflow { value, delta })?;
        Ok(())
    }

    fn increment(&mut self, delta: i64) -> Result<(), FieldPathError> {
        self.increment_at(usize::from(self.len) - 1, delta)
    }

    fn pop(&mut self, count: u32) -> Result<(), FieldPathError> {
        let depth = i64::from(self.len) - i64::from(count);
        self.indices[check_depth(depth)?..usize::from(self.len)].fill(0);
        self.len = depth as u8;
        Ok(())
    }

    fn push(
        &mut self,
        reader: &mut BitReader<'_>,
        count: u32,
        operand: ChildOperand,
    ) -> Result<(), FieldPathError> {
        for _ in 0..count {
            let depth = i64::from(self.len) + 1;
            match operand {
                // A Python assignment reads the operand before indexing the
                // new slot. An augmented assignment must index the slot first.
                ChildOperand::Assign(operand) => {
                    let value = operand.read(reader)?;
                    let level = check_depth(depth)? - 1;
                    self.indices[level] =
                        i32::try_from(value).map_err(|_| FieldPathError::IndexOverflow {
                            value: 0,
                            delta: value,
                        })?;
                }
                ChildOperand::Relative(operand) => {
                    let level = check_depth(depth)? - 1;
                    self.increment_at(level, operand.read(reader)?)?;
                }
            }
            self.len += 1;
        }
        Ok(())
    }

    fn patch(
        &mut self,
        reader: &mut BitReader<'_>,
        operand: Operand,
    ) -> Result<(), FieldPathError> {
        for level in 0..usize::from(self.len) {
            if reader.read_boolean()? {
                self.increment_at(level, operand.read(reader)?)?;
            }
        }
        Ok(())
    }
}

impl TryFrom<&[i32]> for FieldPath {
    type Error = FieldPathError;

    fn try_from(indices: &[i32]) -> Result<Self, Self::Error> {
        let mut slots = [0; MAX_FIELD_PATH_DEPTH];
        let dest = slots
            .get_mut(..indices.len())
            .ok_or(FieldPathError::Depth(indices.len() as i64))?;
        dest.copy_from_slice(indices);
        Ok(Self {
            indices: slots,
            len: indices.len() as u8,
        })
    }
}

/// An invalid or truncated field-path sequence.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum FieldPathError {
    /// Input ended while reading a code or an operand.
    Binary(BinaryError),
    /// The operation would leave a path outside the supported depth.
    Depth(i64),
    /// An accumulated component does not fit a signed 32-bit index.
    IndexOverflow {
        /// Previous component value.
        value: i32,
        /// Operand added to the component.
        delta: i64,
    },
    /// The update exceeds the reference parser's property limit.
    TooManyPaths,
}

impl fmt::Display for FieldPathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Binary(source) => source.fmt(f),
            Self::Depth(depth) => write!(
                f,
                "field path depth {depth} is outside 1..={MAX_FIELD_PATH_DEPTH}"
            ),
            Self::IndexOverflow { value, delta } => {
                write!(f, "field path index {value} plus {delta} exceeds i32")
            }
            Self::TooManyPaths => write!(
                f,
                "field path sequence exceeds {MAX_UPDATED_FIELDS} updates"
            ),
        }
    }
}

impl std::error::Error for FieldPathError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Binary(source) => Some(source),
            _ => None,
        }
    }
}

impl From<BinaryError> for FieldPathError {
    fn from(error: BinaryError) -> Self {
        Self::Binary(error)
    }
}

#[cold]
#[inline(never)]
fn err_too_many_paths() -> FieldPathError {
    FieldPathError::TooManyPaths
}

#[cold]
#[inline(never)]
fn err_depth(depth: i64) -> FieldPathError {
    FieldPathError::Depth(depth)
}

#[cold]
#[inline(never)]
fn err_index_overflow(value: i32, delta: i64) -> FieldPathError {
    FieldPathError::IndexOverflow { value, delta }
}

fn check_depth(depth: i64) -> Result<usize, FieldPathError> {
    if (1..=MAX_FIELD_PATH_DEPTH as i64).contains(&depth) {
        Ok(depth as usize)
    } else {
        Err(err_depth(depth))
    }
}

/// Decode the ordered paths of an entity delta, consuming its finish code.
///
/// # Errors
///
/// Returns an error if the path stream is truncated or an operation yields an
/// unsupported depth, component, or number of updates.
pub fn read_field_paths(reader: &mut BitReader<'_>) -> Result<Vec<FieldPath>, FieldPathError> {
    let mut paths = Vec::new();
    read_field_paths_into(reader, &mut paths)?;
    Ok(paths)
}

#[inline(always)]
fn inc_last(path: &mut FieldPath, last_idx: usize, delta: i32) -> Result<(), FieldPathError> {
    let value = path.indices[last_idx];
    path.indices[last_idx] = value
        .checked_add(delta)
        .ok_or_else(|| err_index_overflow(value, i64::from(delta)))?;
    Ok(())
}

#[inline(always)]
fn inc_last_i64(path: &mut FieldPath, last_idx: usize, delta: i64) -> Result<(), FieldPathError> {
    let value = path.indices[last_idx];
    path.indices[last_idx] =
        i32::try_from(i64::from(value) + delta).map_err(|_| err_index_overflow(value, delta))?;
    Ok(())
}

#[inline(always)]
fn push_i64(path: &mut FieldPath, last_idx: &mut usize, value: i64) -> Result<(), FieldPathError> {
    let next = *last_idx + 1;
    if next >= MAX_FIELD_PATH_DEPTH {
        return Err(err_depth((next + 1) as i64));
    }
    let val = i32::try_from(value).map_err(|_| err_index_overflow(0, value))?;
    *last_idx = next;
    path.indices[next] = val;
    path.len = (next + 1) as u8;
    Ok(())
}

#[inline(always)]
fn push_i32(path: &mut FieldPath, last_idx: &mut usize, value: i32) -> Result<(), FieldPathError> {
    let next = *last_idx + 1;
    if next >= MAX_FIELD_PATH_DEPTH {
        return Err(err_depth((next + 1) as i64));
    }
    *last_idx = next;
    path.indices[next] = value;
    path.len = (next + 1) as u8;
    Ok(())
}

#[inline(always)]
fn pop_to_root(path: &mut FieldPath, last_idx: &mut usize) {
    if *last_idx > 0 {
        let root = path.indices[0];
        path.indices = [root, 0, 0, 0, 0, 0, 0];
        *last_idx = 0;
        path.len = 1;
    }
}

#[cold]
#[inline(never)]
fn apply_cold_op(
    op_id: usize,
    reader: &mut BitReader<'_>,
    path: &mut FieldPath,
) -> Result<bool, FieldPathError> {
    OPS[op_id].1.apply(reader, path)
}

pub(super) fn read_field_paths_into(
    reader: &mut BitReader<'_>,
    paths: &mut Vec<FieldPath>,
) -> Result<(), FieldPathError> {
    paths.clear();
    let buf = reader.buf();
    let (mut pos, mut bit_val, mut bit_count) = reader.parts();
    let mut path = FieldPath::initial();
    let mut last_idx: usize = 0;

    macro_rules! sync {
        () => {
            reader.set_parts(pos, bit_val, bit_count);
        };
    }

    macro_rules! reload {
        () => {{
            let (p, v, c) = reader.parts();
            pos = p;
            bit_val = v;
            bit_count = c;
        }};
    }

    macro_rules! refill {
        () => {{
            let byte_pos = pos - ((bit_count as usize + 7) >> 3);
            if let Some(chunk) = buf.get(byte_pos..byte_pos + 8) {
                let mut word = [0u8; 8];
                word.copy_from_slice(chunk);
                let shift = bit_count.wrapping_neg() & 7;
                bit_val = u64::from_le_bytes(word) >> shift;
                bit_count = 64 - shift;
                pos = byte_pos + 8;
            } else {
                sync!();
                reader.fill_tail();
                reload!();
            }
        }};
    }

    macro_rules! read_fp_u32 {
        () => {{
            if bit_count >= 13 && (bit_val & 0x7) != 0 {
                let v = bit_val;
                let (val, consumed) = match v.trailing_zeros() {
                    0 => (((v >> 1) as u32) & 0x3, 3),
                    1 => (((v >> 2) as u32) & 0xF, 6),
                    _ => (((v >> 3) as u32) & 0x3FF, 13),
                };
                bit_val = v >> consumed;
                bit_count -= consumed;
                val
            } else {
                sync!();
                match reader.read_ubit_var_fp() {
                    Ok(v) => {
                        reload!();
                        v
                    }
                    Err(e) => return Err(e.into()),
                }
            }
        }};
    }

    macro_rules! read_small_bits {
        ($n:expr) => {{
            if bit_count >= $n {
                let val = (bit_val & ((1u64 << $n) - 1)) as u32;
                bit_val >>= $n;
                bit_count -= $n;
                val
            } else {
                sync!();
                match reader.read_bits_known($n) {
                    Ok(v) => {
                        reload!();
                        v
                    }
                    Err(e) => return Err(e.into()),
                }
            }
        }};
    }

    macro_rules! try_sync {
        ($expr:expr) => {
            match $expr {
                Ok(v) => v,
                Err(e) => {
                    sync!();
                    return Err(e);
                }
            }
        };
    }

    loop {
        if bit_count < 24 {
            refill!();
        }
        let op = if bit_count >= PREFIX_BITS {
            let (next, consumed) = PREFIXES[(bit_val as usize) & PREFIX_MASK];
            bit_val >>= consumed;
            bit_count -= u32::from(consumed);
            let node = usize::from(next);
            if node < OPS.len() {
                node
            } else {
                sync!();
                let node = read_op_tail(reader, node)?;
                reload!();
                node
            }
        } else {
            sync!();
            let node = read_op_near_eof(reader)?;
            reload!();
            node
        };

        match op {
            39 => {
                sync!();
                return Ok(());
            }
            0 => try_sync!(inc_last(&mut path, last_idx, 1)),
            1 => try_sync!(inc_last(&mut path, last_idx, 2)),
            2 => try_sync!(inc_last(&mut path, last_idx, 3)),
            3 => try_sync!(inc_last(&mut path, last_idx, 4)),
            4 => {
                let delta = i64::from(read_fp_u32!()) + 5;
                try_sync!(inc_last_i64(&mut path, last_idx, delta));
            }
            5 => try_sync!(push_i32(&mut path, &mut last_idx, 0)),
            7 => {
                try_sync!(inc_last(&mut path, last_idx, 1));
                try_sync!(push_i32(&mut path, &mut last_idx, 0));
            }
            8 => {
                try_sync!(inc_last(&mut path, last_idx, 1));
                let value = i64::from(read_fp_u32!());
                try_sync!(push_i64(&mut path, &mut last_idx, value));
            }
            9 => {
                let delta = i64::from(read_fp_u32!());
                try_sync!(inc_last_i64(&mut path, last_idx, delta));
                try_sync!(push_i32(&mut path, &mut last_idx, 0));
            }
            11 => {
                if bit_count >= 6 {
                    let w = bit_val;
                    bit_val >>= 3;
                    bit_count -= 3;
                    try_sync!(inc_last(&mut path, last_idx, (w & 7) as i32 + 2));
                    bit_val >>= 3;
                    bit_count -= 3;
                    try_sync!(push_i32(
                        &mut path,
                        &mut last_idx,
                        ((w >> 3) & 7) as i32 + 1
                    ));
                } else {
                    let delta = read_small_bits!(3) as i32 + 2;
                    try_sync!(inc_last(&mut path, last_idx, delta));
                    let value = read_small_bits!(3) as i32 + 1;
                    try_sync!(push_i32(&mut path, &mut last_idx, value));
                }
            }
            12 => {
                if bit_count >= 8 {
                    let w = bit_val;
                    bit_val >>= 4;
                    bit_count -= 4;
                    try_sync!(inc_last(&mut path, last_idx, (w & 0xF) as i32 + 2));
                    bit_val >>= 4;
                    bit_count -= 4;
                    try_sync!(push_i32(
                        &mut path,
                        &mut last_idx,
                        ((w >> 4) & 0xF) as i32 + 1
                    ));
                } else {
                    let delta = read_small_bits!(4) as i32 + 2;
                    try_sync!(inc_last(&mut path, last_idx, delta));
                    let value = read_small_bits!(4) as i32 + 1;
                    try_sync!(push_i32(&mut path, &mut last_idx, value));
                }
            }
            29 => {
                pop_to_root(&mut path, &mut last_idx);
                try_sync!(inc_last(&mut path, 0, 1));
            }
            30 => {
                pop_to_root(&mut path, &mut last_idx);
                let delta = i64::from(read_fp_u32!()) + 1;
                try_sync!(inc_last_i64(&mut path, 0, delta));
            }
            32 => {
                pop_to_root(&mut path, &mut last_idx);
                let delta = read_small_bits!(6) as i32 + 1;
                try_sync!(inc_last(&mut path, 0, delta));
            }
            37 => {
                if last_idx == 0 {
                    sync!();
                    return Err(err_depth(0));
                }
                try_sync!(inc_last(&mut path, last_idx - 1, 1));
            }
            op => {
                sync!();
                if !apply_cold_op(op, reader, &mut path)? {
                    return Ok(());
                }
                reload!();
                last_idx = usize::from(path.len)
                    .saturating_sub(1)
                    .min(MAX_FIELD_PATH_DEPTH - 1);
            }
        }
        if paths.len() == MAX_UPDATED_FIELDS {
            sync!();
            return Err(err_too_many_paths());
        }
        paths.push(path);
    }
}

#[derive(Clone, Copy)]
enum Operand {
    Constant(i64),
    Path(i64),
    UBitVar(i64),
    Packed(u32, i64),
    Signed(i64),
}

impl Operand {
    fn read(self, reader: &mut BitReader<'_>) -> Result<i64, BinaryError> {
        Ok(match self {
            Self::Constant(value) => value,
            Self::Path(add) => i64::from(reader.read_ubit_var_fp()?) + add,
            Self::UBitVar(add) => i64::from(reader.read_ubit_var()?) + add,
            Self::Packed(bits, add) => i64::from(reader.read_bits(bits)?) + add,
            Self::Signed(add) => i64::from(reader.read_varint32()?) + add,
        })
    }
}

#[derive(Clone, Copy)]
enum ChildOperand {
    Assign(Operand),
    Relative(Operand),
}

#[derive(Clone, Copy)]
enum PopDepth {
    One,
    Root,
    Encoded,
}

#[derive(Clone, Copy)]
enum Op {
    Add(Operand),
    Push(Operand, u32, ChildOperand),
    PushN,
    PatchAndPush,
    Pop(PopDepth, Operand),
    PopAndPatch,
    Patch(Operand),
    PenultimatePlusOne,
    Finish,
}

impl Op {
    fn apply(
        self,
        reader: &mut BitReader<'_>,
        path: &mut FieldPath,
    ) -> Result<bool, FieldPathError> {
        match self {
            Self::Add(operand) => path.increment(operand.read(reader)?)?,
            Self::Push(left, count, right) => {
                path.increment(left.read(reader)?)?;
                path.push(reader, count, right)?;
            }
            Self::PushN => {
                let count = reader.read_ubit_var()?;
                path.increment(i64::from(reader.read_ubit_var()?))?;
                path.push(reader, count, Relative(FP))?;
            }
            Self::PatchAndPush => {
                path.patch(reader, Operand::Signed(1))?;
                let count = reader.read_ubit_var()?;
                path.push(reader, count, Assign(FP))?;
            }
            Self::Pop(depth, operand) => {
                let count = match depth {
                    PopDepth::One => 1,
                    PopDepth::Root => u32::from(path.len) - 1,
                    PopDepth::Encoded => reader.read_ubit_var_fp()?,
                };
                path.pop(count)?;
                path.increment(operand.read(reader)?)?;
            }
            Self::PopAndPatch => {
                path.pop(reader.read_ubit_var_fp()?)?;
                path.patch(reader, Operand::Signed(0))?;
            }
            Self::Patch(operand) => path.patch(reader, operand)?,
            Self::PenultimatePlusOne => {
                let penultimate = check_depth(i64::from(path.len) - 1)? - 1;
                path.increment_at(penultimate, 1)?;
            }
            Self::Finish => return Ok(false),
        }
        Ok(true)
    }
}

use ChildOperand::{Assign, Relative};
use Op::{Add, Finish, Patch, PatchAndPush, PenultimatePlusOne, Pop, PopAndPatch, Push, PushN};
use Operand::{Constant, Packed, Path, Signed, UBitVar};
use PopDepth::{Encoded, One, Root};

const ZERO: Operand = Constant(0);
const ONE: Operand = Constant(1);
const FP: Operand = Path(0);
const PACK5: Operand = Packed(5, 0);

// Valve's operation IDs, weights and operand formats, in pinned Manta's order.
// The position is a wire symbol and also breaks equal-weight Huffman ties.
const OPS: [(u32, Op); 40] = [
    (36271, Add(ONE)),
    (10334, Add(Constant(2))),
    (1375, Add(Constant(3))),
    (646, Add(Constant(4))),
    (4128, Add(Path(5))),
    (35, Push(ZERO, 1, Assign(ZERO))),
    (3, Push(ZERO, 1, Assign(FP))),
    (521, Push(ONE, 1, Assign(ZERO))),
    (2942, Push(ONE, 1, Assign(FP))),
    (560, Push(FP, 1, Assign(ZERO))),
    (471, Push(Path(2), 1, Assign(Path(1)))),
    (10530, Push(Packed(3, 2), 1, Assign(Packed(3, 1)))),
    (251, Push(Packed(4, 2), 1, Assign(Packed(4, 1)))),
    (0, Push(ZERO, 2, Relative(FP))),
    (0, Push(ZERO, 2, Assign(PACK5))),
    (0, Push(ZERO, 3, Relative(FP))),
    (0, Push(ZERO, 3, Assign(PACK5))),
    (0, Push(ONE, 2, Relative(FP))),
    (0, Push(ONE, 2, Relative(PACK5))),
    (0, Push(ONE, 3, Relative(FP))),
    (0, Push(ONE, 3, Relative(PACK5))),
    (0, Push(UBitVar(2), 2, Relative(FP))),
    (0, Push(UBitVar(2), 2, Relative(PACK5))),
    (0, Push(UBitVar(2), 3, Relative(FP))),
    (0, Push(UBitVar(2), 3, Relative(PACK5))),
    (0, PushN),
    (310, PatchAndPush),
    (2, Pop(One, ONE)),
    (0, Pop(One, Path(1))),
    (1837, Pop(Root, ONE)),
    (149, Pop(Root, Path(1))),
    (300, Pop(Root, Packed(3, 1))),
    (634, Pop(Root, Packed(6, 1))),
    (0, Pop(Encoded, ONE)),
    (0, Pop(Encoded, Signed(0))),
    (1, PopAndPatch),
    (76, Patch(Signed(0))),
    (271, PenultimatePlusOne),
    (99, Patch(Packed(4, -7))),
    (25474, Finish),
];

const NODES: usize = OPS.len() * 2 - 1;
const ROOT_NODE: usize = NODES - 1;
const PREFIX_BITS: u32 = 10;
const PREFIX_MASK: usize = (1 << PREFIX_BITS) - 1;

const TREE: [[u8; 2]; NODES] = build_tree();
const PREFIXES: [(u8, u8); 1 << PREFIX_BITS] = build_prefixes();

const fn take_lightest(weights: &mut [u32; NODES], end: usize) -> (usize, u32) {
    let mut best = end;
    let mut node = 0;
    while node < end {
        if weights[node] != 0 && (best == end || weights[node] <= weights[best]) {
            best = node;
        }
        node += 1;
    }
    let weight = weights[best];
    weights[best] = 0;
    (best, weight)
}

const fn build_tree() -> [[u8; 2]; NODES] {
    let mut weights = [0; NODES];
    let mut children = [[0; 2]; NODES];
    let mut node = 0;
    while node < OPS.len() {
        let (weight, _) = OPS[node];
        weights[node] = if weight == 0 { 1 } else { weight };
        node += 1;
    }
    while node < NODES {
        let (left, left_weight) = take_lightest(&mut weights, node);
        let (right, right_weight) = take_lightest(&mut weights, node);
        children[node] = [left as u8, right as u8];
        weights[node] = left_weight + right_weight;
        node += 1;
    }
    children
}

const fn build_prefixes() -> [(u8, u8); 1 << PREFIX_BITS] {
    let mut table = [(0, 0); 1 << PREFIX_BITS];
    let mut prefix = 0;
    while prefix < table.len() {
        let mut node = ROOT_NODE;
        let mut consumed = 0;
        while node >= OPS.len() && consumed < PREFIX_BITS {
            node = TREE[node][(prefix >> consumed) & 1] as usize;
            consumed += 1;
        }
        table[prefix] = (node as u8, consumed as u8);
        prefix += 1;
    }
    table
}

#[cold]
#[inline(never)]
fn read_op_tail(reader: &mut BitReader<'_>, mut node: usize) -> Result<usize, BinaryError> {
    while node >= OPS.len() {
        node = usize::from(TREE[node][usize::from(reader.read_boolean()?)]);
    }
    Ok(node)
}

#[cold]
#[inline(never)]
fn read_op_near_eof(reader: &mut BitReader<'_>) -> Result<usize, BinaryError> {
    let mut node = ROOT_NODE;
    while node >= OPS.len() {
        node = usize::from(TREE[node][usize::from(reader.read_boolean()?)]);
    }
    Ok(node)
}

#[cfg(test)]
mod tests {
    use super::{FieldPathError, MAX_UPDATED_FIELDS, read_field_paths};
    use crate::binary::BitReader;

    #[test]
    fn finish_leaves_following_bits() {
        let mut reader = BitReader::new(&[0b0010_1000]);
        let paths = read_field_paths(&mut reader).unwrap();
        let paths: Vec<_> = paths.iter().map(|path| path.indices()).collect();
        assert_eq!(paths, [&[0], &[1], &[2]]);
        assert_eq!(reader.bit_pos(), 5);
        assert!(reader.read_boolean().unwrap());
    }

    #[test]
    fn bounds_unterminated_sequences() {
        let data = vec![0; (MAX_UPDATED_FIELDS + 1) / 8];
        let mut reader = BitReader::new(&data);
        assert_eq!(
            read_field_paths(&mut reader),
            Err(FieldPathError::TooManyPaths)
        );
    }

    #[test]
    fn eq_and_hash_match_active_components() {
        use std::collections::HashSet;

        let a = super::FieldPath::try_from(&[1, 2][..]).unwrap();
        let b = super::FieldPath::try_from(&[1, 2][..]).unwrap();
        let c = super::FieldPath::try_from(&[1, 3][..]).unwrap();
        let d = super::FieldPath::try_from(&[1][..]).unwrap();
        let e = super::FieldPath::try_from(&[][..]).unwrap();

        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_ne!(a, d);
        assert_ne!(a, e);

        let set: HashSet<_> = [a, b, c, d, e].into_iter().collect();
        assert_eq!(set.len(), 4);
        assert!(set.contains(&b));
    }

    #[test]
    fn decodes_hot_and_cold_huffman_ops_across_buffer_boundaries() {
        use super::{OPS, ROOT_NODE, TREE};

        fn encode_op(op_id: usize) -> Vec<u8> {
            fn find_code(node: usize, target: usize, bits: &mut Vec<u8>) -> bool {
                if node < OPS.len() {
                    return node == target;
                }
                bits.push(0);
                if find_code(TREE[node][0] as usize, target, bits) {
                    return true;
                }
                bits.pop();
                bits.push(1);
                if find_code(TREE[node][1] as usize, target, bits) {
                    return true;
                }
                bits.pop();
                false
            }
            let mut bits = Vec::new();
            assert!(find_code(ROOT_NODE, op_id, &mut bits));
            bits
        }

        fn pack_bits(bits: &[u8]) -> Vec<u8> {
            let mut out = vec![0u8; bits.len().div_ceil(8)];
            for (i, &b) in bits.iter().enumerate() {
                out[i / 8] |= (b & 1) << (i % 8);
            }
            out
        }

        // Test every zero-operand and simple-operand op in both a long buffer (prefix fast path)
        // and a minimal-length buffer (near-EOF slow path).
        let mut bits = Vec::new();
        // op 0: +1 -> [0]
        bits.extend(encode_op(0));
        // op 1: +2 -> [2]
        bits.extend(encode_op(1));
        // op 2: +3 -> [5]
        bits.extend(encode_op(2));
        // op 3: +4 -> [9]
        bits.extend(encode_op(3));
        // op 11: Push(Packed(3,2), 1, Assign(Packed(3,1))) -> delta 2 (000), child 1 (000) -> [11, 1]
        bits.extend(encode_op(11));
        bits.extend([0, 0, 0, 0, 0, 0]);
        // op 8: Push(ONE, 1, Assign(FP)) -> +1 -> [11, 2], FP=0 (1, 00) -> [11, 2, 0]
        bits.extend(encode_op(8));
        bits.extend([1, 0, 0]);
        // op 37: PenultimatePlusOne (9-bit op) -> [11, 3, 0]
        bits.extend(encode_op(37));
        // op 29: Pop(Root, ONE) -> [12]
        bits.extend(encode_op(29));
        // op 4: PlusN -> FP=0 (1, 00) -> +5 -> [17]
        bits.extend(encode_op(4));
        bits.extend([1, 0, 0]);
        // op 5: cold 12-bit op Push(ZERO, 1, Assign(ZERO)) -> [17, 0]
        bits.extend(encode_op(5));
        // op 27: cold 15-bit op Pop(One, ONE) -> [18]
        bits.extend(encode_op(27));
        // op 39: Finish
        bits.extend(encode_op(39));

        let packed_short = pack_bits(&bits);
        let mut packed_long = packed_short.clone();
        packed_long.extend([0u8; 16]);

        let p_short = read_field_paths(&mut BitReader::new(&packed_short)).unwrap();
        let p_long = read_field_paths(&mut BitReader::new(&packed_long)).unwrap();
        assert_eq!(p_short, p_long);
        let got: Vec<&[i32]> = p_short.iter().map(|p| p.indices()).collect();
        assert_eq!(
            got,
            vec![
                &[0][..],
                &[2][..],
                &[5][..],
                &[9][..],
                &[11, 1][..],
                &[11, 2, 0][..],
                &[11, 3, 0][..],
                &[12][..],
                &[17][..],
                &[17, 0][..],
                &[18][..],
            ]
        );
    }

    #[test]
    fn inlined_ops_match_reference_interpreter_and_errors() {
        use super::{FieldPath, OPS, ROOT_NODE, TREE, read_op_near_eof};

        fn encode_op(op_id: usize) -> Vec<u8> {
            fn find(node: usize, target: usize, bits: &mut Vec<u8>) -> bool {
                if node < OPS.len() {
                    return node == target;
                }
                bits.push(0);
                if find(TREE[node][0] as usize, target, bits) {
                    return true;
                }
                bits.pop();
                bits.push(1);
                if find(TREE[node][1] as usize, target, bits) {
                    return true;
                }
                bits.pop();
                false
            }
            let mut bits = Vec::new();
            assert!(find(ROOT_NODE, op_id, &mut bits));
            bits
        }

        fn push_bits(bits: &mut Vec<u8>, val: u32, width: u32) {
            for i in 0..width {
                bits.push(((val >> i) & 1) as u8);
            }
        }

        fn push_fp(bits: &mut Vec<u8>, tier: u8, val: u32) {
            match tier {
                0 => {
                    bits.push(1);
                    push_bits(bits, val, 2);
                }
                1 => {
                    bits.extend([0, 1]);
                    push_bits(bits, val, 4);
                }
                2 => {
                    bits.extend([0, 0, 1]);
                    push_bits(bits, val, 10);
                }
                3 => {
                    bits.extend([0, 0, 0, 1]);
                    push_bits(bits, val, 17);
                }
                _ => {
                    bits.extend([0, 0, 0, 0]);
                    push_bits(bits, val, 31);
                }
            }
        }

        fn pack(bits: &[u8]) -> Vec<u8> {
            let mut out = vec![0u8; bits.len().div_ceil(8)];
            for (i, &b) in bits.iter().enumerate() {
                out[i / 8] |= (b & 1) << (i % 8);
            }
            out
        }

        fn ref_decode(buf: &[u8]) -> Result<Vec<FieldPath>, FieldPathError> {
            let mut r = BitReader::new(buf);
            let mut path = FieldPath::initial();
            let mut out = Vec::new();
            loop {
                let op = read_op_near_eof(&mut r)?;
                if !OPS[op].1.apply(&mut r, &mut path)? {
                    return Ok(out);
                }
                out.push(path);
            }
        }

        // Exercise the 7 newly inlined ops (5, 7, 9, 12, 30, 32, 37) plus cold (10, 31) and wide-FP ops.
        let mut bits = Vec::new();
        // op 0 -> [0]
        bits.extend(encode_op(0));
        // op 5: Push(0, Assign(0)) -> [0, 0]
        bits.extend(encode_op(5));
        // op 7: Push(1, Assign(0)) -> [0, 1, 0]
        bits.extend(encode_op(7));
        // op 9: Push(FP=3, Assign(0)) -> [0, 1, 3, 0]
        bits.extend(encode_op(9));
        push_fp(&mut bits, 0, 3);
        // op 10: Push(FP+2 (val=4), Assign(FP+1 (val=5))) -> [0, 1, 3, 6, 6]
        bits.extend(encode_op(10));
        push_fp(&mut bits, 1, 4);
        push_fp(&mut bits, 2, 5);
        // op 12: Push(Pack4+2, Assign(Pack4+1)) -> [0, 1, 3, 6, 11, 4]
        bits.extend(encode_op(12));
        push_bits(&mut bits, 3, 4);
        push_bits(&mut bits, 3, 4);
        // op 37: PenultimatePlusOne -> [0, 1, 3, 6, 12, 4]
        bits.extend(encode_op(37));
        // op 30: Pop(Root, FP+1 (val=7)) -> [8]
        bits.extend(encode_op(30));
        push_fp(&mut bits, 1, 7);
        // op 31: Pop(Root, Pack3+1 (val=2)) -> [11]
        bits.extend(encode_op(31));
        push_bits(&mut bits, 2, 3);
        // op 32: Pop(Root, Pack6+1 (val=9)) -> [21]
        bits.extend(encode_op(32));
        push_bits(&mut bits, 9, 6);
        // op 4 with wide 21-bit FP -> [21 + 5 + 2000]
        bits.extend(encode_op(4));
        push_fp(&mut bits, 3, 2000);
        // op 39: Finish
        bits.extend(encode_op(39));

        let short_buf = pack(&bits);
        let mut long_buf = short_buf.clone();
        long_buf.extend([0u8; 16]);

        let expected = ref_decode(&short_buf).unwrap();
        assert_eq!(
            read_field_paths(&mut BitReader::new(&short_buf)).unwrap(),
            expected
        );
        assert_eq!(
            read_field_paths(&mut BitReader::new(&long_buf)).unwrap(),
            expected
        );

        // Error parity: PenultimatePlusOne at depth 1 fails with Depth(0).
        let mut err_depth_bits = encode_op(37);
        err_depth_bits.extend([0u8; 64]);
        assert_eq!(
            read_field_paths(&mut BitReader::new(&pack(&err_depth_bits))),
            Err(FieldPathError::Depth(0))
        );

        // Error parity: pushing beyond MAX_FIELD_PATH_DEPTH (7) fails with Depth(8).
        let mut too_deep = Vec::new();
        for _ in 0..7 {
            too_deep.extend(encode_op(5));
        }
        too_deep.extend([0u8; 64]);
        assert_eq!(
            read_field_paths(&mut BitReader::new(&pack(&too_deep))),
            Err(FieldPathError::Depth(8))
        );
    }
}
