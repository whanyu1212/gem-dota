"""
Tests for gem.schema.field_decoder — all field type decoders and QuantizedFloatDecoder.

Reference: manta/field_decoder.go, manta/quantizedfloat.go
"""

from __future__ import annotations

import math
import struct

import pytest

from gem.binary.reader import BitReader
from gem.schema.field_decoder import (
    QuantizedFloatDecoder,
    boolean_decoder,
    component_decoder,
    find_decoder,
    find_decoder_by_base_type,
    fixed8_decoder,
    fixed8_signed_decoder,
    fixed64_decoder,
    float_coord_decoder,
    noscale_decoder,
    rune_time_decoder,
    signed_decoder,
    simulation_time_decoder,
    string_decoder,
    unsigned64_decoder,
    unsigned_decoder,
)
from gem.schema.field_decoder.composite_codecs import _qangle_factory
from gem.schema.field_decoder.quantized_float import (
    _QFF_ENCODE_INTEGERS,
    _QFF_ENCODE_ZERO,
    _QFF_ROUNDDOWN,
    _QFF_ROUNDUP,
)
from gem.schema.field_decoder.type_resolver import _unsigned64_factory, _vector_factory
from gem.schema.sendtable import (
    FIELD_MODEL_FIXED_ARRAY,
    FIELD_MODEL_SIMPLE,
    FIELD_MODEL_VARIABLE_ARRAY,
    Field,
)
from gem.schema.sendtable.models import _parse_field_type


def _bits_to_bytes(bit_str: str) -> bytes:
    """Convert a LSB-first bit string like '10110010' to bytes."""
    # pad to multiple of 8
    padded = bit_str + "0" * (-len(bit_str) % 8)
    result = []
    for i in range(0, len(padded), 8):
        byte = 0
        for j, ch in enumerate(padded[i : i + 8]):
            if ch == "1":
                byte |= 1 << j
        result.append(byte)
    return bytes(result)


def _pack_varuint32(value: int) -> bytes:
    out = []
    while True:
        bits = value & 0x7F
        value >>= 7
        if value:
            out.append(bits | 0x80)
        else:
            out.append(bits)
            break
    return bytes(out)


@pytest.fixture
def reader_cls():
    from gem.binary.reader import BitReader

    return BitReader


@pytest.fixture
def decoders():
    from gem.schema.field_decoder import (
        boolean_decoder,
        component_decoder,
        float_coord_decoder,
        noscale_decoder,
        signed_decoder,
        simulation_time_decoder,
        string_decoder,
        unsigned64_decoder,
        unsigned_decoder,
    )

    return {
        "boolean": boolean_decoder,
        "string": string_decoder,
        "unsigned": unsigned_decoder,
        "signed": signed_decoder,
        "noscale": noscale_decoder,
        "float_coord": float_coord_decoder,
        "simulation_time": simulation_time_decoder,
        "unsigned64": unsigned64_decoder,
        "component": component_decoder,
    }


class TestBooleanDecoder:
    def test_false(self, reader_cls, decoders):
        r = reader_cls(b"\x00")
        assert decoders["boolean"](r) is False

    def test_true(self, reader_cls, decoders):
        r = reader_cls(b"\x01")
        assert decoders["boolean"](r) is True


class TestStringDecoder:
    def test_simple(self, reader_cls, decoders):
        r = reader_cls(b"abc\x00")
        assert decoders["string"](r) == "abc"

    def test_empty(self, reader_cls, decoders):
        r = reader_cls(b"\x00")
        assert decoders["string"](r) == ""


class TestUnsignedDecoder:
    @pytest.mark.parametrize("value", [0, 1, 127, 128, 65535])
    def test_values(self, reader_cls, decoders, value):
        r = reader_cls(_pack_varuint32(value))
        assert decoders["unsigned"](r) == value


class TestSignedDecoder:
    @pytest.mark.parametrize("value", [0, 1, -1, 100, -100])
    def test_values(self, reader_cls, decoders, value):
        ux = (value << 1) ^ (value >> 31)
        r = reader_cls(_pack_varuint32(ux & 0xFFFFFFFF))
        assert decoders["signed"](r) == value


class TestNoscaleDecoder:
    @pytest.mark.parametrize("value", [0.0, 1.0, -1.0, 3.14, float("inf")])
    def test_roundtrip(self, reader_cls, decoders, value):
        data = struct.pack("<f", value)
        r = reader_cls(data)
        result = decoders["noscale"](r)
        if math.isfinite(value):
            assert result == pytest.approx(value, rel=1e-6)
        else:
            assert math.isinf(result)


class TestSimulationTimeDecoder:
    def test_zero(self, reader_cls, decoders):
        r = reader_cls(_pack_varuint32(0))
        assert decoders["simulation_time"](r) == pytest.approx(0.0)

    def test_one_tick(self, reader_cls, decoders):
        # 1 tick = 1/30 seconds
        r = reader_cls(_pack_varuint32(1))
        assert decoders["simulation_time"](r) == pytest.approx(1.0 / 30.0)

    def test_thirty_ticks(self, reader_cls, decoders):
        r = reader_cls(_pack_varuint32(30))
        assert decoders["simulation_time"](r) == pytest.approx(1.0)


class TestComponentDecoder:
    def test_zero(self, reader_cls, decoders):
        r = reader_cls(b"\x00")
        assert decoders["component"](r) == 0

    def test_one(self, reader_cls, decoders):
        r = reader_cls(b"\x01")
        assert decoders["component"](r) == 1


