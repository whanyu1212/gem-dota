//! Outer message stream reader for Source 2 replay files.
//!
//! Reference: `dotabuff/manta` `parser.go` (`NewStreamParser`, `readOuterMessage`)
//! and `stream.go`.

use std::borrow::Cow;
use std::fs;
use std::io::{BufRead, ErrorKind, Read};
use std::path::Path;

use snap::raw::Decoder;

use super::BinaryError;

const MAGIC_S2: [u8; 8] = *b"PBDEMS2\0";
// Two little-endian int32s after the magic: byte offsets of DEM_FileInfo and
// DEM_SpawnGroups near the end of the file (unused, skipped like Manta).
const METADATA_SKIP: usize = 8;
const DEM_IS_COMPRESSED: u32 = 64;
const PREGAME_TICK: u32 = 0xFFFF_FFFF;

/// Hard cap on a single raw or decompressed outer demo frame (64 MiB), guarding
/// against malformed headers claiming multi-GiB frame or Snappy sizes.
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
        if size > MAX_OUTER_FRAME_BYTES {
            self.pos = end;
            return Err(BinaryError::OversizedFrame(format!(
                "outer frame at byte {start} claims {size} payload bytes, exceeding {MAX_OUTER_FRAME_BYTES}-byte limit"
            )));
        }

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

#[derive(Debug)]
pub(crate) enum StreamReadError {
    Binary(BinaryError),
    Io(std::io::Error),
}

impl StreamReadError {
    pub(crate) fn into_binary(self) -> BinaryError {
        match self {
            Self::Binary(err) => err,
            Self::Io(err) => BinaryError::Io(err.to_string()),
        }
    }
}

impl From<BinaryError> for StreamReadError {
    fn from(err: BinaryError) -> Self {
        Self::Binary(err)
    }
}

fn read_up_to<R: Read>(reader: &mut R, buf: &mut [u8]) -> Result<usize, StreamReadError> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            Err(err) => return Err(StreamReadError::Io(err)),
        }
    }
    Ok(filled)
}

fn read_byte_or_eof<R: BufRead>(reader: &mut R) -> Result<Option<u8>, StreamReadError> {
    loop {
        let buf = match reader.fill_buf() {
            Ok(buf) => buf,
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            Err(err) => return Err(StreamReadError::Io(err)),
        };
        if buf.is_empty() {
            return Ok(None);
        }
        let byte = buf[0];
        reader.consume(1);
        return Ok(Some(byte));
    }
}

/// A single decoded outer frame slice `(tick, msg_type, payload)` borrowing from `DemoReader`.
pub type FrameSlice<'a> = (u32, u32, &'a [u8]);

/// Streaming outer message frame reader for Source 2 `.dem` files.
///
/// Reuses internal decompression and scratch buffers across frames so large
/// replays do not have to be buffered whole in memory.
pub struct DemoReader<R: BufRead> {
    reader: R,
    pos: u64,
    total_len: Option<u64>,
    finished: bool,
    decoder: Decoder,
    raw_buf: Vec<u8>,
    decompressed_buf: Vec<u8>,
}

impl<R: BufRead> DemoReader<R> {
    /// Validates the `PBDEMS2\0` magic header, skips the 8-byte metadata offsets,
    /// and prepares streaming frame iteration over `reader`.
    pub fn new(reader: R, total_len: Option<u64>) -> Result<Self, BinaryError> {
        Self::new_preserving_io(reader, total_len).map_err(StreamReadError::into_binary)
    }

    pub(crate) fn new_preserving_io(
        reader: R,
        total_len: Option<u64>,
    ) -> Result<Self, StreamReadError> {
        let mut out = Self {
            reader,
            pos: 0,
            total_len,
            finished: false,
            decoder: Decoder::new(),
            raw_buf: Vec::new(),
            decompressed_buf: Vec::new(),
        };
        out.init_header()?;
        Ok(out)
    }

    fn init_header(&mut self) -> Result<(), StreamReadError> {
        let mut magic = [0u8; 8];
        let n = read_up_to(&mut self.reader, &mut magic)?;
        if n == 0 {
            self.finished = true;
            return Err(BinaryError::EmptyReplay.into());
        }
        if n < MAGIC_S2.len() || magic != MAGIC_S2 {
            self.finished = true;
            return Err(BinaryError::InvalidMagic {
                expected: MAGIC_S2,
                actual: magic[..n].to_vec(),
            }
            .into());
        }

        let mut skip = [0u8; METADATA_SKIP];
        let skipped = read_up_to(&mut self.reader, &mut skip)?;
        self.pos = (MAGIC_S2.len() + skipped) as u64;
        if skipped < METADATA_SKIP {
            self.finished = true;
        }
        Ok(())
    }

