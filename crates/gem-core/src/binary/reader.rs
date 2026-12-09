//! Stateful LSB-first bit reader for Source 2 replay payloads.
//!
//! Reference: `dotabuff/manta` `reader.go` (pinned revision in `CLAUDE.md`) and
//! `skadistats/clarity` `BitStream.java`.

use super::BinaryError;

/// Integer bit width for Source network coordinate encoding.
pub const COORD_INTEGER_BITS: u32 = 14;
/// Fractional bit width for Source network coordinate encoding (1/32 precision).
pub const COORD_FRACTIONAL_BITS: u32 = 5;
/// Magnitude bit width for compressed normalized floats.
pub const NORMAL_FRACTIONAL_BITS: u32 = 11;

#[cold]
#[inline(never)]
fn err_insufficient_bits(n: u32, pos: usize, size: usize) -> BinaryError {
    BinaryError::BufferRead(format!(
        "insufficient buffer: need {n} bits at pos {pos}, size {size}"
    ))
}

#[cold]
#[inline(never)]
fn err_insufficient_bytes(n: usize, pos: String, size: usize) -> BinaryError {
    BinaryError::BufferRead(format!(
        "insufficient buffer: need {n} bytes at pos {pos}, size {size}"
    ))
}

#[cold]
#[inline(never)]
fn err_invalid_width(n: u32) -> BinaryError {
    BinaryError::InvalidBitWidth(n)
}

#[cold]
#[inline(never)]
fn err_varint64_overflow() -> BinaryError {
    BinaryError::VarintOverflow("varuint64 overflows uint64".to_string())
}

/// Stateful reader for Source 2's LSB-first bitstreams and network primitives.
#[derive(Debug, Clone)]
pub struct BitReader<'a> {
    buf: &'a [u8],
    pos: usize,
    bit_val: u64,
    bit_count: u32,
}

impl<'a> BitReader<'a> {
    /// Creates a new `BitReader` positioned at the start of `buf`.
    #[must_use]
    pub const fn new(buf: &'a [u8]) -> Self {
        Self {
            buf,
            pos: 0,
            bit_val: 0,
            bit_count: 0,
        }
    }

    /// Reconstructs a `BitReader` from raw internal cursor state.
    #[must_use]
    pub const fn from_parts(buf: &'a [u8], pos: usize, bit_val: u64, bit_count: u32) -> Self {
        Self {
            buf,
            pos,
            bit_val,
            bit_count,
        }
    }

    /// Returns the raw internal cursor state `(pos, bit_val, bit_count)`.
    #[must_use]
    pub const fn parts(&self) -> (usize, u64, u32) {
        (self.pos, self.bit_val, self.bit_count)
    }

