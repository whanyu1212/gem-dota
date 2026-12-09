//! Zero-copy protobuf wire slicers for high-frequency outer/inner messages.
//!
//! Each slicer borrows `bytes` payloads directly from the input slice when wire
//! framing is unambiguous. Outer length-delimited bounds of unused nested
//! submessages (`CDemoFullPacket.string_table`,
//! `CsvcMsgPacketEntities.{alternate_baselines, non_transmitted_entities,
//! outofpvs_entity_updates}`) are validated without recursively decoding their
//! bodies, while used fields, known scalar/string/bytes wire types, repeated
//! fields, deprecated groups, and framing errors fall back to
//! `prost::Message::decode`.

use std::borrow::Cow;

use prost::Message;

use crate::proto::{CDemoFullPacket, CDemoPacket, CnetMsgTick, CsvcMsgPacketEntities};

#[inline]
fn read_varint(buf: &[u8], pos: &mut usize) -> Option<u64> {
    let mut val = 0u64;
    let mut shift = 0u32;
    for i in 0..10 {
        let &b = buf.get(*pos)?;
        *pos += 1;
        if b < 0x80 {
            if i == 9 && b > 0x01 {
                return None;
            }
            return Some(val | (u64::from(b) << shift));
        }
        val |= u64::from(b & 0x7F) << shift;
        shift += 7;
    }
    None
}

#[inline]
fn read_key(buf: &[u8], pos: &mut usize) -> Option<(u32, u8)> {
    let key = read_varint(buf, pos)?;
    let tag = key >> 3;
    if tag == 0 || tag > u64::from(u32::MAX >> 3) {
        return None;
    }
    Some((tag as u32, (key & 0x7) as u8))
}

#[inline]
fn read_bytes_slice<'a>(buf: &'a [u8], pos: &mut usize) -> Option<&'a [u8]> {
    let len = usize::try_from(read_varint(buf, pos)?).ok()?;
    let end = pos.checked_add(len)?;
    let slice = buf.get(*pos..end)?;
    *pos = end;
    Some(slice)
}

#[inline]
fn skip_field(buf: &[u8], pos: &mut usize, wire_type: u8) -> Option<()> {
    match wire_type {
        0 => {
            read_varint(buf, pos)?;
            Some(())
        }
        1 => {
            let end = pos.checked_add(8)?;
            if end > buf.len() {
                return None;
            }
            *pos = end;
            Some(())
        }
        2 => {
            let len = usize::try_from(read_varint(buf, pos)?).ok()?;
            let end = pos.checked_add(len)?;
            if end > buf.len() {
                return None;
            }
            *pos = end;
            Some(())
        }
        5 => {
            let end = pos.checked_add(4)?;
            if end > buf.len() {
                return None;
            }
            *pos = end;
            Some(())
        }
        _ => None,
    }
}

#[cold]
#[inline(never)]
fn fallback_demo_packet(buf: &[u8]) -> Result<Cow<'_, [u8]>, prost::DecodeError> {
    CDemoPacket::decode(buf).map(|p| Cow::Owned(p.data.unwrap_or_default()))
}

#[cold]
#[inline(never)]
fn fallback_full_packet(buf: &[u8]) -> Result<Option<Cow<'_, [u8]>>, prost::DecodeError> {
    CDemoFullPacket::decode(buf).map(|f| f.packet.map(|p| Cow::Owned(p.data.unwrap_or_default())))
}

#[cold]
#[inline(never)]
fn fallback_packet_entities(buf: &[u8]) -> Result<PacketEntitiesView<'_>, prost::DecodeError> {
    CsvcMsgPacketEntities::decode(buf).map(|msg| PacketEntitiesView {
        updated_entries: msg.updated_entries(),
        legacy_is_delta: msg.legacy_is_delta(),
        entity_data: Cow::Owned(msg.entity_data.unwrap_or_default()),
    })
}

#[cold]
#[inline(never)]
fn fallback_net_tick(buf: &[u8]) -> Result<u32, prost::DecodeError> {
    CnetMsgTick::decode(buf).map(|m| m.tick())
}

/// Slices `CDemoPacket.data` (tag 3) without copying or allocating.
#[inline]
pub(super) fn decode_demo_packet_data(buf: &[u8]) -> Result<Cow<'_, [u8]>, prost::DecodeError> {
    if !buf.is_empty() && buf[0] == 0x1a {
        let mut pos = 1;
        if let Some(len_u64) = read_varint(buf, &mut pos)
            && let Ok(len) = usize::try_from(len_u64)
            && pos.checked_add(len) == Some(buf.len())
        {
            return Ok(Cow::Borrowed(&buf[pos..]));
        }
    }
    let mut pos = 0;
    let mut data_slice: Option<&[u8]> = None;
    while pos < buf.len() {
        let Some((tag, wt)) = read_key(buf, &mut pos) else {
            return fallback_demo_packet(buf);
        };
        if tag == 3 {
            if wt != 2 || data_slice.is_some() {
                return fallback_demo_packet(buf);
            }
            let Some(slice) = read_bytes_slice(buf, &mut pos) else {
                return fallback_demo_packet(buf);
            };
            data_slice = Some(slice);
        } else if skip_field(buf, &mut pos, wt).is_none() {
            return fallback_demo_packet(buf);
        }
    }
    Ok(Cow::Borrowed(data_slice.unwrap_or(&[])))
}

