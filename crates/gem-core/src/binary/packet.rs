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
}
