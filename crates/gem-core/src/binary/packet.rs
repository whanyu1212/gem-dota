//! Inner net-message framing inside a `CDemoPacket`.
//!
//! Reference: `dotabuff/manta` `demo_packet.go` (`onCDemoPacket`; pinned revision in `CLAUDE.md`).

use super::BinaryError;
use super::reader::BitReader;

/// A single inner net message unpacked from `CDemoPacket.data`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InnerMessage {
    /// `NET_Messages` / `SVC_Messages` / user-message type ID.
    pub type_id: u32,
    /// Raw protobuf payload bytes.
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct InnerSpan {
    type_id: u32,
    borrowed: bool,
    start: usize,
    end: usize,
}

/// Reusable slab buffer for unpacking inner net messages without per-message `Vec` allocations.
#[derive(Debug, Default)]
pub(crate) struct InnerMessageBuffer {
    entries: Vec<InnerSpan>,
    payloads: Vec<u8>,
    payload_used: usize,
}

impl InnerMessageBuffer {
    pub(crate) fn read_filtered<F>(&mut self, data: &[u8], mut keep: F) -> Result<(), BinaryError>
    where
        F: FnMut(u32) -> bool,
    {
        self.entries.clear();
        self.payload_used = 0;
        let mut r = BitReader::new(data);
        while r.rem_bits() >= 8 {
            let type_id = r.read_ubit_var()?;
            let size = r.read_varuint32()? as usize;
            if keep(type_id) {
                if r.is_byte_aligned() {
                    let (start, end) = r.read_aligned_range(size)?;
                    self.entries.push(InnerSpan {
                        type_id,
                        borrowed: true,
                        start,
                        end,
                    });
                } else {
                    let needed_bits = (size as u64).checked_mul(8);
                    if needed_bits.is_none_or(|bits| bits > r.rem_bits()) {
                        return Err(BinaryError::BufferRead(format!(
                            "read_bytes: unexpected end of buffer reading {size} bytes ({} bits remaining)",
                            r.rem_bits()
                        )));
                    }
                    let start = self.payload_used;
                    let end = start + size;
                    if end > self.payloads.len() {
                        self.payloads.resize(end, 0);
                    }
                    r.read_bytes_into(&mut self.payloads[start..end])?;
                    self.payload_used = end;
                    self.entries.push(InnerSpan {
                        type_id,
                        borrowed: false,
                        start,
                        end,
                    });
                }
            } else {
                r.skip_bytes(size)?;
            }
        }
        Ok(())
    }

    pub(crate) fn sort_by_priority(&mut self, mut priority: impl FnMut(u32) -> i8) {
        if self.entries.len() <= 1 {
            return;
        }
        let mut prev = priority(self.entries[0].type_id);
        let mut sorted = true;
        for span in &self.entries[1..] {
            let p = priority(span.type_id);
            if p < prev {
                sorted = false;
                break;
            }
            prev = p;
        }
        if !sorted {
            self.entries.sort_by_key(|span| priority(span.type_id));
        }
    }

    pub(crate) fn iter<'a>(&'a self, source: &'a [u8]) -> impl Iterator<Item = (u32, &'a [u8])> {
        self.entries.iter().map(|span| {
            let slice = if span.borrowed {
                &source[span.start..span.end]
            } else {
                &self.payloads[span.start..span.end]
            };
            (span.type_id, slice)
        })
    }
}

/// Splits a `CDemoPacket.data` blob into `(type_id, payload)` entries in stream order.
pub fn read_inner_messages(data: &[u8]) -> Result<Vec<InnerMessage>, BinaryError> {
    read_inner_messages_filtered(data, |_| true)
}