/// Slices `CDemoFullPacket.packet.data` (tag 2 -> tag 3), validating outer bounds of
/// the unused `string_table` field (tag 1) without decoding it.
pub(super) fn decode_full_packet_data(
    buf: &[u8],
) -> Result<Option<Cow<'_, [u8]>>, prost::DecodeError> {
    let mut pos = 0;
    let mut packet_slice: Option<&[u8]> = None;
    while pos < buf.len() {
        let Some((tag, wt)) = read_key(buf, &mut pos) else {
            return fallback_full_packet(buf);
        };
        match tag {
            1 => {
                if wt != 2 || skip_field(buf, &mut pos, 2).is_none() {
                    return fallback_full_packet(buf);
                }
            }
            2 => {
                if wt != 2 || packet_slice.is_some() {
                    return fallback_full_packet(buf);
                }
                let Some(slice) = read_bytes_slice(buf, &mut pos) else {
                    return fallback_full_packet(buf);
                };
                packet_slice = Some(slice);
            }
            _ => {
                if skip_field(buf, &mut pos, wt).is_none() {
                    return fallback_full_packet(buf);
                }
            }
        }
    }
    packet_slice.map(decode_demo_packet_data).transpose()
}

pub(super) struct PacketEntitiesView<'a> {
    pub updated_entries: i32,
    pub legacy_is_delta: bool,
    pub entity_data: Cow<'a, [u8]>,
}

/// Extracts the three fields `EntityManager` reads from `CsvcMsgPacketEntities`
/// (`updated_entries`, `legacy_is_delta`, `entity_data`), borrowing `entity_data`
/// directly and skipping unused fields such as `serialized_entities` (tag 13).
pub(super) fn decode_packet_entities(
    buf: &[u8],
) -> Result<PacketEntitiesView<'_>, prost::DecodeError> {
    let mut pos = 0;
    let mut updated_entries: i32 = 0;
    let mut legacy_is_delta = false;
    let mut entity_data: Option<&[u8]> = None;

    while pos < buf.len() {
        let Some((tag, wt)) = read_key(buf, &mut pos) else {
            return fallback_packet_entities(buf);
        };
        match tag {
            2 => {
                if wt != 0 {
                    return fallback_packet_entities(buf);
                }
                let Some(v) = read_varint(buf, &mut pos) else {
                    return fallback_packet_entities(buf);
                };
                let Ok(entries) = i32::try_from(v as i64) else {
                    return fallback_packet_entities(buf);
                };
                updated_entries = entries;
            }
            3 => {
                if wt != 0 {
                    return fallback_packet_entities(buf);
                }
                let Some(v) = read_varint(buf, &mut pos) else {
                    return fallback_packet_entities(buf);
                };
                legacy_is_delta = v != 0;
            }
            7 => {
                if wt != 2 || entity_data.is_some() {
                    return fallback_packet_entities(buf);
                }
                let Some(slice) = read_bytes_slice(buf, &mut pos) else {
                    return fallback_packet_entities(buf);
                };
                entity_data = Some(slice);
            }
            1 | 4 | 5 | 6 | 8 | 9 | 10 | 11 | 12 | 16 | 17 | 20 | 21 => {
                if wt != 0 || read_varint(buf, &mut pos).is_none() {
                    return fallback_packet_entities(buf);
                }
            }
            13 | 15 | 19 | 23 | 999 => {
                if wt != 2 || skip_field(buf, &mut pos, 2).is_none() {
                    return fallback_packet_entities(buf);
                }
            }
            22 => {
                if (wt != 0 && wt != 2) || skip_field(buf, &mut pos, wt).is_none() {
                    return fallback_packet_entities(buf);
                }
            }
            _ => {
                if skip_field(buf, &mut pos, wt).is_none() {
                    return fallback_packet_entities(buf);
                }
            }
        }
    }

    Ok(PacketEntitiesView {
        updated_entries,
        legacy_is_delta,
        entity_data: Cow::Borrowed(entity_data.unwrap_or(&[])),
    })
}

