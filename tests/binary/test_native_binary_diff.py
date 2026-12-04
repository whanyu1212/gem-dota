"""Differential tests comparing Python gem.binary against Rust _gem_native."""

from __future__ import annotations

import os
import random
import struct
from pathlib import Path

import pytest

from gem._native import NATIVE_AVAILABLE
from gem.binary.packet import read_inner_messages as py_read_inner_messages
from gem.binary.reader import BitReader as PyBitReader, BufferReadError
from gem.binary.stream import DemoStream as PyDemoStream
from gem.errors import TruncatedReplayError
from gem.proto.demo_pb2 import CDemoFullPacket, CDemoPacket

REPO_ROOT = Path(__file__).resolve().parents[2]
TRUNCATED_FIXTURE = REPO_ROOT / "tests" / "fixtures" / "ti14_finals_g3_xg_vs_falcons_truncated.dem"

pytestmark = pytest.mark.skipif(
    not NATIVE_AVAILABLE and os.environ.get("GEM_REQUIRE_NATIVE") != "1",
    reason="native extension not installed",
)


def _pack_varuint32(value: int) -> bytes:
    out = bytearray()
    while True:
        bits = value & 0x7F
        value >>= 7
        if value:
            out.append(bits | 0x80)
        else:
            out.append(bits)
            break
    return bytes(out)


def _build_dem(messages: list[tuple[int, int, bytes]]) -> bytes:
    buf = bytearray(b"PBDEMS2\x00" + b"\x00" * 8)
    for cmd, tick, payload in messages:
        buf += _pack_varuint32(cmd)
        buf += _pack_varuint32(tick)
        buf += _pack_varuint32(len(payload))
        buf += payload
    return bytes(buf)


def test_native_module_present_when_required() -> None:
    """Fail loudly under GEM_REQUIRE_NATIVE=1 if _gem_native is missing."""
    assert NATIVE_AVAILABLE is True


@pytest.mark.parametrize("prefix", [b"\x80\x80\x80\x80", b"\xff\xff\xff\xff", b"\xfe\xff\xff\xff"])
def test_varint32_matches_python_across_all_fifth_bytes(prefix: bytes) -> None:
    """Match Valve/Python 5-byte varint32 wrap semantics bit-for-bit."""
    import _gem_native

    for last in range(256):
        data = prefix + bytes((last,))
        assert _gem_native.BitReader(data).read_varuint32() == PyBitReader(data).read_varuint32()
        assert _gem_native.BitReader(data).read_varint32() == PyBitReader(data).read_varint32()


def test_bitreader_randomized_mixed_operations_match_python() -> None:
    """Exercise mixed bit, byte, varint, float, coord, angle, normal, and peek/skip ops."""
    import _gem_native

    rng = random.Random(20261204)
    buf = bytes(rng.getrandbits(8) for _ in range(4096))
    py = PyBitReader(buf)
    rs = _gem_native.BitReader(buf)

    for _ in range(400):
        if py.rem_bits() < 128:
            break
        op = rng.choice(
            [
                "bits",
                "bool",
                "bytes",
                "skip_bytes",
                "bits_as_bytes",
                "le32",
                "le64",
                "vu32",
                "vi32",
                "vu64",
                "vi64",
                "ubit",
                "ubit_fp",
                "float",
                "coord",
                "angle",
                "normal",
                "normal3",
                "peek_skip",
            ]
        )
        if op == "bits":
            n = rng.randint(0, 32)
            assert rs.read_bits(n) == py.read_bits(n)
        elif op == "bool":
            assert rs.read_boolean() == py.read_boolean()
        elif op == "bytes":
            n = rng.randint(0, 15)
            assert rs.read_bytes(n) == py.read_bytes(n)
        elif op == "skip_bytes":
            n = rng.randint(0, 15)
            rs.skip_bytes(n)
            py.read_bytes(n)
        elif op == "bits_as_bytes":
            n = rng.randint(0, 40)
            assert rs.read_bits_as_bytes(n) == py.read_bits_as_bytes(n)
        elif op == "le32":
            assert rs.read_le_uint32() == py.read_le_uint32()
        elif op == "le64":
            assert rs.read_le_uint64() == py.read_le_uint64()
        elif op in ("vu32", "vi32", "vu64", "vi64"):
            try:
                py_val = getattr(
                    py,
                    {
                        "vu32": "read_varuint32",
                        "vi32": "read_varint32",
                        "vu64": "read_varuint64",
                        "vi64": "read_varint64",
                    }[op],
                )()
            except OverflowError:
                with pytest.raises(OverflowError):
                    getattr(
                        rs,
                        {
                            "vu32": "read_varuint32",
                            "vi32": "read_varint32",
                            "vu64": "read_varuint64",
                            "vi64": "read_varint64",
                        }[op],
                    )()
            else:
                rs_val = getattr(
                    rs,
                    {
                        "vu32": "read_varuint32",
                        "vi32": "read_varint32",
                        "vu64": "read_varuint64",
                        "vi64": "read_varint64",
                    }[op],
                )()
                assert rs_val == py_val
        elif op == "ubit":
            assert rs.read_ubit_var() == py.read_ubit_var()
        elif op == "ubit_fp":
            assert rs.read_ubit_var_fp() == py.read_ubit_var_fp()
        elif op == "float":
            py_f = py.read_float()
            rs_f = rs.read_float()
            assert struct.pack("<f", rs_f) == struct.pack("<f", py_f)
        elif op == "coord":
            assert rs.read_coord() == pytest.approx(py.read_coord(), abs=0.0, rel=0.0)
        elif op == "angle":
            n = rng.randint(1, 16)
            assert rs.read_angle(n) == pytest.approx(py.read_angle(n), abs=1e-12)
        elif op == "normal":
            assert rs.read_normal() == pytest.approx(py.read_normal(), abs=1e-12)
        elif op == "normal3":
            assert rs.read_3bit_normal() == pytest.approx(py.read_3bit_normal(), abs=1e-12)
        elif op == "peek_skip":
            n = rng.randint(0, 24)
            assert rs.peek_bits(n) == py.peek_bits(n)
            skip = rng.randint(0, n)
            rs.skip_bits(skip)
            py.skip_bits(skip)

        assert rs.rem_bits() == py.rem_bits()
        assert rs.position() == py.position()