/// Splits a `CDemoPacket.data` blob into inner messages, skipping payload copies
/// whenever `keep(type_id)` returns `false` while still validating framing/truncation.
pub fn read_inner_messages_filtered<F>(
    data: &[u8],
    mut keep: F,
) -> Result<Vec<InnerMessage>, BinaryError>
where
    F: FnMut(u32) -> bool,
{
    let mut r = BitReader::new(data);
    let mut messages = Vec::new();
    while r.rem_bits() >= 8 {
        let type_id = r.read_ubit_var()?;
        let size = r.read_varuint32()? as usize;
        if keep(type_id) {
            let payload = r.read_bytes(size)?;
            messages.push(InnerMessage {
                type_id,
                data: payload,
            });
        } else {
            r.skip_bytes(size)?;
        }
    }
    Ok(messages)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_bits(buf: &mut Vec<u8>, bit_pos: &mut usize, val: u32, width: u32) {
        for i in 0..width {
            let bit = ((val >> i) & 1) as u8;
            let byte_idx = *bit_pos / 8;
            let bit_off = *bit_pos % 8;
            if byte_idx >= buf.len() {
                buf.push(0);
            }
            buf[byte_idx] |= bit << bit_off;
            *bit_pos += 1;
        }
    }

    fn write_ubit_var(buf: &mut Vec<u8>, bit_pos: &mut usize, val: u32) {
        if val < 16 {
            write_bits(buf, bit_pos, val, 6);
        } else if val < 256 {
            write_bits(buf, bit_pos, (val & 0x0F) | 0x10, 6);
            write_bits(buf, bit_pos, val >> 4, 4);
        } else {
            write_bits(buf, bit_pos, (val & 0x0F) | 0x20, 6);
            write_bits(buf, bit_pos, val >> 4, 8);
        }
    }

    fn write_varuint32(buf: &mut Vec<u8>, bit_pos: &mut usize, mut val: u32) {
        loop {
            let bits = val & 0x7F;
            val >>= 7;
            if val != 0 {
                write_bits(buf, bit_pos, bits | 0x80, 8);
            } else {
                write_bits(buf, bit_pos, bits, 8);
                break;
            }
        }
    }

    fn make_inner_blob(msgs: &[(u32, &[u8])]) -> Vec<u8> {
        let mut buf = Vec::new();
        let mut bit_pos = 0usize;
        for &(type_id, payload) in msgs {
            write_ubit_var(&mut buf, &mut bit_pos, type_id);
            write_varuint32(&mut buf, &mut bit_pos, payload.len() as u32);
            for &b in payload {
                write_bits(&mut buf, &mut bit_pos, u32::from(b), 8);
            }
        }
        buf
    }

    #[test]
    fn empty_single_and_multiple_messages() {
        assert_eq!(read_inner_messages(&[]).unwrap(), Vec::new());

        let blob = make_inner_blob(&[
            (4, b"tick"),
            (44, b""),
            (55, &[1, 2, 3, 4, 5]),
            (554, b"combat-log"),
        ]);
        let decoded = read_inner_messages(&blob).unwrap();
        assert_eq!(
            decoded,
            vec![
                InnerMessage {
                    type_id: 4,
                    data: b"tick".to_vec(),
                },
                InnerMessage {
                    type_id: 44,
                    data: Vec::new(),
                },
                InnerMessage {
                    type_id: 55,
                    data: vec![1, 2, 3, 4, 5],
                },
                InnerMessage {
                    type_id: 554,
                    data: b"combat-log".to_vec(),
                },
            ]
        );
    }

    #[test]
    fn filtered_skip_preserves_alignment_and_checks_truncation() {
        let blob = make_inner_blob(&[
            (4, b"tick"),
            (999, b"ignored-voice-payload-123456"),
            (554, b"combat-log"),
        ]);
        let kept = read_inner_messages_filtered(&blob, |id| id == 4 || id == 554).unwrap();
        assert_eq!(
            kept,
            vec![
                InnerMessage {
                    type_id: 4,
                    data: b"tick".to_vec(),
                },
                InnerMessage {
                    type_id: 554,
                    data: b"combat-log".to_vec(),
                },
            ]
        );

        let mut truncated = make_inner_blob(&[(999, b"ignored-voice-payload")]);
        truncated.pop();
        assert!(matches!(
            read_inner_messages_filtered(&truncated, |_| false),
            Err(BinaryError::BufferRead(_))
        ));
        assert!(matches!(
            read_inner_messages(b"\x04\xff\xff\xff\xff\x0f"),
            Err(BinaryError::BufferRead(_))
        ));
    }

    #[test]
    fn inner_message_buffer_reuses_slab_and_sorts_out_of_order() {
        let mut buf = InnerMessageBuffer::default();
        let blob1 = make_inner_blob(&[
            (55, b"entities"),
            (999, b"ignored-large-payload-0123456789"),
            (44, b"table"),
            (4, b"tick"),
        ]);
        buf.read_filtered(&blob1, |id| id != 999).unwrap();
        buf.sort_by_priority(|id| match id {
            4 | 44 => -10,
            55 => 5,
            _ => 0,
        });
        let got1: Vec<(u32, &[u8])> = buf.iter(&blob1).collect();
        assert_eq!(
            got1,
            vec![
                (44, b"table".as_slice()),
                (4, b"tick".as_slice()),
                (55, b"entities".as_slice()),
            ]
        );

        // Reuse on an already-sorted packet without losing prior behavior or leaking previous bytes.
        let blob2 = make_inner_blob(&[(4, b"t2"), (55, b"e2")]);
        buf.read_filtered(&blob2, |_| true).unwrap();
        buf.sort_by_priority(|id| if id == 4 { -10 } else { 5 });
        let got2: Vec<(u32, &[u8])> = buf.iter(&blob2).collect();
        assert_eq!(got2, vec![(4, b"t2".as_slice()), (55, b"e2".as_slice())]);

        // Truncated or oversized inner message errors without OOM.
        assert!(matches!(
            buf.read_filtered(b"\x04\xff\xff\xff\xff\x0f", |_| true),
            Err(BinaryError::BufferRead(_))
        ));
    }

    #[test]
    fn inner_message_buffer_borrows_aligned_and_reuses_shrinking_slab() {
        let mut buf = InnerMessageBuffer::default();
        // Unaligned large payload followed by aligned payload: first copies into slab, second borrows.
        let mut blob_unaligned = Vec::new();
        let mut bp = 0usize;
        write_ubit_var(&mut blob_unaligned, &mut bp, 4); // 6 bits -> unaligned
        write_varuint32(&mut blob_unaligned, &mut bp, 10);
        for &b in b"0123456789" {
            write_bits(&mut blob_unaligned, &mut bp, u32::from(b), 8);
        }
        buf.read_filtered(&blob_unaligned, |_| true).unwrap();
        assert_eq!(
            buf.iter(&blob_unaligned).collect::<Vec<_>>(),
            vec![(4, b"0123456789".as_slice())]
        );

        // Shrinking unaligned payload reuses slab without leaking trailing bytes from prior packet.
        let mut blob_small_unaligned = Vec::new();
        bp = 0;
        write_ubit_var(&mut blob_small_unaligned, &mut bp, 4);
        write_varuint32(&mut blob_small_unaligned, &mut bp, 2);
        for &b in b"xy" {
            write_bits(&mut blob_small_unaligned, &mut bp, u32::from(b), 8);
        }
        buf.read_filtered(&blob_small_unaligned, |_| true).unwrap();
        assert_eq!(
            buf.iter(&blob_small_unaligned).collect::<Vec<_>>(),
            vec![(4, b"xy".as_slice())]
        );

        // Byte-aligned kept payloads (e.g. after 6b+8b+8b+10b+8b = 40 bits) borrow directly.
        let blob_aligned = make_inner_blob(&[(4, b"a"), (44, b"bb"), (55, b"aligned")]);
        buf.read_filtered(&blob_aligned, |_| true).unwrap();
        assert_eq!(
            buf.iter(&blob_aligned).collect::<Vec<_>>(),
            vec![
                (4, b"a".as_slice()),
                (44, b"bb".as_slice()),
                (55, b"aligned".as_slice()),
            ]
        );
    }
}