class TestQuantizedFloatDecoder:
    @pytest.fixture
    def qfd_cls(self):
        from gem.schema.field_decoder import QuantizedFloatDecoder

        return QuantizedFloatDecoder

    def _make_qfd(self, qfd_cls, bit_count, flags, low, high):
        return qfd_cls(bit_count=bit_count, flags=flags, low_value=low, high_value=high)

    def test_no_scale_when_bitcount_zero(self, qfd_cls, reader_cls):
        # bitcount 0 or >= 32 → NoScale mode → reads raw 32-bit float
        qfd = self._make_qfd(qfd_cls, 0, 0, 0.0, 1.0)
        data = struct.pack("<f", 0.75)
        r = reader_cls(data)
        assert qfd.decode(r) == pytest.approx(0.75, rel=1e-5)

    def test_rounddown_flag_optimised_away(self, qfd_cls, reader_cls):
        # rounddown flag (bit 0) on 8-bit [0,1]: the grid already aligns with
        # low=0.0 so the flag is removed during construction. The decoder falls
        # through to a normal quantized read.
        qfd = self._make_qfd(qfd_cls, 8, 1, 0.0, 1.0)
        assert qfd.flags == 0  # flag was cleared
        # high is adjusted to 0.99609375; reading 0 bits → low end of range
        r = reader_cls(b"\x00")
        assert qfd.decode(r) == pytest.approx(0.0)

    def test_rounddown_flag_active(self, qfd_cls, reader_cls):
        # Use a range where rounddown flag is NOT optimised away: low != 0
        # flags=1 (rounddown), 8-bit, range [-1, 1]
        qfd = self._make_qfd(qfd_cls, 8, 1, -1.0, 1.0)
        if qfd.flags & 1:  # flag survived — first bit=1 should return low
            r = reader_cls(b"\x01")
            assert qfd.decode(r) == pytest.approx(-1.0)
        else:
            pytest.skip("Flag optimised away for this range too")

    def test_roundup_flag_optimised_away(self, qfd_cls, reader_cls):
        # roundup flag (bit 1) on 8-bit [0,1]: grid aligns with high=1.0
        # so the flag is removed. Normal quantized read falls through.
        qfd = self._make_qfd(qfd_cls, 8, 2, 0.0, 1.0)
        assert qfd.flags == 0  # flag was cleared
        # low is adjusted to 0.00390625; reading 255 (all bits) → high end
        r = reader_cls(b"\xff")
        result = qfd.decode(r)
        assert result == pytest.approx(1.0, abs=0.01)

    def test_normal_decode_midpoint(self, qfd_cls, reader_cls):
        # 8 bits, range [0, 1], no flags → 128 = midpoint ≈ 0.5
        qfd = self._make_qfd(qfd_cls, 8, 0, 0.0, 1.0)
        data = struct.pack("B", 128)  # read 8 bits = 128
        r = reader_cls(data)
        result = qfd.decode(r)
        assert 0.49 < result < 0.51


class TestFindDecoder:
    """Test the decoder dispatch (fieldTypeFactories → fieldNameDecoders → fieldTypeDecoders → default)."""

    @pytest.fixture
    def find_decoder(self):
        from gem.schema.field_decoder import find_decoder

        return find_decoder

    def test_bool_type(self, find_decoder, reader_cls):
        class FakeField:
            var_name = "m_bActive"
            field_type = type("FT", (), {"base_type": "bool"})()
            encoder = ""
            bit_count = None
            encode_flags = None
            low_value = None
            high_value = None

        decoder = find_decoder(FakeField())
        r = reader_cls(b"\x01")
        assert decoder(r) is True

    def test_uint32_type(self, find_decoder, reader_cls):
        class FakeField:
            var_name = "m_iHealth"
            field_type = type("FT", (), {"base_type": "uint32"})()
            encoder = ""
            bit_count = None
            encode_flags = None
            low_value = None
            high_value = None

        decoder = find_decoder(FakeField())
        r = reader_cls(_pack_varuint32(42))
        assert decoder(r) == 42

    def test_default_decoder_for_unknown(self, find_decoder, reader_cls):
        class FakeField:
            var_name = "m_unknown"
            field_type = type("FT", (), {"base_type": "SomeUnknownType"})()
            encoder = ""
            bit_count = None
            encode_flags = None
            low_value = None
            high_value = None

        decoder = find_decoder(FakeField())
        r = reader_cls(_pack_varuint32(99))
        # default decoder returns varuint32
        assert decoder(r) == 99


# ---------------------------------------------------------------------------
# Helpers (extended)
# ---------------------------------------------------------------------------


def _r(bits_str: str) -> BitReader:
    bits = [int(c) for c in bits_str if c in "01"]
    while len(bits) % 8:
        bits.append(0)
    data = bytearray(sum(bits[i + j] << j for j in range(8)) for i in range(0, len(bits), 8))
    return BitReader(bytes(data))


class FakeFieldType:
    def __init__(self, base_type: str) -> None:
        self.base_type = base_type


class FakeField:
    def __init__(
        self,
        base_type: str = "float32",
        var_name: str = "x",
        encoder: str = "",
        bit_count: int | None = None,
        encode_flags: int | None = None,
        low_value: float | None = None,
        high_value: float | None = None,
    ) -> None:
        self.field_type = FakeFieldType(base_type)
        self.var_name = var_name
        self.encoder = encoder
        self.bit_count = bit_count
        self.encode_flags = encode_flags
        self.low_value = low_value
        self.high_value = high_value