    fn read_varuint32(
        &mut self,
        start: u64,
        first_byte: Option<u8>,
    ) -> Result<u32, StreamReadError> {
        let mut x: u32 = 0;
        let mut s: u32 = 0;
        let mut pending = first_byte;
        loop {
            let byte = match pending.take() {
                Some(b) => b,
                None => match read_byte_or_eof(&mut self.reader)? {
                    Some(b) => {
                        self.pos += 1;
                        b
                    }
                    None => {
                        self.finished = true;
                        let total = self.total_len.unwrap_or(self.pos);
                        return Err(BinaryError::TruncatedReplay(format!(
                            "replay ends inside a frame header at byte {start} of {total}"
                        ))
                        .into());
                    }
                },
            };
            let b = u32::from(byte);
            x |= (b & 0x7F).wrapping_shl(s);
            s += 7;
            if (b & 0x80) == 0 || s == 35 {
                return Ok(x);
            }
        }
    }

    fn read_payload(&mut self, start: u64, size: u32) -> Result<usize, StreamReadError> {
        let size_u64 = u64::from(size);
        if let Some(end) = self.total_len {
            if self.pos.checked_add(size_u64).is_none_or(|e| e > end) {
                let remaining = end.saturating_sub(self.pos);
                self.finished = true;
                return Err(BinaryError::TruncatedReplay(format!(
                    "replay ends inside a frame at byte {start}: {size} payload bytes needed, {remaining} left"
                ))
                .into());
            }
        }

        let size_usize = size as usize;
        if size_usize > MAX_OUTER_FRAME_BYTES {
            self.finished = true;
            return Err(BinaryError::OversizedFrame(format!(
                "outer frame at byte {start} claims {size} payload bytes, exceeding {MAX_OUTER_FRAME_BYTES}-byte limit"
            ))
            .into());
        }

        if size_usize > self.raw_buf.len() {
            self.raw_buf.resize(size_usize, 0);
        }
        let got = read_up_to(&mut self.reader, &mut self.raw_buf[..size_usize])?;
        if got < size_usize {
            self.pos += got as u64;
            self.finished = true;
            return Err(BinaryError::TruncatedReplay(format!(
                "replay ends inside a frame at byte {start}: {size} payload bytes needed, {got} left"
            ))
            .into());
        }
        self.pos += size_u64;
        Ok(size_usize)
    }