def test_bitreader_strings_and_eof_errors_match_python() -> None:
    """Match string decoding (including lossy UTF-8) and EOF errors."""
    import _gem_native

    data = b"npc_dota_hero_axe\x00\xffbad\x00"
    py = PyBitReader(data)
    rs = _gem_native.BitReader(data)
    assert rs.read_string() == py.read_string() == "npc_dota_hero_axe"
    assert rs.read_string() == py.read_string()
    assert rs.rem_bits() == py.rem_bits() == 0

    with pytest.raises(BufferReadError):
        py.read_bits(1)
    with pytest.raises(EOFError):
        rs.read_bits(1)


def test_demostream_snappy_and_errors_match_python() -> None:
    """Match DemoStream Snappy decompression, pregame tick normalization, and errors."""
    import _gem_native

    snappy = pytest.importorskip("snappy")
    payload = b"snappy-payload-" * 64
    compressed = snappy.compress(payload)
    dem = _build_dem([(1 | 64, 0xFFFFFFFF, compressed), (7, 42, b"plain")])

    assert list(_gem_native.DemoStream.from_bytes(dem)) == list(PyDemoStream(dem))

    bad_magic = b"BADMAGIC" + b"\x00" * 8
    with pytest.raises(ValueError):
        _gem_native.DemoStream.from_bytes(bad_magic)

    corrupt = _build_dem([(1 | 64, 0, b"corrupt-snappy")])
    with pytest.raises(ValueError):
        list(_gem_native.DemoStream.from_bytes(corrupt))


def test_committed_fixture_outer_and_inner_frames_match_python() -> None:
    """Match Python byte-for-byte on every outer frame and inner message of the truncated fixture."""
    import _gem_native

    py_frames: list[tuple[int, int, bytes]] = []
    with PyDemoStream(TRUNCATED_FIXTURE) as py_stream, pytest.raises(TruncatedReplayError):
        for frame in py_stream:
            py_frames.append(frame)

    rs_frames: list[tuple[int, int, bytes]] = []
    rs_stream = _gem_native.DemoStream.from_path(str(TRUNCATED_FIXTURE))
    try:
        with pytest.raises(EOFError):
            for frame in rs_stream:
                rs_frames.append(frame)
    finally:
        rs_stream.close()

    assert rs_frames == py_frames
    assert len(rs_frames) == 1205

    keep_types = {4, 44, 45, 55, 554}
    inner_count = 0
    for _, msg_type, data in rs_frames:
        if msg_type in (7, 8):
            pkt = CDemoPacket()
            pkt.ParseFromString(data)
            blob = pkt.data
        elif msg_type == 13:
            fp = CDemoFullPacket()
            fp.ParseFromString(data)
            blob = fp.packet.data
        else:
            continue

        py_inner = py_read_inner_messages(blob)
        rs_inner = _gem_native.read_inner_messages(blob)
        assert rs_inner == py_inner
        inner_count += len(rs_inner)

        py_filtered = [msg for msg in py_inner if msg[0] in keep_types]
        rs_filtered = _gem_native.read_inner_messages(blob, keep_types)
        assert rs_filtered == py_filtered

    assert inner_count == 40467


def test_malformed_bounds_and_fused_stream() -> None:
    import _gem_native

    with pytest.raises(EOFError):
        _gem_native.read_inner_messages(b"\x04\xff\xff\xff\xff\x0f")

    with pytest.raises(EOFError):
        _gem_native.BitReader(b"\x01").read_bytes(1 << 40)

    with pytest.raises(EOFError):
        _gem_native.BitReader(b"\x01").read_bits_as_bytes(1 << 40)

    skip64 = _gem_native.BitReader(bytes(range(1, 10)))
    assert skip64.peek_bits(1) == 1
    skip64.skip_bits(64)
    assert skip64.read_bits(8) == 9

    rs_stream = _gem_native.DemoStream.from_path(str(TRUNCATED_FIXTURE))
    try:
        with pytest.raises(EOFError):
            for _ in rs_stream:
                pass
        with pytest.raises(StopIteration):
            next(rs_stream)
    finally:
        rs_stream.close()