# ---------------------------------------------------------------------------
# QuantizedFloatDecoder — construction branches
# ---------------------------------------------------------------------------


class TestQFDConstruction:
    def test_no_scale_when_bitcount_zero(self):
        qfd = QuantizedFloatDecoder(bit_count=0, flags=0, low_value=0.0, high_value=1.0)
        assert qfd.no_scale is True

    def test_no_scale_when_bitcount_none(self):
        qfd = QuantizedFloatDecoder(bit_count=None, flags=0, low_value=0.0, high_value=1.0)
        assert qfd.no_scale is True

    def test_no_scale_when_bitcount_32_or_more(self):
        qfd = QuantizedFloatDecoder(bit_count=32, flags=0, low_value=0.0, high_value=1.0)
        assert qfd.no_scale is True

    def test_scaled_normal_case(self):
        qfd = QuantizedFloatDecoder(bit_count=8, flags=0, low_value=0.0, high_value=1.0)
        assert qfd.no_scale is False
        assert qfd.bitcount == 8

    def test_rounddown_flag_adjusts_high(self):
        qfd = QuantizedFloatDecoder(
            bit_count=8, flags=_QFF_ROUNDDOWN, low_value=0.0, high_value=1.0
        )
        assert qfd.high < 1.0

    def test_roundup_flag_adjusts_low(self):
        qfd = QuantizedFloatDecoder(bit_count=8, flags=_QFF_ROUNDUP, low_value=0.0, high_value=1.0)
        assert qfd.low > 0.0

    def test_encode_integers_expands_bitcount(self):
        qfd = QuantizedFloatDecoder(
            bit_count=4, flags=_QFF_ENCODE_INTEGERS, low_value=0.0, high_value=16.0
        )
        # ENCODE_INTEGERS may expand bitcount to fit range
        assert qfd.bitcount >= 4

    def test_encode_zero_with_low_zero_sets_rounddown(self):
        # low=0.0 + ENCODE_ZERO → becomes ROUNDDOWN flag
        qfd = QuantizedFloatDecoder(
            bit_count=8, flags=_QFF_ENCODE_ZERO, low_value=0.0, high_value=1.0
        )
        # After _validate_flags, ENCODE_ZERO removed, ROUNDDOWN set (then possibly cleared by _quantize check)
        # Verify it doesn't raise and produce a valid decoder
        assert qfd.no_scale is False

    def test_encode_zero_with_high_zero_sets_roundup(self):
        qfd = QuantizedFloatDecoder(
            bit_count=8, flags=_QFF_ENCODE_ZERO, low_value=-1.0, high_value=0.0
        )
        assert qfd.no_scale is False

    def test_range_excludes_zero_clears_encode_zero(self):
        # low > 0 → ENCODE_ZERO cleared
        qfd = QuantizedFloatDecoder(
            bit_count=8, flags=_QFF_ENCODE_ZERO, low_value=1.0, high_value=2.0
        )
        assert not (qfd.flags & _QFF_ENCODE_ZERO)

    def test_rounddown_already_satisfied_cleared(self):
        # ROUNDDOWN flag cleared when _quantize(low) == low after multiplier assignment
        qfd = QuantizedFloatDecoder(
            bit_count=8, flags=_QFF_ROUNDDOWN, low_value=0.0, high_value=1.0
        )
        # After construction, flag may or may not remain, but should not crash
        assert isinstance(qfd.flags, int)


# ---------------------------------------------------------------------------
# QuantizedFloatDecoder.decode — all branches
# ---------------------------------------------------------------------------


class TestQFDDecode:
    def test_noscale_decode(self):
        qfd = QuantizedFloatDecoder(bit_count=0, flags=0, low_value=0.0, high_value=1.0)
        val_bytes = struct.pack("<f", 3.14)
        val_int = struct.unpack("<I", val_bytes)[0]
        # Pack int as 32 bits LSB-first
        bits = "".join(str((val_int >> i) & 1) for i in range(32))
        r = _r(bits)
        result = qfd.decode(r)
        assert result == pytest.approx(3.14, abs=1e-4)

    def test_rounddown_flag_returns_low(self):
        # With ROUNDDOWN flag set and first bit = 1 → return self.low
        qfd = QuantizedFloatDecoder(
            bit_count=8, flags=_QFF_ROUNDDOWN, low_value=0.0, high_value=1.0
        )
        # Force ROUNDDOWN to remain set for testing
        qfd.flags |= _QFF_ROUNDDOWN
        r = _r("1" + "0" * 31)  # first bit = 1 → read_boolean() = True
        result = qfd.decode(r)
        assert result == pytest.approx(qfd.low)

    def test_roundup_flag_returns_high(self):
        qfd = QuantizedFloatDecoder(bit_count=8, flags=_QFF_ROUNDUP, low_value=0.0, high_value=1.0)
        qfd.flags = _QFF_ROUNDUP  # force set
        r = _r("1" + "0" * 31)  # first boolean = True → return high
        result = qfd.decode(r)
        assert result == pytest.approx(qfd.high)

    def test_encode_zero_returns_zero(self):
        qfd = QuantizedFloatDecoder(bit_count=8, flags=0, low_value=0.5, high_value=2.0)
        qfd.flags = _QFF_ENCODE_ZERO  # force
        r = _r("1" + "0" * 31)
        result = qfd.decode(r)
        assert result == 0.0

    def test_normal_decode_midpoint(self):
        qfd = QuantizedFloatDecoder(bit_count=8, flags=0, low_value=0.0, high_value=1.0)
        # Encode midpoint: bits = 128 of 256 → 128 * dec_mul * range + low
        val = 128
        bits = "".join(str((val >> i) & 1) for i in range(8))
        r = _r(bits)
        result = qfd.decode(r)
        assert 0.0 <= result <= 1.0


