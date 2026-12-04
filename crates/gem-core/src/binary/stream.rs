//! Outer message stream reader for Source 2 replay files.
//!
//! Reference: `dotabuff/manta` `parser.go` (`NewStreamParser`, `readOuterMessage`)
//! and `stream.go`.

use std::borrow::Cow;
use std::fs;
use std::path::Path;

use snap::raw::Decoder;

use super::BinaryError;

const MAGIC_S2: [u8; 8] = *b"PBDEMS2\0";
// Two little-endian int32s after the magic: byte offsets of DEM_FileInfo and
// DEM_SpawnGroups near the end of the file (unused, skipped like Manta).
const METADATA_SKIP: usize = 8;
const DEM_IS_COMPRESSED: u32 = 64;
const PREGAME_TICK: u32 = 0xFFFF_FFFF;

/// Hard cap on a single decompressed outer demo frame (64 MiB), guarding
/// against malformed Snappy headers claiming multi-GiB uncompressed sizes.
pub const MAX_OUTER_FRAME_BYTES: usize = 64 * 1024 * 1024;

/// A single top-level demo message frame decoded from a Source 2 `.dem` stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OuterMessage<'a> {
    /// Game tick this message belongs to (`0xFFFF_FFFF` pre-game sentinel normalized to `0`).
    pub tick: u32,
    /// `EDemoCommands` value with `DEM_IsCompressed` stripped.
    pub msg_type: u32,
    /// Raw payload bytes after outer Snappy decompression has been applied.
    pub data: Cow<'a, [u8]>,
}

/// Reads a `.dem` replay file from disk into memory, validating it is non-empty.
pub fn read_replay_file(path: impl AsRef<Path>) -> Result<Vec<u8>, BinaryError> {
    let path_ref = path.as_ref();
    let bytes = fs::read(path_ref)
        .map_err(|err| BinaryError::Io(format!("failed to read {}: {err}", path_ref.display())))?;
    if bytes.is_empty() {
        return Err(BinaryError::EmptyReplay);
    }
    Ok(bytes)
}

/// Iterates outer demo-message frames from a Source 2 `.dem` byte slice.
pub struct DemoStream<'a> {
    buf: &'a [u8],
    pos: usize,
    decoder: Decoder,
}

impl<'a> DemoStream<'a> {
    /// Validates the `PBDEMS2\0` magic header, skips the 8-byte metadata offsets,
    /// and prepares frame iteration over `buf`.
    pub fn new(buf: &'a [u8]) -> Result<Self, BinaryError> {
        if buf.is_empty() {
            return Err(BinaryError::EmptyReplay);
        }
        if buf.len() < MAGIC_S2.len() {
            return Err(BinaryError::InvalidMagic {
                expected: MAGIC_S2,
                actual: buf.to_vec(),
            });
        }
        if buf[..8] != MAGIC_S2 {
            return Err(BinaryError::InvalidMagic {
                expected: MAGIC_S2,
                actual: buf[..8].to_vec(),
            });
        }

        Ok(Self {
            buf,
            pos: 8 + METADATA_SKIP,
            decoder: Decoder::new(),
        })
    }

    /// Reconstructs a `DemoStream` from an already-validated `(buf, pos)` pair.
    #[must_use]
    pub fn from_raw_parts(buf: &'a [u8], pos: usize) -> Self {
        Self {
            buf,
            pos,
            decoder: Decoder::new(),
        }
    }

    /// Returns the current byte cursor within the backing buffer.
    #[must_use]
    pub const fn pos(&self) -> usize {
        self.pos
    }

    fn read_varuint32(&mut self, frame_start: usize) -> Result<u32, BinaryError> {
        let mut x: u32 = 0;
        let mut s: u32 = 0;
        loop {
            if self.pos >= self.buf.len() {
                return Err(BinaryError::TruncatedReplay(format!(
                    "replay ends inside a frame header at byte {frame_start} of {}",
                    self.buf.len()
                )));
            }
            let b = u32::from(self.buf[self.pos]);
            self.pos += 1;
            x |= (b & 0x7F).wrapping_shl(s);
            s += 7;
            if (b & 0x80) == 0 || s == 35 {
                return Ok(x);
            }
        }
    }