    /// Reads the next outer message frame into reused scratch buffers, returning
    /// `(tick, msg_type, payload)` or `Ok(None)` at clean EOF.
    pub fn next_frame(&mut self) -> Result<Option<FrameSlice<'_>>, BinaryError> {
        self.next_frame_preserving_io()
            .map_err(StreamReadError::into_binary)
    }

    pub(crate) fn next_frame_preserving_io(
        &mut self,
    ) -> Result<Option<FrameSlice<'_>>, StreamReadError> {
        if self.finished {
            return Ok(None);
        }
        if self.total_len.is_some_and(|end| self.pos >= end) {
            self.finished = true;
            return Ok(None);
        }

        let Some(first) = read_byte_or_eof(&mut self.reader)? else {
            self.finished = true;
            return Ok(None);
        };
        let start = self.pos;
        self.pos += 1;

        let command = self.read_varuint32(start, Some(first))?;
        let mut tick = self.read_varuint32(start, None)?;
        let size = self.read_varuint32(start, None)?;

        let raw_len = self.read_payload(start, size)?;

        let msg_type = command & !DEM_IS_COMPRESSED;
        let compressed = (command & DEM_IS_COMPRESSED) != 0;
        if tick == PREGAME_TICK {
            tick = 0;
        }

        if compressed {
            let expected_len =
                snap::raw::decompress_len(&self.raw_buf[..raw_len]).map_err(|err| {
                    self.finished = true;
                    BinaryError::CorruptSnappy(format!("corrupt Snappy-compressed frame: {err}"))
                })?;
            if expected_len > MAX_OUTER_FRAME_BYTES {
                self.finished = true;
                return Err(BinaryError::CorruptSnappy(format!(
                    "Snappy frame header claims {expected_len} bytes, exceeding {MAX_OUTER_FRAME_BYTES}-byte limit"
                ))
                .into());
            }
            if expected_len > self.decompressed_buf.len() {
                self.decompressed_buf.resize(expected_len, 0);
            }
            let written = self
                .decoder
                .decompress(
                    &self.raw_buf[..raw_len],
                    &mut self.decompressed_buf[..expected_len],
                )
                .map_err(|err| {
                    self.finished = true;
                    BinaryError::CorruptSnappy(format!("corrupt Snappy-compressed frame: {err}"))
                })?;
            Ok(Some((tick, msg_type, &self.decompressed_buf[..written])))
        } else {
            Ok(Some((tick, msg_type, &self.raw_buf[..raw_len])))
        }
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

    #[test]
    fn demo_reader_matches_demo_stream_and_errors() {
        use std::io::Cursor;

        assert!(matches!(
            DemoReader::new(Cursor::new(b"".as_slice()), Some(0)),
            Err(BinaryError::EmptyReplay)
        ));
        assert!(matches!(
            DemoReader::new(Cursor::new(b"BAD".as_slice()), Some(3)),
            Err(BinaryError::InvalidMagic { .. })
        ));
        assert!(matches!(
            DemoReader::new(
                Cursor::new(b"BADMAGIC\0\0\0\0\0\0\0\0".as_slice()),
                Some(16)
            ),
            Err(BinaryError::InvalidMagic { .. })
        ));
        assert!(
            DemoReader::new(Cursor::new(b"PBDEMS2\0\x01\x02".as_slice()), Some(10))
                .unwrap()
                .next_frame()
                .unwrap()
                .is_none()
        );

        let payload = b"hello world".repeat(100);
        let compressed = Encoder::new().compress_vec(&payload).unwrap();
        let dem = build_dem(&[
            (5, PREGAME_TICK, b"\x01\x02"),
            (1 | DEM_IS_COMPRESSED, 10, &compressed),
            (7, 42, b""),
        ]);
        let mut reader = DemoReader::new(Cursor::new(dem.as_slice()), None).unwrap();
        let mut frames = Vec::new();
        while let Some((tick, msg_type, data)) = reader.next_frame().unwrap() {
            frames.push((tick, msg_type, data.to_vec()));
        }
        assert_eq!(
            frames,
            vec![
                (0, 5, b"\x01\x02".to_vec()),
                (10, 1, payload),
                (42, 7, Vec::new()),
            ]
        );

        let corrupt = build_dem(&[(1 | DEM_IS_COMPRESSED, 0, b"not-valid-snappy")]);
        let mut corrupt_reader =
            DemoReader::new(Cursor::new(corrupt.as_slice()), Some(corrupt.len() as u64)).unwrap();
        assert!(matches!(
            corrupt_reader.next_frame(),
            Err(BinaryError::CorruptSnappy(_))
        ));
        assert!(corrupt_reader.next_frame().unwrap().is_none());

        let mut truncated = build_dem(&[(7, 1, b"abcdef")]);
        truncated.pop();
        let stream_err = DemoStream::new(&truncated)
            .unwrap()
            .next()
            .unwrap()
            .unwrap_err();
        let mut trunc_reader = DemoReader::new(
            Cursor::new(truncated.as_slice()),
            Some(truncated.len() as u64),
        )
        .unwrap();
        let reader_err = trunc_reader.next_frame().unwrap_err();
        assert_eq!(reader_err, stream_err);
        assert!(trunc_reader.next_frame().unwrap().is_none());

        let oom_snappy = build_dem(&[(1 | DEM_IS_COMPRESSED, 0, b"\xff\xff\xff\xff\x0f")]);
        let mut oom_reader = DemoReader::new(Cursor::new(oom_snappy.as_slice()), None).unwrap();
        assert!(matches!(
            oom_reader.next_frame(),
            Err(BinaryError::CorruptSnappy(_))
        ));

        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/ti14_finals_g3_xg_vs_falcons_truncated.dem");
        let bytes = read_replay_file(&fixture).expect("committed fixture readable");
        let mut stream = DemoStream::new(&bytes).unwrap();
        let file = fs::File::open(&fixture).unwrap();
        let total_len = file.metadata().ok().map(|m| m.len());
        let mut file_reader = DemoReader::new(
            std::io::BufReader::with_capacity(64 * 1024, file),
            total_len,
        )
        .unwrap();
        loop {
            match (stream.next_message(), file_reader.next_frame()) {
                (Ok(Some(a)), Ok(Some((tick, msg_type, data)))) => {
                    assert_eq!(
                        (a.tick, a.msg_type, a.data.as_ref()),
                        (tick, msg_type, data)
                    );
                }
                (Ok(None), Ok(None)) => break,
                (Err(a), Err(b)) => {
                    assert_eq!(a, b);
                    break;
                }
                (a, b) => panic!("mismatch: stream={a:?}, reader={b:?}"),
            }
        }
    }

    #[test]
    fn preserving_io_propagates_mid_stream_read_error() {
        struct FailingReader {
            header: &'static [u8],
            offset: usize,
        }

        impl Read for FailingReader {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if self.offset < self.header.len() {
                    let n = (self.header.len() - self.offset).min(buf.len());
                    buf[..n].copy_from_slice(&self.header[self.offset..self.offset + n]);
                    self.offset += n;
                    return Ok(n);
                }
                Err(std::io::Error::new(
                    ErrorKind::BrokenPipe,
                    "injected read failure",
                ))
            }
        }

        let reader = std::io::BufReader::new(FailingReader {
            header: b"PBDEMS2\0\0\0\0\0\0\0\0\0",
            offset: 0,
        });
        let mut demo = DemoReader::new_preserving_io(reader, None).unwrap();
        let err = demo.next_frame_preserving_io().unwrap_err();
        assert!(matches!(
            err,
            StreamReadError::Io(e) if e.kind() == ErrorKind::BrokenPipe
        ));
    }

    #[test]
    fn demo_reader_rejects_oversized_raw_frame_without_allocating() {
        let mut header = MAGIC_S2.to_vec();
        header.extend_from_slice(&[0u8; METADATA_SKIP]);
        pack_varuint32(7, &mut header);
        pack_varuint32(0, &mut header);
        pack_varuint32((MAX_OUTER_FRAME_BYTES as u32) + 1, &mut header);

        let stream = std::io::Cursor::new(header.clone()).chain(std::io::repeat(0));
        let mut reader = DemoReader::new(std::io::BufReader::new(stream), None).unwrap();
        assert!(matches!(
            reader.next_frame(),
            Err(BinaryError::OversizedFrame(_))
        ));
        assert!(reader.next_frame().unwrap().is_none());

        let large_len = header.len() as u64 + (MAX_OUTER_FRAME_BYTES as u64) + 1;
        let large_stream = std::io::Cursor::new(header.clone()).chain(std::io::repeat(0));
        let mut large_reader =
            DemoReader::new(std::io::BufReader::new(large_stream), Some(large_len)).unwrap();
        assert!(matches!(
            large_reader.next_frame(),
            Err(BinaryError::OversizedFrame(_))
        ));
        assert!(large_reader.next_frame().unwrap().is_none());

        let short_len = header.len() as u64;
        let mut trunc_reader =
            DemoReader::new(std::io::Cursor::new(header), Some(short_len)).unwrap();
        assert!(matches!(
            trunc_reader.next_frame(),
            Err(BinaryError::TruncatedReplay(_))
        ));
    }

    #[test]
    fn demo_reader_reuses_buffers_across_shrinking_frames() {
        let large = b"LARGE_FRAME_PAYLOAD_".repeat(50);
        let small = b"sm".to_vec();
        let comp_large = Encoder::new().compress_vec(&large).unwrap();
        let comp_small = Encoder::new().compress_vec(&small).unwrap();
        let dem = build_dem(&[
            (7, 1, &large),
            (7, 2, &small),
            (7 | DEM_IS_COMPRESSED, 3, &comp_large),
            (7 | DEM_IS_COMPRESSED, 4, &comp_small),
        ]);
        let mut reader =
            DemoReader::new(std::io::BufReader::new(std::io::Cursor::new(dem)), None).unwrap();
        let f1 = reader.next_frame().unwrap().unwrap();
        assert_eq!((f1.0, f1.1, f1.2), (1, 7, large.as_slice()));
        let f2 = reader.next_frame().unwrap().unwrap();
        assert_eq!((f2.0, f2.1, f2.2), (2, 7, small.as_slice()));
        let f3 = reader.next_frame().unwrap().unwrap();
        assert_eq!((f3.0, f3.1, f3.2), (3, 7, large.as_slice()));
        let f4 = reader.next_frame().unwrap().unwrap();
        assert_eq!((f4.0, f4.1, f4.2), (4, 7, small.as_slice()));
        assert!(reader.next_frame().unwrap().is_none());
    }
}