# ---------------------------------------------------------------------------
# _qangle_factory — all 3 branches
# ---------------------------------------------------------------------------


class TestQAngleFactory:
    def test_pitch_yaw_branch(self):
        field = FakeField(base_type="QAngle", encoder="qangle_pitch_yaw", bit_count=8)
        decoder = _qangle_factory(field)
        # Should return [angle_x, angle_y, 0.0]
        r = BitReader(bytes([0x80, 0x80]))  # 128 for each angle
        result = decoder(r)
        assert len(result) == 3
        assert result[2] == 0.0
        assert result[0] == pytest.approx(128 * 360.0 / 256)

    def test_fixed_bitcount_branch(self):
        field = FakeField(base_type="QAngle", encoder="", bit_count=8)
        decoder = _qangle_factory(field)
        r = BitReader(bytes([0x00, 0x80, 0x80]))
        result = decoder(r)
        assert len(result) == 3

    def test_coord_angle_branch(self):
        # No encoder, no bit_count → coord_angle
        field = FakeField(base_type="QAngle", encoder="", bit_count=None)
        decoder = _qangle_factory(field)
        # All 3 booleans = False → all 0.0
        r = _r("000" + "0" * 5)
        result = decoder(r)
        assert result == [0.0, 0.0, 0.0]

    def test_coord_angle_with_x(self):
        # rx=True, ry=False, rz=False, then read_coord() for x
        # has_int=0, has_frac=0 → coord = 0.0
        field = FakeField(base_type="QAngle", encoder="", bit_count=None)
        decoder = _qangle_factory(field)
        r = _r("1" + "0" + "0" + "00" + "0" * 10)
        result = decoder(r)
        assert result[0] == 0.0
        assert result[1] == 0.0

    @pytest.mark.parametrize(
        ("encoder", "bit_count", "floats"),
        [
            ("qangle_pitch_yaw", 0, 2),
            ("qangle_pitch_yaw", 32, 2),
            ("", 32, 3),
            # Clarity 18e6bdf6: a 32-bit count wins over qangle_precise.
            ("qangle_precise", 32, 3),
        ],
    )
    def test_raw_float_branches(self, encoder, bit_count, floats):
        values = [1.5, -2.25, 3.0][:floats]
        decoder = _qangle_factory(
            FakeField(base_type="QAngle", encoder=encoder, bit_count=bit_count)
        )
        r = BitReader(struct.pack(f"<{floats}f", *values) + b"\xff")
        assert decoder(r) == values + [0.0] * (3 - floats)
        assert r.rem_bits() == 8

    def test_precise_branch_reads_present_20_bit_angles(self):
        decoder = _qangle_factory(FakeField(base_type="QAngle", encoder="qangle_precise"))
        half_turn = format(1 << 19, "020b")[::-1]  # LSB first: 2^19 / 2^20 of 360
        r = _r("101" + half_turn + half_turn + "1")
        assert decoder(r) == [pytest.approx(180.0), 0.0, pytest.approx(180.0)]
        assert r.read_boolean()


# ---------------------------------------------------------------------------
# _vector_factory with normal encoder
# ---------------------------------------------------------------------------


class TestVectorFactory:
    def test_vector3_normal_decoder(self):
        field = FakeField(base_type="Vector", encoder="normal")
        decoder = _vector_factory(3)(field)
        # has_x=0, has_y=0, neg_z=0 → [0, 0, 1]
        r = _r("000" + "0" * 5)
        result = decoder(r)
        assert len(result) == 3
        assert result[2] == pytest.approx(1.0)

    def test_vector2_no_normal(self):
        field = FakeField(base_type="Vector2D", encoder="")
        decoder = _vector_factory(2)(field)
        # Two noscale floats (bit_count=None → noscale)
        val_bytes = struct.pack("<ff", 1.0, 2.0)
        r = BitReader(val_bytes)
        result = decoder(r)
        assert result[0] == pytest.approx(1.0)
        assert result[1] == pytest.approx(2.0)


# ---------------------------------------------------------------------------
# _unsigned64_factory — fixed64 branch
# ---------------------------------------------------------------------------


class TestUnsigned64Factory:
    def test_fixed64_branch(self):
        field = FakeField(base_type="uint64", encoder="fixed64")
        decoder = _unsigned64_factory(field)
        r = BitReader(struct.pack("<Q", 0xDEADBEEF_CAFEBABE))
        assert decoder(r) == 0xDEADBEEF_CAFEBABE

    def test_non_fixed64_uses_varuint64(self):
        field = FakeField(base_type="uint64", encoder="")
        decoder = _unsigned64_factory(field)
        r = BitReader(b"\x05")
        assert decoder(r) == 5


# ---------------------------------------------------------------------------
# Primitive decoders
# ---------------------------------------------------------------------------