/// Extracts `CnetMsgTick.tick` (tag 1) without decoding unused tick telemetry fields.
#[inline]
pub(super) fn decode_net_tick(buf: &[u8]) -> Result<u32, prost::DecodeError> {
    let mut pos = 0;
    let mut tick: u32 = 0;
    while pos < buf.len() {
        let Some((tag, wt)) = read_key(buf, &mut pos) else {
            return fallback_net_tick(buf);
        };
        match tag {
            1 => {
                if wt != 0 {
                    return fallback_net_tick(buf);
                }
                let Some(v) = read_varint(buf, &mut pos) else {
                    return fallback_net_tick(buf);
                };
                let Ok(t) = u32::try_from(v) else {
                    return fallback_net_tick(buf);
                };
                tick = t;
            }
            4 | 5 | 7 | 8 | 9 | 10 | 12 | 13 => {
                if wt != 0 || read_varint(buf, &mut pos).is_none() {
                    return fallback_net_tick(buf);
                }
            }
            11 => {
                if wt != 2 {
                    return fallback_net_tick(buf);
                }
                let Some(slice) = read_bytes_slice(buf, &mut pos) else {
                    return fallback_net_tick(buf);
                };
                if std::str::from_utf8(slice).is_err() {
                    return fallback_net_tick(buf);
                }
            }
            _ => {
                if skip_field(buf, &mut pos, wt).is_none() {
                    return fallback_net_tick(buf);
                }
            }
        }
    }
    Ok(tick)
}

#[cfg(test)]
mod tests {
    use prost::Message;

    use super::*;
    use crate::proto::CsvcMsgServerInfo;

    fn encode_varint(mut v: u64, out: &mut Vec<u8>) {
        loop {
            let b = (v & 0x7F) as u8;
            v >>= 7;
            if v != 0 {
                out.push(b | 0x80);
            } else {
                out.push(b);
                break;
            }
        }
    }

    #[test]
    fn demo_packet_and_full_packet_match_prost() {
        let payloads: &[&[u8]] = &[b"", b"\x04\x01\x00", &[0xAB; 300]];
        for &payload in payloads {
            let pkt = CDemoPacket {
                data: (!payload.is_empty()).then(|| payload.to_vec()),
            };
            let encoded = pkt.encode_to_vec();
            let got = decode_demo_packet_data(&encoded).unwrap();
            assert_eq!(got.as_ref(), pkt.data());
            assert!(matches!(got, Cow::Borrowed(_)));
        }

        // Unknown fields of wire types 0, 1, 2, 5 + tag 3.
        let mut custom = Vec::new();
        encode_varint(1 << 3, &mut custom);
        encode_varint(42, &mut custom);
        encode_varint((2 << 3) | 1, &mut custom);
        custom.extend_from_slice(&0x0102_0304_0506_0708u64.to_le_bytes());
        encode_varint((3 << 3) | 2, &mut custom);
        encode_varint(4, &mut custom);
        custom.extend_from_slice(b"test");
        encode_varint((9 << 3) | 5, &mut custom);
        custom.extend_from_slice(&0xDEAD_BEEFu32.to_le_bytes());
        assert_eq!(decode_demo_packet_data(&custom).unwrap().as_ref(), b"test");

        // Repeated tag 3 falls back to prost (last-wins).
        let mut repeated = Vec::new();
        encode_varint((3 << 3) | 2, &mut repeated);
        encode_varint(3, &mut repeated);
        repeated.extend_from_slice(b"one");
        encode_varint((3 << 3) | 2, &mut repeated);
        encode_varint(3, &mut repeated);
        repeated.extend_from_slice(b"two");
        let got_rep = decode_demo_packet_data(&repeated).unwrap();
        assert_eq!(
            got_rep.as_ref(),
            CDemoPacket::decode(repeated.as_slice()).unwrap().data()
        );

        // CDemoFullPacket with non-empty unused string_table (tag 1) and packet (tag 2).
        let mut full = Vec::new();
        encode_varint((1 << 3) | 2, &mut full);
        encode_varint(6, &mut full);
        full.extend_from_slice(b"\x08\x01\x10\x02\x18\x03");
        let inner_pkt = CDemoPacket {
            data: Some(b"hello".to_vec()),
        }
        .encode_to_vec();
        encode_varint((2 << 3) | 2, &mut full);
        encode_varint(inner_pkt.len() as u64, &mut full);
        full.extend_from_slice(&inner_pkt);
        let full_got = decode_full_packet_data(&full).unwrap().unwrap();
        assert_eq!(full_got.as_ref(), b"hello");
        assert!(matches!(full_got, Cow::Borrowed(_)));

        // CDemoFullPacket without tag 2 returns None.
        let full_no_pkt = CDemoFullPacket::default().encode_to_vec();
        assert!(decode_full_packet_data(&full_no_pkt).unwrap().is_none());

        // Malformed inputs produce identical Err status to prost.
        for bad in [
            &[0x00][..],
            &[0x1A, 0x05, 0x01][..],
            &[0x18, 0x01][..],
            &[0x0B][..],
        ] {
            assert_eq!(
                decode_demo_packet_data(bad).is_err(),
                CDemoPacket::decode(bad).is_err()
            );
            assert_eq!(
                decode_full_packet_data(bad).is_err(),
                CDemoFullPacket::decode(bad).is_err()
            );
        }
    }