    #[inline(always)]
    pub(crate) const fn buf(&self) -> &'a [u8] {
        self.buf
    }

    #[inline(always)]
    pub(crate) fn set_parts(&mut self, pos: usize, bit_val: u64, bit_count: u32) {
        self.pos = pos;
        self.bit_val = bit_val;
        self.bit_count = bit_count;
    }

    #[inline(always)]
    pub(crate) const fn is_byte_aligned(&self) -> bool {
        (self.bit_count & 7) == 0
    }

    #[inline]
    pub(crate) fn read_aligned_range(&mut self, n: usize) -> Result<(usize, usize), BinaryError> {
        debug_assert!(self.is_byte_aligned());
        if self.bit_count != 0 {
            self.realign();
        }
        let end = self
            .pos
            .checked_add(n)
            .filter(|&e| e <= self.buf.len())
            .ok_or_else(|| {
                BinaryError::BufferRead(format!(
                    "insufficient buffer: need {n} bytes at pos {}, size {}",
                    self.pos,
                    self.buf.len()
                ))
            })?;
        let start = self.pos;
        self.pos = end;
        Ok((start, end))
    }

    /// Returns the total length of the backing buffer in bytes.
    #[must_use]
    pub const fn size(&self) -> usize {
        self.buf.len()
    }

    #[inline(always)]
    pub(crate) fn refill_fast(&mut self) {
        let byte_pos = self.pos - ((self.bit_count as usize + 7) >> 3);
        if let Some(chunk) = self.buf.get(byte_pos..byte_pos + 8) {
            let mut word = [0u8; 8];
            word.copy_from_slice(chunk);
            let shift = self.bit_count.wrapping_neg() & 7;
            self.bit_val = u64::from_le_bytes(word) >> shift;
            self.bit_count = 64 - shift;
            self.pos = byte_pos + 8;
        } else {
            self.fill_tail();
        }
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn fill_tail(&mut self) {
        while self.bit_count <= 56 && self.pos < self.buf.len() {
            self.bit_val |= u64::from(self.buf[self.pos]) << self.bit_count;
            self.pos += 1;
            self.bit_count += 8;
        }
    }

    fn realign(&mut self) {
        self.pos -= (self.bit_count >> 3) as usize;
        self.bit_val = 0;
        self.bit_count = 0;
    }

    #[inline]
    pub(crate) fn read_bits_known(&mut self, n: u32) -> Result<u32, BinaryError> {
        debug_assert!(n <= 32);
        if n > self.bit_count {
            self.refill_fast();
            if n > self.bit_count {
                return Err(err_insufficient_bits(n, self.pos, self.buf.len()));
            }
        }
        let x = (self.bit_val & ((1u64 << n) - 1)) as u32;
        self.bit_val >>= n;
        self.bit_count -= n;
        Ok(x)
    }

    /// Reads `n` (`0..=32`) bits in LSB-first order.
    #[inline]
    pub fn read_bits(&mut self, n: u32) -> Result<u32, BinaryError> {
        if n > 32 {
            return Err(err_invalid_width(n));
        }
        self.read_bits_known(n)
    }

    /// Reads 1 bit and interprets it as a boolean.
    #[inline]
    pub fn read_boolean(&mut self) -> Result<bool, BinaryError> {
        if self.bit_count == 0 {
            self.refill_fast();
            if self.bit_count == 0 {
                return Err(err_insufficient_bits(1, self.pos, self.buf.len()));
            }
        }
        let bit = (self.bit_val & 1) != 0;
        self.bit_val >>= 1;
        self.bit_count -= 1;
        Ok(bit)
    }

    /// Reads one logical byte from the current bit position.
    #[inline]
    pub fn read_byte(&mut self) -> Result<u8, BinaryError> {
        if self.bit_count < 8 {
            self.refill_fast();
            if self.bit_count < 8 {
                return Err(err_insufficient_bits(8, self.pos, self.buf.len()));
            }
        }
        let b = (self.bit_val & 0xFF) as u8;
        self.bit_val >>= 8;
        self.bit_count -= 8;
        Ok(b)
    }

    /// Reads `dst.len()` logical bytes into `dst`.
    pub fn read_bytes_into(&mut self, dst: &mut [u8]) -> Result<(), BinaryError> {
        let n = dst.len();
        if n == 0 {
            return Ok(());
        }

        if self.is_byte_aligned() {
            let (start, end) = self.read_aligned_range(n)?;
            dst.copy_from_slice(&self.buf[start..end]);
            return Ok(());
        }

        let needed_bits = (n as u64).checked_mul(8).ok_or_else(|| {
            BinaryError::BufferRead(format!(
                "insufficient buffer: need {n} bytes at pos {}, size {}",
                self.position(),
                self.buf.len()
            ))
        })?;
        if needed_bits > self.rem_bits() {
            return Err(BinaryError::BufferRead(format!(
                "insufficient buffer: need {n} bytes at pos {}, size {}",
                self.position(),
                self.buf.len()
            )));
        }

        let p = self.bit_pos();
        let shift = (p & 7) as u32;
        let byte_start = (p >> 3) as usize;
        let src = &self.buf[byte_start..];
        let mut i = 0usize;

        while i + 9 <= src.len() && i + 8 <= n {
            let mut word = [0u8; 8];
            word.copy_from_slice(&src[i..i + 8]);
            let w = u64::from_le_bytes(word);
            let out = (w >> shift) | (u64::from(src[i + 8]) << (64 - shift));
            dst[i..i + 8].copy_from_slice(&out.to_le_bytes());
            i += 8;
        }
        while i < n {
            dst[i] = (src[i] >> shift) | (src[i + 1] << (8 - shift));
            i += 1;
        }

        let end = byte_start + n;
        self.bit_val = u64::from(self.buf[end]) >> shift;
        self.bit_count = 8 - shift;
        self.pos = end + 1;
        Ok(())
    }

    /// Reads `n` logical bytes into a newly allocated vector.
    pub fn read_bytes(&mut self, n: usize) -> Result<Vec<u8>, BinaryError> {
        let needed_bits = (n as u64).checked_mul(8);
        if needed_bits.is_none_or(|bits| bits > self.rem_bits()) {
            return Err(BinaryError::BufferRead(format!(
                "read_bytes: unexpected end of buffer reading {n} bytes ({} bits remaining)",
                self.rem_bits()
            )));
        }
        let mut out = vec![0u8; n];
        self.read_bytes_into(&mut out)?;
        Ok(out)
    }

    /// Advances past `n` logical bytes without copying the payload.
    pub fn skip_bytes(&mut self, n: usize) -> Result<(), BinaryError> {
        if n == 0 {
            return Ok(());
        }

        if self.is_byte_aligned() {
            let _ = self.read_aligned_range(n)?;
            return Ok(());
        }

        let needed_bits = (n as u64).checked_mul(8).ok_or_else(|| {
            BinaryError::BufferRead(format!(
                "insufficient buffer: need {n} bytes at pos {}, size {}",
                self.position(),
                self.buf.len()
            ))
        })?;
        if needed_bits > self.rem_bits() {
            return Err(BinaryError::BufferRead(format!(
                "insufficient buffer: need {n} bytes at pos {}, size {}",
                self.position(),
                self.buf.len()
            )));
        }

        let p = self.bit_pos();
        let shift = (p & 7) as u32;
        let end = (p >> 3) as usize + n;
        self.bit_val = u64::from(self.buf[end]) >> shift;
        self.bit_count = 8 - shift;
        self.pos = end + 1;
        Ok(())
    }

    /// Reads `n` bits packed into `n.div_ceil(8)` bytes in stream order.
    pub fn read_bits_as_bytes(&mut self, n: usize) -> Result<Vec<u8>, BinaryError> {
        if n == 0 {
            return Ok(Vec::new());
        }

        let full_bytes = n / 8;
        let remainder = (n % 8) as u32;
        if (n as u64) <= self.rem_bits() {
            let total = n.div_ceil(8);
            let mut out = vec![0u8; total];
            self.read_bytes_into(&mut out[..full_bytes])?;
            if remainder > 0 {
                out[full_bytes] = self.read_bits(remainder)? as u8;
            }
            return Ok(out);
        }

        let mut rem = n;
        while rem >= 8 {
            let _ = self.read_byte()?;
            rem -= 8;
        }
        if rem > 0 {
            let _ = self.read_bits(rem as u32)?;
        }
        unreachable!("insufficient bits should fail before draining all chunks")
    }

    /// Reads a little-endian unsigned 32-bit integer.
    #[inline]
    pub fn read_le_uint32(&mut self) -> Result<u32, BinaryError> {
        self.read_bits_known(32)
    }

    /// Reads a little-endian unsigned 64-bit integer.
    #[inline]
    pub fn read_le_uint64(&mut self) -> Result<u64, BinaryError> {
        if self.rem_bits() < 64 {
            return Err(err_insufficient_bytes(8, self.position(), self.buf.len()));
        }
        let lo = u64::from(self.read_bits_known(32)?);
        let hi = u64::from(self.read_bits_known(32)?);
        Ok(lo | (hi << 32))
    }

    /// Reads an unsigned 32-bit protobuf-style varint with Valve's 5-byte / 32-bit wrap semantics.
    #[inline]
    pub fn read_varuint32(&mut self) -> Result<u32, BinaryError> {
        if self.bit_count < 8 {
            self.refill_fast();
            if self.bit_count < 8 {
                return Err(err_insufficient_bits(8, self.pos, self.buf.len()));
            }
        }
        let v = self.bit_val;
        let b0 = (v & 0xFF) as u32;
        if b0 < 0x80 {
            self.bit_val = v >> 8;
            self.bit_count -= 8;
            return Ok(b0);
        }
        self.read_varuint32_multi()
    }

    #[inline(never)]
    fn read_varuint32_multi(&mut self) -> Result<u32, BinaryError> {
        if self.bit_count < 40 {
            self.refill_fast();
            if self.bit_count < 40 {
                return self.read_varuint32_slow();
            }
        }
        let v = self.bit_val;
        let mut x = (v as u32) & 0x7F;
        let b1 = ((v >> 8) & 0xFF) as u32;
        x |= (b1 & 0x7F) << 7;
        if b1 < 0x80 {
            self.bit_val = v >> 16;
            self.bit_count -= 16;
            return Ok(x);
        }
        let b2 = ((v >> 16) & 0xFF) as u32;
        x |= (b2 & 0x7F) << 14;
        if b2 < 0x80 {
            self.bit_val = v >> 24;
            self.bit_count -= 24;
            return Ok(x);
        }
        let b3 = ((v >> 24) & 0xFF) as u32;
        x |= (b3 & 0x7F) << 21;
        if b3 < 0x80 {
            self.bit_val = v >> 32;
            self.bit_count -= 32;
            return Ok(x);
        }
        let b4 = ((v >> 32) & 0xFF) as u32;
        x |= (b4 & 0x7F).wrapping_shl(28);
        self.bit_val = v >> 40;
        self.bit_count -= 40;
        Ok(x)
    }

    #[cold]
    #[inline(never)]
    fn read_varuint32_slow(&mut self) -> Result<u32, BinaryError> {
        let mut x: u32 = 0;
        let mut s: u32 = 0;
        loop {
            let b = u32::from(self.read_byte()?);
            x |= (b & 0x7F).wrapping_shl(s);
            s += 7;
            if (b & 0x80) == 0 || s == 35 {
                return Ok(x);
            }
        }
    }

    /// Reads a signed 32-bit zigzag-encoded varint.
    #[inline]
    pub fn read_varint32(&mut self) -> Result<i32, BinaryError> {
        let ux = self.read_varuint32()?;
        Ok(((ux >> 1) as i32) ^ -((ux & 1) as i32))
    }

    /// Reads an unsigned 64-bit protobuf-style varint.
    pub fn read_varuint64(&mut self) -> Result<u64, BinaryError> {
        let mut x: u64 = 0;
        let mut s: u32 = 0;
        for i in 0..10 {
            let b = u64::from(self.read_byte()?);
            if b < 0x80 {
                if i == 9 && b > 1 {
                    return Err(err_varint64_overflow());
                }
                return Ok(x | (b << s));
            }
            x |= (b & 0x7F) << s;
            s += 7;
        }
        Err(err_varint64_overflow())
    }

    /// Reads a signed 64-bit zigzag-encoded varint.
    pub fn read_varint64(&mut self) -> Result<i64, BinaryError> {
        let ux = self.read_varuint64()?;
        let x = (ux >> 1) as i64;
        Ok(if (ux & 1) != 0 { !x } else { x })
    }

    /// Reads Source 2's `UBitVar` unsigned integer encoding.
    #[inline]
    pub fn read_ubit_var(&mut self) -> Result<u32, BinaryError> {
        if self.bit_count < 14 {
            self.refill_fast();
            if self.bit_count < 14 {
                return self.read_ubit_var_slow();
            }
        }
        let v = self.bit_val;
        let ret = (v as u32) & 0x3F;
        let (val, consumed) = match ret & 0x30 {
            0x00 => (ret, 6),
            0x10 => ((ret & 0x0F) | ((((v >> 6) as u32) & 0xF) << 4), 10),
            0x20 => ((ret & 0x0F) | ((((v >> 6) as u32) & 0xFF) << 4), 14),
            _ => return self.read_ubit_var_34(),
        };
        self.bit_val = v >> consumed;
        self.bit_count -= consumed;
        Ok(val)
    }

    #[cold]
    #[inline(never)]
    fn read_ubit_var_34(&mut self) -> Result<u32, BinaryError> {
        if self.bit_count < 34 {
            self.refill_fast();
            if self.bit_count < 34 {
                return self.read_ubit_var_slow();
            }
        }
        let v = self.bit_val;
        let val = ((v as u32) & 0x0F) | ((((v >> 6) as u32) & 0x0FFF_FFFF) << 4);
        self.bit_val = v >> 34;
        self.bit_count -= 34;
        Ok(val)
    }

    #[inline]
    pub(crate) fn read_entity_header(&mut self) -> Result<(u32, u32), BinaryError> {
        if self.bit_count < 16 {
            self.refill_fast();
        }
        if self.bit_count >= 16 {
            let v = self.bit_val;
            let ret = (v as u32) & 0x3F;
            let (offset, off_bits) = match ret & 0x30 {
                0x00 => (ret, 6),
                0x10 => ((ret & 0x0F) | ((((v >> 6) as u32) & 0xF) << 4), 10),
                0x20 => ((ret & 0x0F) | ((((v >> 6) as u32) & 0xFF) << 4), 14),
                _ => return self.read_entity_header_slow(),
            };
            let cmd = ((v >> off_bits) as u32) & 0x3;
            let total = off_bits + 2;
            self.bit_val = v >> total;
            self.bit_count -= total;
            return Ok((offset, cmd));
        }
        self.read_entity_header_slow()
    }

    #[cold]
    #[inline(never)]
    fn read_entity_header_slow(&mut self) -> Result<(u32, u32), BinaryError> {
        let offset = self.read_ubit_var()?;
        let cmd = self.read_bits_known(2)?;
        Ok((offset, cmd))
    }

    #[cold]
    #[inline(never)]
    fn read_ubit_var_slow(&mut self) -> Result<u32, BinaryError> {
        let mut ret = self.read_bits_known(6)?;
        match ret & 0x30 {
            0x10 => ret = (ret & 0x0F) | (self.read_bits_known(4)? << 4),
            0x20 => ret = (ret & 0x0F) | (self.read_bits_known(8)? << 4),
            0x30 => ret = (ret & 0x0F) | (self.read_bits_known(28)? << 4),
            _ => {}
        }
        Ok(ret)
    }

    /// Reads Source 2's field-path variable-width integer encoding.
    #[inline]
    pub fn read_ubit_var_fp(&mut self) -> Result<u32, BinaryError> {
        if self.bit_count < 13 {
            self.refill_fast();
            if self.bit_count < 13 {
                return self.read_ubit_var_fp_slow();
            }
        }
        let v = self.bit_val;
        let (val, consumed) = match v.trailing_zeros() {
            0 => (((v >> 1) as u32) & 0x3, 3),
            1 => (((v >> 2) as u32) & 0xF, 6),
            2 => (((v >> 3) as u32) & 0x3FF, 13),
            _ => return self.read_ubit_var_fp_wide(),
        };
        self.bit_val = v >> consumed;
        self.bit_count -= consumed;
        Ok(val)
    }

    #[cold]
    #[inline(never)]
    fn read_ubit_var_fp_wide(&mut self) -> Result<u32, BinaryError> {
        if self.bit_count < 35 {
            self.refill_fast();
            if self.bit_count < 35 {
                return self.read_ubit_var_fp_slow();
            }
        }
        let v = self.bit_val;
        let (val, consumed) = if v.trailing_zeros() == 3 {
            (((v >> 4) as u32) & 0x1_FFFF, 21)
        } else {
            (((v >> 4) as u32) & 0x7FFF_FFFF, 35)
        };
        self.bit_val = v >> consumed;
        self.bit_count -= consumed;
        Ok(val)
    }

    #[cold]
    #[inline(never)]
    fn read_ubit_var_fp_slow(&mut self) -> Result<u32, BinaryError> {
        if self.read_boolean()? {
            return self.read_bits_known(2);
        }
        if self.read_boolean()? {
            return self.read_bits_known(4);
        }
        if self.read_boolean()? {
            return self.read_bits_known(10);
        }
        if self.read_boolean()? {
            return self.read_bits_known(17);
        }
        self.read_bits_known(31)
    }

    /// Reads a little-endian IEEE 754 single-precision float.
    #[inline]
    pub fn read_float(&mut self) -> Result<f32, BinaryError> {
        Ok(f32::from_bits(self.read_le_uint32()?))
    }

    /// Reads a Source network coordinate.
    pub fn read_coord(&mut self) -> Result<f64, BinaryError> {
        let has_int = self.read_bits(1)? != 0;
        let has_frac = self.read_bits(1)? != 0;
        if !has_int && !has_frac {
            return Ok(0.0);
        }

        let negative = self.read_boolean()?;
        let int_val = if has_int {
            self.read_bits(COORD_INTEGER_BITS)? + 1
        } else {
            0
        };
        let frac_val = if has_frac {
            self.read_bits(COORD_FRACTIONAL_BITS)?
        } else {
            0
        };

        let value = f64::from(int_val)
            + f64::from(frac_val) * (1.0 / f64::from(1u32 << COORD_FRACTIONAL_BITS));
        Ok(if negative { -value } else { value })
    }

    /// Reads an angle encoded in `n` (`0..=32`) bits mapped to `[0, 360)` degrees.
    pub fn read_angle(&mut self, n: u32) -> Result<f64, BinaryError> {
        let bits = self.read_bits(n)?;
        Ok(f64::from(bits) * 360.0 / ((1u64 << n) as f64))
    }

    /// Reads a normalized float in the range `[-1, 1]`.
    pub fn read_normal(&mut self) -> Result<f64, BinaryError> {
        let negative = self.read_boolean()?;
        let magnitude = self.read_bits(NORMAL_FRACTIONAL_BITS)?;
        let value =
            f64::from(magnitude) * (1.0 / (f64::from(1u32 << NORMAL_FRACTIONAL_BITS) - 1.0));
        Ok(if negative { -value } else { value })
    }

    /// Reads a compressed three-component unit normal vector `[x, y, z]`.
    pub fn read_3bit_normal(&mut self) -> Result<[f64; 3], BinaryError> {
        let mut ret = [0.0f64; 3];
        let has_x = self.read_boolean()?;
        let has_y = self.read_boolean()?;
        if has_x {
            ret[0] = self.read_normal()?;
        }
        if has_y {
            ret[1] = self.read_normal()?;
        }
        let neg_z = self.read_boolean()?;
        let prod_sum = ret[0] * ret[0] + ret[1] * ret[1];
        ret[2] = (1.0 - prod_sum).max(0.0).sqrt();
        if neg_z {
            ret[2] = -ret[2];
        }
        Ok(ret)
    }

    /// Reads a null-terminated UTF-8 string (invalid UTF-8 replaced lossily).
    pub fn read_string(&mut self) -> Result<String, BinaryError> {
        let mut buf = Vec::with_capacity(32);
        loop {
            let b = self.read_byte()?;
            if b == 0 {
                break;
            }
            buf.push(b);
        }
        Ok(String::from_utf8_lossy(&buf).into_owned())
    }

    /// Returns the next `n` (`0..=32`) bits without consuming them, failing if `< n` bits remain.
    #[inline]
    pub fn peek_bits(&mut self, n: u32) -> Result<u32, BinaryError> {
        if n > 32 {
            return Err(err_invalid_width(n));
        }
        if n > self.bit_count {
            self.refill_fast();
            if n > self.bit_count {
                return Err(err_insufficient_bits(n, self.pos, self.buf.len()));
            }
        }
        Ok((self.bit_val & ((1u64 << n) - 1)) as u32)
    }

    /// Returns the next `n` (`0..=32`) bits without consuming them, zero-padding past EOF.
    #[inline]
    pub fn peek_bits_padded(&mut self, n: u32) -> Result<u32, BinaryError> {
        if n > 32 {
            return Err(err_invalid_width(n));
        }
        if n > self.bit_count {
            self.refill_fast();
        }
        Ok((self.bit_val & ((1u64 << n) - 1)) as u32)
    }

    /// Discards `n` bits already buffered in the bit cache.
    #[inline]
    pub fn skip_bits(&mut self, n: u32) -> Result<(), BinaryError> {
        if n > self.bit_count {
            return Err(BinaryError::BufferRead(format!(
                "skip_bits: insufficient buffered bits (need {n}, have {})",
                self.bit_count
            )));
        }
        self.bit_val = self.bit_val.checked_shr(n).unwrap_or(0);
        self.bit_count -= n;
        Ok(())
    }

    /// Returns the logical bit offset consumed so far.
    #[inline]
    #[must_use]
    pub const fn bit_pos(&self) -> u64 {
        (self.pos as u64) * 8 - (self.bit_count as u64)
    }

    /// Returns the number of unread logical bits remaining.
    #[inline]
    #[must_use]
    pub const fn rem_bits(&self) -> u64 {
        ((self.buf.len() - self.pos) as u64) * 8 + (self.bit_count as u64)
    }

    /// Returns a human-readable position string matching Python `BitReader.position()`.
    #[must_use]
    pub fn position(&self) -> String {
        let consumed = self.bit_pos();
        let byte_pos = consumed / 8;
        let bit_offset = consumed % 8;
        if bit_offset != 0 {
            format!("{byte_pos}.{bit_offset}")
        } else {
            byte_pos.to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack_varuint32(mut value: u32) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let bits = (value & 0x7F) as u8;
            value >>= 7;
            if value != 0 {
                out.push(bits | 0x80);
            } else {
                out.push(bits);
                break;
            }
        }
        out
    }

    fn reader_from_bits(bits: &str) -> Vec<u8> {
        let clean: Vec<u8> = bits
            .bytes()
            .filter(|b| *b == b'0' || *b == b'1')
            .map(|b| b - b'0')
            .collect();
        let padded_len = clean.len().div_ceil(8) * 8;
        let mut out = Vec::with_capacity(padded_len / 8);
        for chunk in clean.chunks(8) {
            let mut byte = 0u8;
            for (i, &bit) in chunk.iter().enumerate() {
                byte |= bit << i;
            }
            out.push(byte);
        }
        out
    }

    #[test]
    fn bits_and_boolean_basics() {
        let mut r = BitReader::new(&[0xF0, 0x0F]);
        assert_eq!(r.read_bits(4).unwrap(), 0x0);
        assert_eq!(r.read_bits(4).unwrap(), 0xF);
        assert!(r.read_boolean().unwrap());
        assert_eq!(r.read_bits(7).unwrap(), 0x07);
        assert_eq!(r.rem_bits(), 0);
        assert!(matches!(r.read_bits(1), Err(BinaryError::BufferRead(_))));
        assert!(matches!(
            r.read_bits(33),
            Err(BinaryError::InvalidBitWidth(33))
        ));
    }

    #[test]
    fn varint32_matches_valve_for_every_fifth_byte() {
        for prefix in [
            [0x80u8, 0x80, 0x80, 0x80],
            [0xFF, 0xFF, 0xFF, 0xFF],
            [0xFE, 0xFF, 0xFF, 0xFF],
        ] {
            for last in 0u8..=255 {
                let mut data = [0u8; 5];
                data[..4].copy_from_slice(&prefix);
                data[4] = last;

                let mut expected_u = 0u32;
                for (i, &b) in data.iter().enumerate() {
                    expected_u |= u32::from(b & 0x7F).wrapping_shl((7 * i) as u32);
                }
                let expected_i = ((expected_u >> 1) as i32) ^ -((expected_u & 1) as i32);

                assert_eq!(BitReader::new(&data).read_varuint32().unwrap(), expected_u);
                assert_eq!(BitReader::new(&data).read_varint32().unwrap(), expected_i);
            }
        }

        let mut r = BitReader::new(&[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x2A]);
        assert_eq!(r.read_varuint32().unwrap(), u32::MAX);
        assert_eq!(r.read_bits(8).unwrap(), 0x2A);
        assert_eq!(
            BitReader::new(&pack_varuint32(u32::MAX))
                .read_varuint32()
                .unwrap(),
            u32::MAX
        );
    }

    #[test]
    fn varint64_and_overflow() {
        let mut max_buf = [0x80u8; 10];
        max_buf[9] = 0x01;
        assert_eq!(
            BitReader::new(&max_buf).read_varuint64().unwrap(),
            1u64 << 63
        );

        let mut overflow = [0x80u8; 10];
        overflow[9] = 0x02;
        assert!(matches!(
            BitReader::new(&overflow).read_varuint64(),
            Err(BinaryError::VarintOverflow(_))
        ));
        assert!(matches!(
            BitReader::new(&[0x80; 10]).read_varuint64(),
            Err(BinaryError::VarintOverflow(_))
        ));

        assert_eq!(BitReader::new(&[0x0A]).read_varint64().unwrap(), 5);
        assert_eq!(BitReader::new(&[0x01]).read_varint64().unwrap(), -1);
    }

    #[test]
    fn ubit_var_and_fp_branches() {
        let b0 = reader_from_bits("010100");
        assert_eq!(BitReader::new(&b0).read_ubit_var().unwrap(), 10);

        let b1 = reader_from_bits("1000100100");
        assert_eq!(BitReader::new(&b1).read_ubit_var().unwrap(), 1 | (2 << 4));

        let b2 = reader_from_bits("10000111000000");
        assert_eq!(BitReader::new(&b2).read_ubit_var().unwrap(), 1 | (3 << 4));

        let mut s3 = String::from("100011101");
        s3.push_str(&"0".repeat(25));
        let b3 = reader_from_bits(&s3);
        assert_eq!(BitReader::new(&b3).read_ubit_var().unwrap(), 1 | (5 << 4));

        assert_eq!(
            BitReader::new(&reader_from_bits("110"))
                .read_ubit_var_fp()
                .unwrap(),
            1
        );
        assert_eq!(
            BitReader::new(&reader_from_bits("010101"))
                .read_ubit_var_fp()
                .unwrap(),
            10
        );
        assert_eq!(
            BitReader::new(&reader_from_bits("0011000000000"))
                .read_ubit_var_fp()
                .unwrap(),
            1
        );
        assert_eq!(
            BitReader::new(&reader_from_bits(&format!("00011{}", "0".repeat(16))))
                .read_ubit_var_fp()
                .unwrap(),
            1
        );
        assert_eq!(
            BitReader::new(&reader_from_bits(&format!("00001{}", "0".repeat(30))))
                .read_ubit_var_fp()
                .unwrap(),
            1
        );
    }

    #[test]
    fn unaligned_read_bytes_and_skip_bytes_match() {
        let data: Vec<u8> = (0..96).map(|i| ((i * 37 + 11) & 0xFF) as u8).collect();
        for skip_bits in 0..8 {
            for &n in &[0usize, 1, 2, 7, 8, 15, 16, 31, 32, 64, 83] {
                if n * 8 + skip_bits > data.len() * 8 {
                    continue;
                }
                let mut r_read = BitReader::new(&data);
                let mut r_skip = BitReader::new(&data);
                let mut r_slow = BitReader::new(&data);
                if skip_bits > 0 {
                    assert_eq!(
                        r_read.read_bits(skip_bits as u32).unwrap(),
                        r_skip.read_bits(skip_bits as u32).unwrap()
                    );
                    r_slow.read_bits(skip_bits as u32).unwrap();
                }
                let got = r_read.read_bytes(n).unwrap();
                r_skip.skip_bytes(n).unwrap();
                let mut expected = Vec::with_capacity(n);
                for _ in 0..n {
                    expected.push(r_slow.read_bits(8).unwrap() as u8);
                }
                assert_eq!(got, expected);
                assert_eq!(r_read.position(), r_skip.position());
                assert_eq!(r_read.position(), r_slow.position());
                assert_eq!(r_read.rem_bits(), r_skip.rem_bits());
                assert_eq!(r_read.rem_bits(), r_slow.rem_bits());
                if r_read.rem_bits() >= 7 {
                    assert_eq!(r_read.read_bits(7).unwrap(), r_skip.read_bits(7).unwrap());
                    assert_eq!(r_read.read_bits(0).unwrap(), r_slow.read_bits(0).unwrap());
                }
            }
        }
    }

    #[test]
    fn scalar_float_coord_angle_normal_and_string() {
        assert_eq!(
            BitReader::new(&12.5f32.to_le_bytes()).read_float().unwrap(),
            12.5
        );
        assert_eq!(
            BitReader::new(&0xDEAD_BEEFu32.to_le_bytes())
                .read_le_uint32()
                .unwrap(),
            0xDEAD_BEEF
        );
        assert_eq!(
            BitReader::new(&0xCAFE_BABE_DEAD_BEEFu64.to_le_bytes())
                .read_le_uint64()
                .unwrap(),
            0xCAFE_BABE_DEAD_BEEF
        );

        let coord_bits = format!("110{}00001", "0".repeat(14));
        assert!(
            (BitReader::new(&reader_from_bits(&coord_bits))
                .read_coord()
                .unwrap()
                - 1.5)
                .abs()
                < 1e-12
        );
        assert_eq!(BitReader::new(&[0x80]).read_angle(8).unwrap(), 180.0);
        assert_eq!(
            BitReader::new(&reader_from_bits("000"))
                .read_3bit_normal()
                .unwrap(),
            [0.0, 0.0, 1.0]
        );
        assert_eq!(
            BitReader::new(b"hello\x00world").read_string().unwrap(),
            "hello"
        );
    }

    #[test]
    fn peek_skip_and_bits_as_bytes() {
        let mut r = BitReader::new(&[0x01, 0x02, 0x03, 0x04, 0x05]);
        assert_eq!(r.peek_bits(16).unwrap(), 0x0201);
        assert_eq!(r.position(), "0");
        r.skip_bits(8).unwrap();
        assert_eq!(r.position(), "1");
        assert_eq!(r.read_bits_as_bytes(10).unwrap(), vec![0x02, 0x03]);
        assert_eq!(r.position(), "2.2");
        assert!(matches!(r.skip_bits(100), Err(BinaryError::BufferRead(_))));

        let mut tail = BitReader::new(&[0xAB]);
        assert_eq!(tail.peek_bits_padded(16).unwrap(), 0x00AB);
        assert!(matches!(
            tail.peek_bits(16),
            Err(BinaryError::BufferRead(_))
        ));

        assert!(matches!(
            BitReader::new(b"").read_bytes(usize::MAX),
            Err(BinaryError::BufferRead(_))
        ));
        assert!(matches!(
            BitReader::new(b"\x01").read_bits_as_bytes(usize::MAX),
            Err(BinaryError::BufferRead(_))
        ));

        let mut skip64 = BitReader::new(&[1, 2, 3, 4, 5, 6, 7, 8, 9]);
        assert_eq!(skip64.peek_bits(1).unwrap(), 1);
        skip64.skip_bits(64).unwrap();
        assert_eq!(skip64.position(), "8");
        assert_eq!(skip64.read_bits(8).unwrap(), 9);
    }

    #[test]
    fn fast_and_tail_boundaries_match_across_lengths() {
        for len in 0..=16usize {
            let data: Vec<u8> = (0..len).map(|i| ((i * 53 + 7) & 0xFF) as u8).collect();
            for start_bits in [0u32, 1, 5, 7, 8] {
                if u64::from(start_bits) > (len as u64) * 8 {
                    continue;
                }
                let mut r_byte = BitReader::new(&data);
                if start_bits > 0 {
                    r_byte.read_bits(start_bits).unwrap();
                }
                let (p, bv, bc) = r_byte.parts();
                let mut r_bits = BitReader::from_parts(&data, p, bv, bc);
                while r_bits.rem_bits() >= 8 {
                    assert_eq!(
                        r_byte.read_byte().unwrap(),
                        r_bits.read_bits(8).unwrap() as u8
                    );
                }
                assert!(matches!(
                    r_byte.read_byte(),
                    Err(BinaryError::BufferRead(_))
                ));

                let mut r_u32 = BitReader::new(&data);
                if start_bits > 0 {
                    r_u32.read_bits(start_bits).unwrap();
                }
                if r_u32.rem_bits() >= 32 {
                    let expected_u32 = u32::from_le_bytes(
                        r_u32.clone().read_bytes(4).unwrap().try_into().unwrap(),
                    );
                    assert_eq!(r_u32.read_le_uint32().unwrap(), expected_u32);
                } else {
                    assert!(matches!(
                        r_u32.read_le_uint32(),
                        Err(BinaryError::BufferRead(_))
                    ));
                }

                let mut r_u64 = BitReader::new(&data);
                if start_bits > 0 {
                    r_u64.read_bits(start_bits).unwrap();
                }
                let rem_before = r_u64.rem_bits();
                if rem_before >= 64 {
                    let expected_u64 = u64::from_le_bytes(
                        r_u64.clone().read_bytes(8).unwrap().try_into().unwrap(),
                    );
                    assert_eq!(r_u64.read_le_uint64().unwrap(), expected_u64);
                } else {
                    assert!(matches!(
                        r_u64.read_le_uint64(),
                        Err(BinaryError::BufferRead(_))
                    ));
                    assert_eq!(r_u64.rem_bits(), rem_before);
                }
            }
        }

        // Varint, ubit_var, and ubit_var_fp across 1..=8 byte buffers near EOF.
        let mut r_var = BitReader::new(&[0x03, 0x81, 0x02, 0x80, 0x80, 0x80, 0x80, 0x01]);
        assert_eq!(r_var.read_varuint32().unwrap(), 3);
        assert_eq!(r_var.read_varuint32().unwrap(), 1 | (2 << 7));
        assert_eq!(r_var.read_varuint32().unwrap(), 1 << 28);
        assert_eq!(r_var.rem_bits(), 0);

        let mut r_var_tail = BitReader::new(&[0x81, 0x02]);
        assert_eq!(r_var_tail.read_varuint32().unwrap(), 1 | (2 << 7));
        assert_eq!(r_var_tail.rem_bits(), 0);

        let mut r_trunc = BitReader::new(&[0x81]);
        assert!(matches!(
            r_trunc.read_varuint32(),
            Err(BinaryError::BufferRead(_))
        ));

        // Unaligned ubit_var_fp across all 5 tiers inside a >8-byte buffer (fast path)
        // and inside short buffers (slow path).
        let fp_bits = format!(
            "1 110 010101 0011000000000 00011{} 00001{}",
            "0".repeat(16),
            "0".repeat(30)
        );
        let fp_bytes = reader_from_bits(&fp_bits);
        let mut r_fp = BitReader::new(&fp_bytes);
        assert!(r_fp.read_boolean().unwrap()); // unalign to bit 1
        assert_eq!(r_fp.read_ubit_var_fp().unwrap(), 1);
        assert_eq!(r_fp.read_ubit_var_fp().unwrap(), 10);
        assert_eq!(r_fp.read_ubit_var_fp().unwrap(), 1);
        assert_eq!(r_fp.read_ubit_var_fp().unwrap(), 1);
        assert_eq!(r_fp.read_ubit_var_fp().unwrap(), 1);

        let mut r_uv = BitReader::new(&[0x05]);
        assert_eq!(r_uv.read_ubit_var().unwrap(), 5);
        assert_eq!(r_uv.rem_bits(), 2);
    }

    #[test]
    fn lazy_refill_and_entity_header_boundaries() {
        // Multi-byte varuint32 across unaligned + padded buffers and empty/truncated errors.
        for val in [
            0u32,
            1,
            127,
            128,
            16_383,
            16_384,
            1 << 21,
            1 << 28,
            u32::MAX,
        ] {
            let encoded = pack_varuint32(val);
            let mut padded = encoded.clone();
            padded.extend([0u8; 16]);
            assert_eq!(BitReader::new(&encoded).read_varuint32().unwrap(), val);
            assert_eq!(BitReader::new(&padded).read_varuint32().unwrap(), val);
        }
        assert!(matches!(
            BitReader::new(&[]).read_varuint32(),
            Err(BinaryError::BufferRead(_))
        ));

        // Fused read_entity_header across 6/10/14/34-bit offsets and short/unaligned/truncated buffers.
        let mut hdr_bits = String::new();
        hdr_bits.push_str("101000 00"); // offset=5 (6b), cmd=0 (Update)
        hdr_bits.push_str("100010 0100 10"); // offset=1|(2<<4)=33 (10b), cmd=1 (Leave)
        hdr_bits.push_str("100001 11000000 01"); // offset=1|(3<<4)=49 (14b), cmd=2 (Create)
        hdr_bits.push_str(&format!("100011 101{} 11", "0".repeat(25))); // offset=1|(5<<4)=81 (34b), cmd=3 (Delete)
        let short = reader_from_bits(&hdr_bits);
        let mut long = short.clone();
        long.extend([0u8; 16]);

        for buf in [&short, &long] {
            let mut r = BitReader::new(buf);
            assert_eq!(r.read_entity_header().unwrap(), (5, 0));
            assert_eq!(r.read_entity_header().unwrap(), (33, 1));
            assert_eq!(r.read_entity_header().unwrap(), (49, 2));
            assert_eq!(r.read_entity_header().unwrap(), (81, 3));
        }

        // Truncated inside offset or command bits fails cleanly.
        assert!(matches!(
            BitReader::new(&[0x15]).read_entity_header(),
            Err(BinaryError::BufferRead(_))
        ));
        let mut r_trunc_cmd = BitReader::new(&[0x0A]); // 0 + 000101 + 0 (7 bits left after 1 bit)
        assert!(!r_trunc_cmd.read_boolean().unwrap());
        assert!(matches!(
            r_trunc_cmd.read_entity_header(),
            Err(BinaryError::BufferRead(_))
        ));
    }
}