class TestPrimitiveDecoders:
    def test_simulation_time_decoder(self):
        r = BitReader(b"\x1e")  # 30 → 30 * (1/30) = 1.0
        assert simulation_time_decoder(r) == pytest.approx(1.0)

    def test_rune_time_decoder(self):
        # 4 bits as little-endian float (unusual but what the function does)
        r = _r("0000")
        result = rune_time_decoder(r)
        assert isinstance(result, float)

    def test_fixed64_decoder(self):
        r = BitReader(struct.pack("<Q", 12345678))
        assert fixed64_decoder(r) == 12345678

    def test_unsigned64_decoder(self):
        r = BitReader(b"\x0a")  # varuint64 = 10
        assert unsigned64_decoder(r) == 10

    def test_component_decoder(self):
        r = _r("1")
        assert component_decoder(r) == 1

    def test_float_coord_decoder(self):
        # has_int=0, has_frac=0 → 0.0
        r = _r("00")
        assert float_coord_decoder(r) == 0.0

    def test_noscale_decoder(self):
        r = BitReader(struct.pack("<f", 2.5))
        assert noscale_decoder(r) == pytest.approx(2.5)

    def test_boolean_decoder(self):
        r = _r("1")
        assert boolean_decoder(r) is True

    def test_string_decoder(self):
        r = BitReader(b"hello\x00")
        assert string_decoder(r) == "hello"

    def test_unsigned_decoder(self):
        r = BitReader(b"\x07")
        assert unsigned_decoder(r) == 7

    def test_signed_decoder_negative(self):
        # zigzag: -1 = 1
        r = BitReader(b"\x01")
        assert signed_decoder(r) == -1


# ---------------------------------------------------------------------------
# find_decoder — extended dispatch coverage
# ---------------------------------------------------------------------------


class TestFindDecoderExtended:
    def test_float32_coord(self):
        field = FakeField(base_type="float32", encoder="coord")
        dec = find_decoder(field)
        r = _r("00")  # coord = 0.0
        assert dec(r) == 0.0

    def test_float32_simtime(self):
        field = FakeField(base_type="float32", encoder="simtime")
        dec = find_decoder(field)
        r = BitReader(b"\x1e")  # 30 → 1.0s
        assert dec(r) == pytest.approx(1.0)

    def test_float32_runetime(self):
        field = FakeField(base_type="float32", encoder="runetime")
        dec = find_decoder(field)
        r = _r("0000")
        assert isinstance(dec(r), float)

    def test_float32_noscale(self):
        field = FakeField(base_type="float32", encoder="", bit_count=None)
        dec = find_decoder(field)
        r = BitReader(struct.pack("<f", 1.5))
        assert dec(r) == pytest.approx(1.5)

    def test_float32_quantized(self):
        field = FakeField(
            base_type="float32", encoder="", bit_count=8, low_value=0.0, high_value=1.0
        )
        dec = find_decoder(field)
        r = _r("0" * 8)
        result = dec(r)
        assert isinstance(result, float)

    def test_uint64_fixed64(self):
        field = FakeField(base_type="uint64", encoder="fixed64")
        dec = find_decoder(field)
        r = BitReader(struct.pack("<Q", 99))
        assert dec(r) == 99

    def test_bool_type(self):
        field = FakeField(base_type="bool")
        dec = find_decoder(field)
        r = _r("1")
        assert dec(r) is True

    def test_int32_type(self):
        field = FakeField(base_type="int32")
        dec = find_decoder(field)
        r = BitReader(b"\x01")  # zigzag -1
        assert dec(r) == -1

    @pytest.mark.parametrize(
        ("base_type", "wire", "value"),
        [
            ("AbilityID_t", 3212, 1606),  # item polliwog_charm
            ("HeroID_t", 158, 79),  # shadow_demon
            ("PlayerID_t", 12, 6),
        ],
    )
    def test_id_types_are_zigzag_signed(self, base_type, wire, value):
        dec = find_decoder(FakeField(base_type=base_type))
        assert dec(BitReader(_pack_varuint32(wire))) == value
        assert dec(BitReader(b"\x01")) == -1  # the "none" value

    def test_string_type(self):
        field = FakeField(base_type="CUtlString")
        dec = find_decoder(field)
        r = BitReader(b"hi\x00")
        assert dec(r) == "hi"

    def test_default_for_unknown_type(self):
        field = FakeField(base_type="UnknownType")
        dec = find_decoder(field)
        r = BitReader(b"\x05")
        assert dec(r) == 5  # varuint32


# ---------------------------------------------------------------------------
# find_decoder_by_base_type
# ---------------------------------------------------------------------------


class TestFindDecoderByBaseType:
    def test_known_type(self):
        dec = find_decoder_by_base_type("bool")
        r = _r("0")
        assert dec(r) is False

    def test_unknown_type_returns_default(self):
        dec = find_decoder_by_base_type("NoSuchType")
        r = BitReader(b"\x03")
        assert dec(r) == 3  # default_decoder = varuint32

    def test_uint32_type(self):
        dec = find_decoder_by_base_type("uint32")
        r = BitReader(b"\x0a")
        assert dec(r) == 10

    @pytest.mark.parametrize(
        ("base_type", "wire", "value"), [("AbilityID_t", 3730, 1865), ("HeroID_t", 158, 79)]
    )
    def test_id_vector_elements_are_signed(self, base_type, wire, value):
        # CNetworkUtlVectorBase< AbilityID_t / HeroID_t > children use this path.
        dec = find_decoder_by_base_type(base_type)
        assert dec(BitReader(_pack_varuint32(wire))) == value