    #[test]
    fn packet_entities_and_net_tick_match_prost() {
        let msg = CsvcMsgPacketEntities {
            max_entries: Some(8192),
            updated_entries: Some(123),
            legacy_is_delta: Some(true),
            update_baseline: Some(false),
            baseline: Some(1),
            delta_from: Some(99),
            entity_data: Some(vec![1, 2, 3, 4, 5]),
            serialized_entities: Some(vec![9; 64]),
            ..Default::default()
        };
        let encoded = msg.encode_to_vec();
        let view = decode_packet_entities(&encoded).unwrap();
        assert_eq!(view.updated_entries, 123);
        assert!(view.legacy_is_delta);
        assert_eq!(view.entity_data.as_ref(), &[1, 2, 3, 4, 5]);
        assert!(matches!(view.entity_data, Cow::Borrowed(_)));

        // Wrong wire type, invalid UTF-8, and truncated cases match prost error semantics.
        for bad in [
            &[0x00][..],
            &[0x38, 0x01][..],       // tag 7 wrong wire type
            &[0x3A, 0x04, 0x01][..], // truncated tag 7
            &[0x12, 0x01, 0x00][..], // tag 2 wrong wire type
            &[0x0A, 0x01, 0x00][..], // unused tag 1 (max_entries) wrong wire type
            &[0x68, 0x01][..],       // unused tag 13 (serialized_entities) wrong wire type
        ] {
            assert_eq!(
                decode_packet_entities(bad).is_err(),
                CsvcMsgPacketEntities::decode(bad).is_err()
            );
        }

        // Negative updated_entries (10-byte sign-extended varint) matches prost.
        let mut neg_pe = Vec::new();
        encode_varint(2 << 3, &mut neg_pe);
        encode_varint((-1i64) as u64, &mut neg_pe);
        let neg_view = decode_packet_entities(&neg_pe).unwrap();
        assert_eq!(
            neg_view.updated_entries,
            CsvcMsgPacketEntities::decode(neg_pe.as_slice())
                .unwrap()
                .updated_entries()
        );
        assert_eq!(neg_view.updated_entries, -1);

        // Repeated tag 7 falls back to prost (last-wins).
        let mut rep_pe = Vec::new();
        encode_varint((7 << 3) | 2, &mut rep_pe);
        encode_varint(2, &mut rep_pe);
        rep_pe.extend_from_slice(&[1, 2]);
        encode_varint((7 << 3) | 2, &mut rep_pe);
        encode_varint(2, &mut rep_pe);
        rep_pe.extend_from_slice(&[3, 4]);
        let rep_view = decode_packet_entities(&rep_pe).unwrap();
        assert_eq!(rep_view.entity_data.as_ref(), &[3, 4]);

        // Truncated tag 1 (string_table) in CDemoFullPacket falls back to prost error.
        let mut trunc_full = Vec::new();
        encode_varint((1 << 3) | 2, &mut trunc_full);
        encode_varint(20, &mut trunc_full);
        trunc_full.extend_from_slice(&[1, 2, 3]);
        assert!(decode_full_packet_data(&trunc_full).is_err());

        let tick_msg = CnetMsgTick {
            tick: Some(512_345),
            host_computationtime: Some(100),
            expected_long_tick_reason: Some("ok".to_owned()),
            ..Default::default()
        };
        let tick_encoded = tick_msg.encode_to_vec();
        assert_eq!(decode_net_tick(&tick_encoded).unwrap(), 512_345);
        assert_eq!(decode_net_tick(&[]).unwrap(), 0);
        // Values above u32::MAX match prost's uint32 truncation semantics (0).
        let mut overflow_tick = Vec::new();
        encode_varint(1 << 3, &mut overflow_tick);
        encode_varint(u64::from(u32::MAX) + 1, &mut overflow_tick);
        assert_eq!(
            decode_net_tick(&overflow_tick).unwrap(),
            CnetMsgTick::decode(overflow_tick.as_slice())
                .unwrap()
                .tick()
        );

        // Wrong wire type on unused scalar tag 4 and invalid UTF-8 on string tag 11 match prost.
        for bad_tick in [&[0x22, 0x01, 0x00][..], &[0x5A, 0x01, 0xFF][..]] {
            assert!(decode_net_tick(bad_tick).is_err());
            assert!(CnetMsgTick::decode(bad_tick).is_err());
        }
        // Keep import used for sanity check of unrelated message.
        let _ = CsvcMsgServerInfo::default();
    }
}