    /// Reads and returns the next outer message frame, or `Ok(None)` at clean EOF.
    pub fn next_message(&mut self) -> Result<Option<OuterMessage<'a>>, BinaryError> {
        let end = self.buf.len();
        if self.pos >= end {
            return Ok(None);
        }

        let start = self.pos;
        let command = self.read_varuint32(start)?;
        let mut tick = self.read_varuint32(start)?;
        let size = self.read_varuint32(start)? as usize;

        let payload_end = self
            .pos
            .checked_add(size)
            .filter(|&e| e <= end)
            .ok_or_else(|| {
                let remaining = end - self.pos;
                self.pos = end;
                BinaryError::TruncatedReplay(format!(
                    "replay ends inside a frame at byte {start}: {size} payload bytes needed, {remaining} left"
                ))
            })?;

        let msg_type = command & !DEM_IS_COMPRESSED;
        let compressed = (command & DEM_IS_COMPRESSED) != 0;
        if tick == PREGAME_TICK {
            tick = 0;
        }

        let raw_payload = &self.buf[self.pos..payload_end];
        self.pos = payload_end;

        let data = if compressed {
            let expected_len = snap::raw::decompress_len(raw_payload).map_err(|err| {
                self.pos = end;
                BinaryError::CorruptSnappy(format!("corrupt Snappy-compressed frame: {err}"))
            })?;
            if expected_len > MAX_OUTER_FRAME_BYTES {
                self.pos = end;
                return Err(BinaryError::CorruptSnappy(format!(
                    "Snappy frame header claims {expected_len} bytes, exceeding {MAX_OUTER_FRAME_BYTES}-byte limit"
                )));
            }
            let mut decompressed = vec![0u8; expected_len];
            let written = self
                .decoder
                .decompress(raw_payload, &mut decompressed)
                .map_err(|err| {
                    self.pos = end;
                    BinaryError::CorruptSnappy(format!("corrupt Snappy-compressed frame: {err}"))
                })?;
            decompressed.truncate(written);
            Cow::Owned(decompressed)
        } else {
            Cow::Borrowed(raw_payload)
        };

        Ok(Some(OuterMessage {
            tick,
            msg_type,
            data,
        }))
    }
}

impl<'a> Iterator for DemoStream<'a> {
    type Item = Result<OuterMessage<'a>, BinaryError>;

    fn next(&mut self) -> Option<Self::Item> {
        self.next_message().transpose()
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use prost::Message;
    use snap::raw::Encoder;

    use super::*;
    use crate::binary::packet::read_inner_messages;
    use crate::proto::{CDemoFullPacket, CDemoPacket};

    fn pack_varuint32(mut value: u32, out: &mut Vec<u8>) {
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
    }

    fn build_dem(frames: &[(u32, u32, &[u8])]) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(&MAGIC_S2);
        buf.extend_from_slice(&[0u8; METADATA_SKIP]);
        for &(cmd, tick, payload) in frames {
            pack_varuint32(cmd, &mut buf);
            pack_varuint32(tick, &mut buf);
            pack_varuint32(payload.len() as u32, &mut buf);
            buf.extend_from_slice(payload);
        }
        buf
    }