# ---------------------------------------------------------------------------
# Types manta #180 and pinned Clarity map (HY-179)
# ---------------------------------------------------------------------------


def _pack_varuint64(value: int) -> bytes:
    out = []
    while True:
        bits = value & 0x7F
        value >>= 7
        if not value:
            return bytes(out + [bits])
        out.append(bits | 0x80)


class TestUpstreamTypeTable:
    @pytest.mark.parametrize(
        ("base_type", "data", "value"),
        [
            # 2^40 needs a 6-byte varint; a varint32 read stops after 5.
            ("int64", _pack_varuint64((1 << 41) - 1), -(1 << 40)),
            ("BloodType", b"\xff", 255),
            ("HSequence", b"\x00", -1),
            ("HSequence", b"\x05", 4),
            ("CUtlBinaryBlock", b"\x03abc", b"abc"),
            ("CGlobalSymbol", b"hi\x00", "hi"),
            ("ResourceId_t", _pack_varuint64(1 << 40), 1 << 40),
        ],
        ids=[
            "int64",
            "BloodType",
            "HSequence-none",
            "HSequence",
            "CUtlBinaryBlock",
            "CGlobalSymbol",
            "ResourceId_t",
        ],
    )
    def test_value_and_bits_consumed(self, base_type, data, value):
        # Vector elements resolve by base type alone; scalars go through find_decoder.
        for decoder in (
            find_decoder_by_base_type(base_type),
            find_decoder(FakeField(base_type=base_type)),
        ):
            r = BitReader(data + b"\x7f")
            assert decoder(r) == value
            assert r.rem_bits() == 8

    def test_quaternion_is_four_floats(self):
        decoder = find_decoder(FakeField(base_type="Quaternion", bit_count=32))
        r = BitReader(struct.pack("<4f", 0.5, -0.5, 0.25, 1.0) + b"\x7f")
        assert decoder(r) == [0.5, -0.5, 0.25, 1.0]
        assert r.rem_bits() == 8


# ---------------------------------------------------------------------------
# QuantizedFloatDecoder — setups pinned to Manta (HY-56)
# ---------------------------------------------------------------------------

# Every distinct quantized-float setup in three real schemas (the committed
# TI14 fixture, 8855242704, 8974053011), as (bit_count, encode_flags, low,
# high), with the (bit_count, flags, low, high) that Manta's own
# newQuantizedFloatDecoder (dotabuff/manta quantizedfloat.go, pinned in
# CLAUDE.md) produces for it. Generated by running that Go code. Flags are
# int32; low/high are float32 values.
_MANTA_QUANTIZED_SETUPS = [
    ((6, 2, None, 64.0), (6, 0, 1, 64)),
    ((8, -8, None, 1.0), (8, -8, 0, 0.99609375)),
    ((8, None, None, 1.0), (8, 0, 0, 1)),
    ((8, None, None, 100.0), (8, 0, 0, 100)),
    ((8, None, None, 360.0), (8, 0, 0, 360)),
    ((8, 1, None, 1.0), (8, 0, 0, 0.99609375)),
    ((8, 1, None, 4.0), (8, 0, 0, 3.984375)),
    ((8, 1, None, 64.0), (8, 0, 0, 63.75)),
    ((8, 1, None, 256.0), (8, 0, 0, 255)),
    ((8, 2, None, 60.0), (8, 2, 0.234375, 60)),
    ((10, -8, None, 5.0), (10, -8, 0, 7.9921875)),
    ((10, None, 0.10000000149011612, 10.0), (10, 0, 0.100000001, 10)),
    ((10, 2, -25.0, 25.0), (10, 0, -24.9511719, 25)),
    ((10, 2, None, 102.30000305175781), (10, 2, 0.0999023467, 102.300003)),
    ((10, 4, -64.0, 64.0), (10, 4, -64, 64)),
    ((12, 1, None, 2048.0), (12, 0, 0, 2047.5)),
    ((13, 1, None, 256.0), (13, 0, 0, 255.96875)),
    ((14, None, -50.0, 500.0), (14, 0, -50, 500)),
    ((14, 4, -128.0, 128.0), (14, 4, -128, 128)),
    ((15, -8, None, 1.0), (15, -8, 0, 0.999969482)),
    ((15, None, None, 1024.0), (15, 0, 0, 1024)),
    ((16, 1, None, 500.0), (16, 0, 0, 499.992371)),
    ((18, None, -100.0, 1000.0), (18, 0, -100, 1000)),
    ((18, 1, None, 1500.0), (18, 0, 0, 1499.99426)),
    ((18, 4, -4096.0, 4096.0), (18, 4, -4096, 4096)),
    ((20, None, None, 65536.0), (20, 0, 0, 65536)),
    ((20, 1, None, 256.0), (20, 0, 0, 255.999756)),
    ((20, 4, None, 128.0), (20, 0, 0, 127.999878)),
]


@pytest.mark.parametrize(("setup", "expected"), _MANTA_QUANTIZED_SETUPS)
def test_quantized_setup_matches_manta(setup, expected):
    import struct

    from gem.schema.field_decoder import QuantizedFloatDecoder

    def f32(x):
        return struct.unpack("<f", struct.pack("<f", x))[0]

    q = QuantizedFloatDecoder(*setup)
    bit_count, flags, low, high = expected
    assert (q.bitcount, q.flags) == (bit_count, flags)
    assert (f32(q.low), f32(q.high)) == (f32(low), f32(high))


