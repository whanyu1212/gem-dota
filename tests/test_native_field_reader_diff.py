"""Differential tests for the Rust field reader and entity state tree."""

from __future__ import annotations

import struct
from pathlib import Path

import pytest

from gem.binary.reader import BitReader, BufferReadError
from gem.errors import EntityStateError
from gem.proto.demo_pb2 import CDemoSendTables
from gem.proto.netmessages_pb2 import CSVCMsg_FlattenedSerializer
from gem.schema.field_reader import read_fields
from gem.schema.field_state import FieldState
from gem.schema.sendtable import parse_send_tables

_TRUNCATED = Path(__file__).parent / "fixtures" / "ti14_finals_g3_xg_vs_falcons_truncated.dem"


def _bits(value: int, width: int = 8) -> str:
    return f"{value:0{width}b}"[::-1]


def _wire(bits: str) -> bytes:
    return int(bits[::-1], 2).to_bytes((len(bits) + 7) // 8, "little")


def _varuint(value: int) -> bytes:
    result = bytearray()
    while value >= 0x80:
        result.append(value & 0x7F | 0x80)
        value >>= 7
    result.append(value)
    return bytes(result)


def _state_snapshot(state: FieldState) -> tuple:
    return (
        state._length,
        [
            _state_snapshot(value) if isinstance(value, FieldState) else value
            for value in state._state
        ],
    )


def _assert_field_tree(rust, python, path=()):
    assert type(rust) is type(python), f"field {path}: {rust!r} vs {python!r}"
    if isinstance(python, (tuple, list)):
        assert len(rust) == len(python), f"field {path}: different slot counts"
        for index, (rust_value, python_value) in enumerate(zip(rust, python, strict=True)):
            _assert_field_tree(rust_value, python_value, (*path, index))
    elif isinstance(python, float):
        # NaNs can have matching bits even though ordinary equality fails.
        assert struct.pack("<d", rust) == struct.pack("<d", python), (
            f"field {path}: {rust!r} vs {python!r}"
        )
    else:
        assert rust == python, f"field {path}: {rust!r} vs {python!r}"


def _aliases(aliases) -> list[tuple[str, int, int, float, float]]:
    return [
        (alias.name, alias.bit_count, alias.encode_flags, alias.min_value, alias.max_value)
        for alias in aliases
    ]


@pytest.fixture
def field_reader_schemas(native_schema):
    flattened = CSVCMsg_FlattenedSerializer(
        symbols=["Test", "Nested", "CUtlVector< int32 >", "CBodyComponent*", "uint32", "m_Value"],
        serializers=[
            {"serializer_name_sym": 0, "fields_index": [0, 1, 2]},
            {"serializer_name_sym": 1, "fields_index": [2]},
        ],
        fields=[
            {"var_type_sym": 2, "var_name_sym": 5},
            {"var_type_sym": 3, "var_name_sym": 5, "field_serializer_name_sym": 1},
            {"var_type_sym": 4, "var_name_sym": 5},
        ],
    ).SerializeToString()
    data = CDemoSendTables(data=_varuint(len(flattened)) + flattened).SerializeToString()
    return parse_send_tables(data)["Test"], native_schema.parse_send_tables(data)


def _compare_update(native_schema, schemas, python_state, rust_state, wire):
    python_schema, rust_schema = schemas
    python_reader = BitReader(wire)
    rust_reader = native_schema.BitReader(wire)
    python_reader.read_bits(3)
    rust_reader.read_bits(3)
    read_fields(python_reader, python_schema, python_state)
    rust_state.read_fields(rust_reader, rust_schema, "Test")
    _assert_field_tree(rust_state.snapshot(), _state_snapshot(python_state))
    assert rust_state.updated_paths() == [list(path) for path in python_state._updated_paths]
    assert rust_reader.rem_bits() == python_reader.rem_bits()


def test_native_state_growth_and_trim(native_schema, field_reader_schemas):
    python_state, rust_state = FieldState(), native_schema.FieldState()
    # Length, two elements, fixed table presence and child, then a root scalar.
    paths = "0" + "110110001101" + "0" + "110011" + "110110001101" + "110011" + "10"
    values = _bits(2) + _bits(18) + _bits(22) + "1" + _bits(9) + _bits(0x96) + _bits(1)
    _compare_update(
        native_schema, field_reader_schemas, python_state, rust_state, _wire("000" + paths + values)
    )
    assert rust_state.get([0, 1]) == 11
    assert rust_state.get([1]) is True
    assert rust_state.get([2]) == 150

    # Drop the elements on shrink, and preserve the fixed table on a false flag.
    shrink = _wire("000" + "0010" + _bits(0) + "0")
    _compare_update(native_schema, field_reader_schemas, python_state, rust_state, shrink)
    assert rust_state.get([0]) == 0
    assert rust_state.get([0, 1]) is None
    assert rust_state.get([1, 0]) == 9

    # Grow the physical node through a sparse element write, without reviving stale elements.
    sparse = _wire(
        "000" + "0" + "110110001100101" + "0001" + _bits(65, 17) + "10" + _bits(17) + _bits(24)
    )
    _compare_update(native_schema, field_reader_schemas, python_state, rust_state, sparse)
    assert rust_state.get([0, 65]) == 12
    assert rust_state.get([0, 0]) is None


@pytest.mark.parametrize("with_finish", [False, True])
def test_native_partial_field_update(native_schema, field_reader_schemas, with_finish):
    python_schema, rust_schema = field_reader_schemas
    python_state, rust_state = FieldState(), native_schema.FieldState()
    wire = b"\x00" if not with_finish else _wire("0111010" + _bits(2) + "1")
    python_reader = BitReader(wire)
    rust_reader = native_schema.BitReader(wire)
    with pytest.raises(BufferReadError):
        read_fields(python_reader, python_schema, python_state)
    with pytest.raises(EOFError):
        rust_state.read_fields(rust_reader, rust_schema, "Test")
    _assert_field_tree(rust_state.snapshot(), _state_snapshot(python_state))
    assert rust_state.updated_paths() == (
        None
        if python_state._updated_paths is None
        else [list(path) for path in python_state._updated_paths]
    )
    assert rust_reader.rem_bits() == python_reader.rem_bits()


def test_native_oversized_array_length(native_schema, field_reader_schemas):
    python_schema, rust_schema = field_reader_schemas
    state, native = FieldState(), native_schema.FieldState()
    data = _wire("010" + "".join(_bits(byte) for byte in _varuint(4097)))
    python_reader, rust_reader = BitReader(data), native_schema.BitReader(data)
    with pytest.raises(EntityStateError, match="exceeds the maximum of 4096"):
        read_fields(python_reader, python_schema, state)
    with pytest.raises(ValueError, match="exceeds the maximum of 4096"):
        native.read_fields(rust_reader, rust_schema, "Test")
    assert native.updated_paths() == [[0]]
    _assert_field_tree(native.snapshot(), _state_snapshot(state))
    assert rust_reader.rem_bits() == python_reader.rem_bits()


@pytest.mark.parametrize(
    "replay_path",
    [
        _TRUNCATED,
        pytest.param(
            _TRUNCATED.parent / "opendota" / "8974053011.dem",
            marks=[pytest.mark.integration, pytest.mark.slow],
        ),
        pytest.param(
            _TRUNCATED.parent / "opendota" / "9101479361.dem",
            marks=[pytest.mark.integration, pytest.mark.slow],
        ),
    ],
    ids=["ti14", "patch-741", "patch-742"],
)
def test_native_replay_field_updates(native_schema, monkeypatch, replay_path):
    import gem.parser as parser
    import gem.state.entities as entities

    if not replay_path.is_file():
        pytest.skip("replay fixture unavailable")
    reference_parser = parser.ReplayParser(replay_path)
    rust_schema = None
    checked = 0
    serializers = set()
    apply_reference = entities.read_fields

    def capture_send_tables(data, game_build=0, aliases=()):
        nonlocal rust_schema
        rust_schema = native_schema.parse_send_tables(data, game_build, _aliases(aliases))
        return parse_send_tables(data, game_build, aliases)

    def compare_delta(reader, serializer, state):
        nonlocal checked
        if checked < 1000:
            assert rust_schema is not None
            python_copy = BitReader(reader._buf)
            python_copy._pos = reader._pos
            python_copy._bit_val = reader._bit_val
            python_copy._bit_count = reader._bit_count
            python_state = FieldState()
            read_fields(python_copy, serializer, python_state)

            rust_reader = native_schema.BitReader(reader._buf)
            offset = len(reader._buf) * 8 - reader.rem_bits()
            rust_reader.skip_bytes(offset // 8)
            rust_reader.read_bits(offset % 8)
            rust_state = native_schema.FieldState()
            rust_state.read_fields(rust_reader, rust_schema, serializer.name)
            assert rust_state.updated_paths() == [
                list(path) for path in python_state._updated_paths
            ]
            _assert_field_tree(rust_state.snapshot(), _state_snapshot(python_state))
            assert rust_reader.rem_bits() == python_copy.rem_bits()
            serializers.add(serializer.name)
            checked += 1
            if checked == 1000:
                reference_parser.stop_after_tick(reference_parser.tick)
        return apply_reference(reader, serializer, state)

    monkeypatch.setattr(parser, "parse_send_tables", capture_send_tables)
    monkeypatch.setattr(entities, "read_fields", compare_delta)
    reference_parser.parse()
    assert checked == 1000
    assert len(serializers) > 10
