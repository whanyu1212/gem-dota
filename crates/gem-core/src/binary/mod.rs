//! Low-level binary stream, bit reader, and inner packet framing for Source 2 replays.

pub mod packet;
pub mod reader;
pub mod stream;
#[cfg(test)]
pub(crate) mod test_bits;

use std::fmt;

pub use packet::{InnerMessage, read_inner_messages, read_inner_messages_filtered};
pub use reader::{BitReader, COORD_FRACTIONAL_BITS, COORD_INTEGER_BITS, NORMAL_FRACTIONAL_BITS};
pub use stream::{DemoReader, DemoStream, OuterMessage, read_replay_file};

/// Errors produced when decoding raw replay bytes, outer frames, or inner packets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BinaryError {
    /// A bit- or byte-level read or skip ran past the available buffer.
    BufferRead(String),
    /// The outer replay stream ended inside a frame header or payload.
    TruncatedReplay(String),
    /// A varint encoded a value that overflows 64 bits.
    VarintOverflow(String),
    /// The replay header did not match the Source 2 `PBDEMS2\0` magic bytes.
    InvalidMagic { expected: [u8; 8], actual: Vec<u8> },
    /// The replay buffer or file was empty (0 bytes).
    EmptyReplay,
    /// Snappy decompression of an outer frame payload failed.
    CorruptSnappy(String),
    /// An outer demo frame declared a payload larger than `MAX_OUTER_FRAME_BYTES`.
    OversizedFrame(String),
    /// A bit-level read requested more than 32 bits.
    InvalidBitWidth(u32),
    /// Reading a replay file from disk failed.
    Io(String),
}

impl fmt::Display for BinaryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BufferRead(msg)
            | Self::TruncatedReplay(msg)
            | Self::VarintOverflow(msg)
            | Self::CorruptSnappy(msg)
            | Self::OversizedFrame(msg)
            | Self::Io(msg) => f.write_str(msg),
            Self::InvalidMagic { expected, actual } => {
                write!(f, "unexpected magic: expected {expected:?}, got {actual:?}")
            }
            Self::EmptyReplay => f.write_str("empty replay file"),
            Self::InvalidBitWidth(n) => {
                write!(f, "invalid bit width {n}: expected 0..=32")
            }
        }
    }
}

impl std::error::Error for BinaryError {}