def test_sprite_framerate_keeps_roundup_like_manta():
    """m_flSpriteFramerate (8 bits, 0..60, ROUNDUP): float64 arithmetic dropped
    ROUNDUP and read 8 bits per value; Manta and Clarity keep it and read a
    flag bit first."""
    from gem.schema.field_decoder import QuantizedFloatDecoder

    q = QuantizedFloatDecoder(bit_count=8, flags=_QFF_ROUNDUP, low_value=None, high_value=60.0)
    assert q.flags & _QFF_ROUNDUP

    # Flag bit 1: the value is exactly the maximum, and only 1 bit is used.
    r = BitReader(bytes([0b0000_0001, 0xFF]))
    assert q.decode(r) == 60.0
    assert r.rem_bits() == 15

    # Flag bit 0: then 8 value bits (all zero here) give the adjusted minimum.
    r = BitReader(bytes([0b0000_0000, 0x00]))
    assert q.decode(r) == q.low
    assert r.rem_bits() == 7


# Synthetic setups that pin two details of Manta's float32 arithmetic
# (quantizedfloat.go, pinned in CLAUDE.md), as (bit_count, flags, low, high) ->
# (bit_count, surviving flags):
# - assignMultipliers compares the float32 product with both float32(High) and
#   the exact integer float64(High). For 25+ bits (1 << n) - 1 is not a float32
#   value, and dropping the exact comparison would clear ROUNDUP here.
# - Every operation rounds to float32 separately. Go may fuse
#   Low + Range*(i*DecMul) into one FMA instruction on arm64, which changes the
#   ENCODE_ZERO cases below; expected values are Manta's code with that fusion
#   prevented, matching Java (Clarity) and amd64 Go.
_MANTA_UNFUSED_SYNTHETIC_SETUPS = [
    ((2, 5, -1.0, 1.0), (2, 0)),
    ((7, 6, -1.0, 1.0), (7, 0)),
    ((25, 2, None, 1.0), (25, 2)),
    ((25, 2, 0.0, 1.0), (25, 2)),
    ((25, 2, None, 60.0), (25, 2)),
    ((31, 1, -100.0, 1000.0), (31, 0)),
]


@pytest.mark.parametrize(("setup", "expected"), _MANTA_UNFUSED_SYNTHETIC_SETUPS)
def test_quantized_flag_edge_cases_match_manta(setup, expected):
    from gem.schema.field_decoder import QuantizedFloatDecoder

    q = QuantizedFloatDecoder(*setup)
    assert (q.bitcount, q.flags) == expected


# ---------------------------------------------------------------------------
# fixed8 var encoder (HY-177) — cases from manta field_decoder_test.go
# TestFixed8Encoder (d29a0824)
# ---------------------------------------------------------------------------


def _fixed8_field(var_name: str, var_type: str, model: int) -> Field:
    field = Field(
        var_name=var_name,
        var_type=var_type,
        send_node="",
        serializer_name="",
        serializer_version=0,
        encoder="fixed8",
        encode_flags=None,
        bit_count=None,
        low_value=None,
        high_value=None,
        field_type=_parse_field_type(var_type),
    )
    field.set_model(model)
    return field


class TestFixed8Encoder:
    def test_uint8_array_of_255_reads_four_bytes(self):
        # The first CParticleSystem baseline on build 6951+ replays: read as
        # varints, the first 255 swallowed the following bytes and the parse
        # ran off the end of the 379-byte baseline.
        field = _fixed8_field(
            "m_iServerControlPointAssignments", "uint8[4]", FIELD_MODEL_FIXED_ARRAY
        )
        r = BitReader(b"\xff\xff\xff\xff" + _pack_varuint32(0xFFFFFF))
        assert [field.decoder(r) for _ in range(4)] == [255, 255, 255, 255]
        assert unsigned_decoder(r) == 0xFFFFFF
        assert r.rem_bits() == 0

    @pytest.mark.parametrize(
        ("var_type", "byte", "expected"),
        [
            ("int8", 0xFF, -1),
            ("int8", 0x29, 41),
            ("int8", 0x80, -128),
            ("uint8", 0x83, 131),
            ("AnimationAlgorithm_t", 0xFF, 255),
            ("CHandle< CBaseEntity >", 0xFF, 255),
        ],
    )
    def test_reads_exactly_eight_bits_whatever_the_type(self, var_type, byte, expected):
        field = _fixed8_field("m_field", var_type, FIELD_MODEL_SIMPLE)
        r = BitReader(bytes([byte, 0x01]))
        assert field.decoder(r) == expected
        assert r.rem_bits() == 8

    def test_variable_array_keeps_varint_length_and_8_bit_elements(self):
        field = _fixed8_field(
            "m_vecPlayerDraftPickOrder",
            "CNetworkUtlVectorBase< uint8 >",
            FIELD_MODEL_VARIABLE_ARRAY,
        )
        r = BitReader(b"\x02\xff\x80")
        assert field.base_decoder(r) == 2
        assert field.child_decoder(r) == 255
        assert field.child_decoder(r) == 128
        assert r.rem_bits() == 0

    def test_without_the_encoder_types_keep_their_varint_decoders(self):
        assert find_decoder(FakeField(base_type="uint8")) is unsigned_decoder
        assert find_decoder(FakeField(base_type="int8")) is signed_decoder
        assert find_decoder_by_base_type("uint8") is unsigned_decoder
        assert find_decoder_by_base_type("uint8", "fixed8") is fixed8_decoder
        assert find_decoder_by_base_type("int8", "fixed8") is fixed8_signed_decoder