    #[test]
    fn validates_magic_and_pregame_tick() {
        assert!(matches!(
            DemoStream::new(b""),
            Err(BinaryError::EmptyReplay)
        ));
        assert!(matches!(
            DemoStream::new(b"BADMAGIC\0\0\0\0\0\0\0\0"),
            Err(BinaryError::InvalidMagic { .. })
        ));

        assert!(matches!(
            DemoStream::new(b"BAD"),
            Err(BinaryError::InvalidMagic { .. })
        ));
        assert!(
            DemoStream::new(b"PBDEMS2\0\x01\x02")
                .unwrap()
                .next()
                .is_none()
        );

        let dem = build_dem(&[(5, PREGAME_TICK, b"\x01\x02"), (7, 42, b"")]);
        let frames: Vec<_> = DemoStream::new(&dem)
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].tick, 0);
        assert_eq!(frames[0].msg_type, 5);
        assert_eq!(frames[0].data.as_ref(), b"\x01\x02");
        assert_eq!(frames[1].tick, 42);
        assert_eq!(frames[1].msg_type, 7);
        assert_eq!(frames[1].data.as_ref(), b"");
    }

    #[test]
    fn snappy_roundtrip_and_errors() {
        let payload = b"hello world".repeat(100);
        let compressed = Encoder::new().compress_vec(&payload).unwrap();
        let dem = build_dem(&[(1 | DEM_IS_COMPRESSED, 10, &compressed)]);

        let frames: Vec<_> = DemoStream::new(&dem)
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].msg_type, 1);
        assert_eq!(frames[0].tick, 10);
        assert_eq!(frames[0].data.as_ref(), payload.as_slice());

        let corrupt = build_dem(&[(1 | DEM_IS_COMPRESSED, 0, b"not-valid-snappy")]);
        let err = DemoStream::new(&corrupt)
            .unwrap()
            .next()
            .unwrap()
            .unwrap_err();
        assert!(matches!(err, BinaryError::CorruptSnappy(_)));

        let mut truncated = build_dem(&[(7, 1, b"abcdef")]);
        truncated.pop();
        let mut trunc_stream = DemoStream::new(&truncated).unwrap();
        let err = trunc_stream.next().unwrap().unwrap_err();
        assert!(matches!(err, BinaryError::TruncatedReplay(_)));
        assert!(trunc_stream.next().is_none());

        let oom_snappy = build_dem(&[(1 | DEM_IS_COMPRESSED, 0, b"\xff\xff\xff\xff\x0f")]);
        let mut oom_stream = DemoStream::new(&oom_snappy).unwrap();
        let err = oom_stream.next().unwrap().unwrap_err();
        assert!(matches!(err, BinaryError::CorruptSnappy(_)));
        assert!(oom_stream.next().is_none());
    }

    #[test]
    fn committed_truncated_fixture_matches_python_counts() {
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/ti14_finals_g3_xg_vs_falcons_truncated.dem");
        let bytes = read_replay_file(&fixture).expect("committed fixture readable");
        let mut stream = DemoStream::new(&bytes).expect("valid Source 2 magic");

        let mut outer_count = 0usize;
        let mut inner_count = 0usize;
        let mut saw_truncated = false;

        for item in &mut stream {
            match item {
                Ok(frame) => {
                    outer_count += 1;
                    match frame.msg_type {
                        7 | 8 => {
                            let pkt = CDemoPacket::decode(frame.data.as_ref())
                                .expect("decode CDemoPacket");
                            inner_count += read_inner_messages(pkt.data()).unwrap().len();
                        }
                        13 => {
                            let fp = CDemoFullPacket::decode(frame.data.as_ref())
                                .expect("decode CDemoFullPacket");
                            if let Some(pkt) = fp.packet {
                                inner_count += read_inner_messages(pkt.data()).unwrap().len();
                            }
                        }
                        _ => {}
                    }
                }
                Err(BinaryError::TruncatedReplay(msg)) => {
                    assert!(msg.contains("5241481"), "unexpected msg: {msg}");
                    saw_truncated = true;
                    break;
                }
                Err(other) => panic!("unexpected stream error: {other}"),
            }
        }

        assert!(saw_truncated);
        assert_eq!(outer_count, 1205);
        assert_eq!(inner_count, 40467);
    }
}