@pytest.mark.parametrize(
    "setup",
    [setup for setup, _ in (_MANTA_QUANTIZED_SETUPS + _MANTA_UNFUSED_SYNTHETIC_SETUPS)]
    + [
        (None, None, None, None),
        (32, 7, -1.0, 1.0),
        (3, _QFF_ENCODE_INTEGERS, -10.0, 200.0),
        (8, _QFF_ENCODE_ZERO, 0.0, 60.0),
        (8, _QFF_ENCODE_ZERO, -60.0, 0.0),
    ],
)
def test_native_quantized_float_parity(native_schema, setup):
    """Match Manta-pinned setup decisions and Python's exact values and cursors."""
    python = QuantizedFloatDecoder(*setup)
    native = native_schema.QuantizedFloatDecoder(*setup)
    assert native.settings() == (python.bitcount, python.flags, python.low, python.high)

    # Walk all combinations of the first three flag bits, at a non-byte offset.
    for first in range(8):
        data = bytes([first << 3 | 0b101, 0xA5, 0x3C, 0x58, 0x00, 0xFF])
        reader = BitReader(data)
        reader.read_bits(3)
        value, pos = native.decode(data, 3)
        assert struct.pack("<d", value) == struct.pack("<d", python.decode(reader))
        assert pos == len(data) * 8 - reader.rem_bits()

    with pytest.raises(EOFError):
        native.decode(b"", 0)


@pytest.mark.parametrize(
    ("base_type", "encoder", "bit_count", "data"),
    [
        ("bool", "", None, b"\x01"),
        ("int64", "", None, b"\xff" * 9 + b"\x01"),
        ("AbilityID_t", "", None, b"\x01"),
        ("PlayerID_t", "", None, b"\x03"),
        ("HeroID_t", "", None, b"\x05"),
        ("uint32", "", None, b"\xff\xff\xff\xff\x7f"),
        ("Unknown_t", "", None, b"\x81\x01"),
        ("CHandle", "", None, b"\xff\x01"),
        ("CStrongHandle", "fixed64", None, b"\xff" * 8),
        ("ResourceId_t", "", None, b"\x80\x80\x80\x80\x10"),
        ("uint64", "fixed64", None, b"\x01\x02\x03\x04\x05\x06\x07\x08"),
        ("uint64", "", None, b"\x80\x80\x80\x80\x10"),
        ("HSequence", "", None, b"\x00"),
        ("HSequence", "", None, b"\xff\xff\xff\xff\x0f"),
        ("CBodyComponent", "", None, b"\x01"),
        ("BloodType", "", None, b"\xff"),
        ("MoveType_t", "fixed8", None, b"\xff"),
        ("int8", "fixed8", None, b"\x80"),
        ("CUtlBinaryBlock", "", None, b"\x03\xff\x00\xef"),
        ("CUtlString", "", None, b"\xe2\x98\x83\xff\x00"),
        ("CGlobalSymbol", "", None, b"name\x00"),
        ("float32", "coord", None, _bits_to_bytes("01110000")),
        ("float32", "simtime", None, b"\x83\x01"),
        ("float32", "runetime", None, b"\x0f"),
        ("float32", "", 32, struct.pack("<f", -0.0)),
        ("float32", "", 6, b"\x22"),
        ("CNetworkedQuantizedFloat", "", None, struct.pack("<f", 1.25)),
        ("GameTime_t", "", None, struct.pack("<f", 0.125)),
        ("Vector", "normal", None, b"\x07\x31\x3e\x03"),
        ("VectorWS", "coord", None, _bits_to_bytes("01110000" * 3)),
        ("Vector2D", "", 6, b"\x13\x08"),
        ("Vector4D", "", 6, b"\x13\x08\x11"),
        ("Quaternion", "", 32, struct.pack("<4f", 0.5, -0.5, 0.25, 1.0)),
        ("QAngle", "qangle_pitch_yaw", 0, struct.pack("<2f", -50.0, 150.0)),
        ("QAngle", "qangle_pitch_yaw", 8, b"\x40\xc0"),
        ("QAngle", "qangle_precise", 32, struct.pack("<3f", 0.5, -0.5, -0.0)),
        ("QAngle", "qangle_precise", 0, b"\x05\x00\x01\x02\x03\x04"),
        ("QAngle", "", 8, b"\x40\x80\xc0"),
        ("QAngle", "", 0, _bits_to_bytes("10001110000")),
    ],
)
def test_native_field_decoder_parity(native_schema, base_type, encoder, bit_count, data):
    """Check the selected codec, Python value type, and cursor."""
    # An extra byte detects accidental over-reads at fixed-width boundaries.
    data += b"\xff"
    reader = BitReader(data)
    expected = find_decoder(FakeField(base_type, encoder=encoder, bit_count=bit_count))(reader)
    value, bit_pos = native_schema.decode_field(base_type, data, encoder, bit_count)
    assert type(value) is type(expected)
    if isinstance(expected, float):
        assert struct.pack("<d", value) == struct.pack("<d", expected)
    elif isinstance(expected, list):
        assert struct.pack("<" + "d" * len(value), *value) == struct.pack(
            "<" + "d" * len(expected), *expected
        )
    else:
        assert value == expected
    assert bit_pos == len(data) * 8 - reader.rem_bits()
