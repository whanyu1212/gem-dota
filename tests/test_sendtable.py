"""
Tests for gem.schema.sendtable — send table parsing, FieldType, Field, Serializer.

Reference: manta/sendtable.go, manta/field.go, manta/field_type.go
"""

import pytest


def _pack_varuint32(value: int) -> bytes:
    out = bytearray()
    while value >= 0x80:
        out.append((value & 0x7F) | 0x80)
        value >>= 7
    out.append(value)
    return bytes(out)


def _wrap_flattened_serializer(flattened: object) -> bytes:
    from gem.proto.demo_pb2 import CDemoSendTables

    payload = flattened.SerializeToString()
    return CDemoSendTables(data=_pack_varuint32(len(payload)) + payload).SerializeToString()


# ---------------------------------------------------------------------------
# FieldType parsing
# ---------------------------------------------------------------------------


class TestFieldTypeParsing:
    @pytest.fixture
    def parse(self):
        from gem.schema.sendtable.models import _parse_field_type

        return _parse_field_type

    def test_simple_type(self, parse):
        ft = parse("uint32")
        assert ft.base_type == "uint32"
        assert ft.generic_type is None
        assert not ft.pointer
        assert ft.count == 0

    def test_fixed_array_numeric_count(self, parse):
        ft = parse("CHandle[24]")
        assert ft.base_type == "CHandle"
        assert ft.count == 24

    def test_fixed_array_named_count(self, parse):
        ft = parse("CHandle[MAX_ITEM_STOCKS]")
        assert ft.base_type == "CHandle"
        assert ft.count == 8

    def test_pointer_type(self, parse):
        ft = parse("CBodyComponent*")
        assert ft.base_type == "CBodyComponent"
        assert ft.pointer is True

    def test_generic_type(self, parse):
        ft = parse("CUtlVector< int32 >")
        assert ft.base_type == "CUtlVector"
        assert ft.generic_type is not None
        assert ft.generic_type.base_type == "int32"

    def test_str_roundtrip_simple(self, parse):
        assert str(parse("uint32")) == "uint32"

    def test_str_roundtrip_array(self, parse):
        ft = parse("CHandle[24]")
        assert "CHandle" in str(ft)
        assert "24" in str(ft)

    def test_str_roundtrip_generic_and_pointer(self, parse):
        assert str(parse("CUtlVector< int32 >")) == "CUtlVector<int32>"
        assert str(parse("CBodyComponent*")) == "CBodyComponent*"

    def test_unknown_named_count_defaults_to_1024(self, parse):
        ft = parse("SomeType[SOME_UNKNOWN_CONSTANT]")
        assert ft.count == 1024

    def test_invalid_type_raises_value_error(self, parse):
        with pytest.raises(ValueError, match="Cannot parse field type"):
            parse("")


# ---------------------------------------------------------------------------
# Field model determination
# ---------------------------------------------------------------------------


class TestFieldModel:
    @pytest.fixture
    def field_cls(self):
        from gem.schema.sendtable import Field, FieldType

        return Field, FieldType

    def test_simple_model(self, field_cls):
        Field, FieldType = field_cls
        from gem.schema.sendtable import FIELD_MODEL_SIMPLE

        f = Field(
            var_name="m_iHealth",
            var_type="uint32",
            send_node="",
            serializer_name="",
            serializer_version=0,
            encoder="",
            encode_flags=None,
            bit_count=None,
            low_value=None,
            high_value=None,
        )
        f.field_type = FieldType("uint32")
        f.set_model(FIELD_MODEL_SIMPLE)
        assert f.model_name() == "simple"
        assert f.decoder is not None

    def test_fixed_array_model(self, field_cls):
        Field, FieldType = field_cls
        from gem.schema.sendtable import FIELD_MODEL_FIXED_ARRAY

        f = Field(
            var_name="m_hAbilities",
            var_type="CHandle[24]",
            send_node="",
            serializer_name="",
            serializer_version=0,
            encoder="",
            encode_flags=None,
            bit_count=None,
            low_value=None,
            high_value=None,
        )
        f.field_type = FieldType("CHandle", count=24)
        f.set_model(FIELD_MODEL_FIXED_ARRAY)
        assert f.model_name() == "fixed-array"
        assert f.decoder is not None

    def test_variable_array_model(self, field_cls):
        Field, FieldType = field_cls
        from gem.schema.sendtable import FIELD_MODEL_VARIABLE_ARRAY

        f = Field(
            var_name="m_vecItems",
            var_type="CUtlVector< uint32 >",
            send_node="",
            serializer_name="",
            serializer_version=0,
            encoder="",
            encode_flags=None,
            bit_count=None,
            low_value=None,
            high_value=None,
        )
        inner = FieldType("uint32")
        f.field_type = FieldType("CUtlVector", generic_type=inner)
        f.set_model(FIELD_MODEL_VARIABLE_ARRAY)
        assert f.model_name() == "variable-array"
        assert f.base_decoder is not None
        assert f.child_decoder is not None

    def test_fixed_table_model(self, field_cls):
        Field, FieldType = field_cls
        from gem.schema.sendtable import FIELD_MODEL_FIXED_TABLE

        f = Field(
            var_name="m_pEntity",
            var_type="CEntityIdentity",
            send_node="",
            serializer_name="CEntityIdentity",
            serializer_version=0,
            encoder="",
            encode_flags=None,
            bit_count=None,
            low_value=None,
            high_value=None,
        )
        f.field_type = FieldType("CEntityIdentity", pointer=True)
        f.set_model(FIELD_MODEL_FIXED_TABLE)
        assert f.model_name() == "fixed-table"
        assert f.base_decoder is not None

    def test_variable_array_without_generic_raises(self, field_cls):
        Field, FieldType = field_cls
        from gem.schema.sendtable import FIELD_MODEL_VARIABLE_ARRAY

        f = Field(
            var_name="m_vecItems",
            var_type="CUtlVector",
            send_node="",
            serializer_name="",
            serializer_version=0,
            encoder="",
            encode_flags=None,
            bit_count=None,
            low_value=None,
            high_value=None,
        )
        f.field_type = FieldType("CUtlVector")

        with pytest.raises(ValueError, match="has no generic type"):
            f.set_model(FIELD_MODEL_VARIABLE_ARRAY)

    def test_unknown_model_raises(self, field_cls):
        Field, FieldType = field_cls

        f = Field(
            var_name="m_iHealth",
            var_type="uint32",
            send_node="",
            serializer_name="",
            serializer_version=0,
            encoder="",
            encode_flags=None,
            bit_count=None,
            low_value=None,
            high_value=None,
        )
        f.field_type = FieldType("uint32")

        with pytest.raises(ValueError, match="unknown field model 999"):
            f.set_model(999)


# ---------------------------------------------------------------------------
# Field patches
# ---------------------------------------------------------------------------


class TestFieldPatches:
    @pytest.fixture
    def patch_list(self):
        from gem.schema.sendtable.patches import _FIELD_PATCHES

        return _FIELD_PATCHES

    def test_always_on_patch_applies_at_any_build(self, patch_list):
        always_on = [p for p in patch_list if p.min_build == 0 and p.max_build == 0]
        assert len(always_on) > 0
        for p in always_on:
            assert p.should_apply(0)
            assert p.should_apply(9999)

    def test_range_patch_applies_within_range(self, patch_list):
        ranged = [p for p in patch_list if p.max_build > 0]
        assert len(ranged) > 0
        for p in ranged:
            assert p.should_apply(p.min_build)
            assert p.should_apply(p.max_build)
            assert not p.should_apply(p.max_build + 1)

    def test_simtime_patch_sets_encoder(self, patch_list):
        from gem.schema.sendtable import Field, FieldType

        always_on = next(p for p in patch_list if p.min_build == 0 and p.max_build == 0)
        f = Field(
            var_name="m_flSimulationTime",
            var_type="float32",
            send_node="",
            serializer_name="",
            serializer_version=0,
            encoder="",
            encode_flags=None,
            bit_count=None,
            low_value=None,
            high_value=None,
        )
        f.field_type = FieldType("float32")
        always_on.patch(f)
        assert f.encoder == "simtime"

    def test_pre991_patch_sets_normal_encoder(self, patch_list):
        from gem.schema.sendtable import Field, FieldType

        pre991 = next(p for p in patch_list if p.min_build == 0 and p.max_build == 990)
        f = Field(
            var_name="m_vecLadderNormal",
            var_type="Vector",
            send_node="",
            serializer_name="",
            serializer_version=0,
            encoder="",
            encode_flags=None,
            bit_count=None,
            low_value=None,
            high_value=None,
        )
        f.field_type = FieldType("Vector")

        pre991.patch(f)

        assert f.encoder == "normal"

    def test_1016_1027_patch_sets_fixed64_encoder(self, patch_list):
        from gem.schema.sendtable import Field, FieldType

        patch = next(p for p in patch_list if p.min_build == 1016 and p.max_build == 1027)
        f = Field(
            var_name="m_iPlayerSteamID",
            var_type="uint64",
            send_node="",
            serializer_name="",
            serializer_version=0,
            encoder="",
            encode_flags=None,
            bit_count=None,
            low_value=None,
            high_value=None,
        )
        f.field_type = FieldType("uint64")

        patch.patch(f)

        assert f.encoder == "fixed64"


# ---------------------------------------------------------------------------
# parse_send_tables — integration against a real truncated fixture
# ---------------------------------------------------------------------------


class TestParseSendTables:
    def test_symbol_none_returns_empty_string(self):
        from gem.schema.sendtable.parser import _symbol

        assert _symbol(["Serializer"], None, "optional") == ""

    def test_empty_inner_payload_raises_buffer_read_error(self):
        from gem.binary.reader import BufferReadError
        from gem.proto.demo_pb2 import CDemoSendTables
        from gem.schema.sendtable import parse_send_tables

        payload = CDemoSendTables(data=b"").SerializeToString()

        with pytest.raises(BufferReadError):
            parse_send_tables(payload)

    def test_declared_inner_payload_size_larger_than_buffer_raises(self):
        from gem.binary.reader import BufferReadError
        from gem.proto.demo_pb2 import CDemoSendTables
        from gem.schema.sendtable import parse_send_tables

        payload = CDemoSendTables(data=_pack_varuint32(4) + b"\x00").SerializeToString()

        with pytest.raises(BufferReadError):
            parse_send_tables(payload)

    def test_invalid_outer_protobuf_raises_value_error(self):
        from gem.schema.sendtable import parse_send_tables

        with pytest.raises(ValueError, match="invalid CDemoSendTables payload"):
            parse_send_tables(b"\xff")

    def test_invalid_inner_protobuf_raises_value_error(self):
        from gem.proto.demo_pb2 import CDemoSendTables
        from gem.schema.sendtable import parse_send_tables

        payload = CDemoSendTables(data=_pack_varuint32(1) + b"\xff").SerializeToString()

        with pytest.raises(ValueError, match="invalid CSVCMsg_FlattenedSerializer payload"):
            parse_send_tables(payload)

    def test_invalid_serializer_symbol_index_raises_value_error(self):
        from gem.proto.netmessages_pb2 import CSVCMsg_FlattenedSerializer
        from gem.schema.sendtable import parse_send_tables

        flattened = CSVCMsg_FlattenedSerializer(
            symbols=["OnlySymbol"],
            serializers=[{"serializer_name_sym": 3, "serializer_version": 1}],
        )

        with pytest.raises(ValueError, match="invalid symbol index 3"):
            parse_send_tables(_wrap_flattened_serializer(flattened))

    def test_invalid_field_index_raises_value_error(self):
        from gem.proto.netmessages_pb2 import CSVCMsg_FlattenedSerializer
        from gem.schema.sendtable import parse_send_tables

        flattened = CSVCMsg_FlattenedSerializer(
            symbols=["Serializer"],
            serializers=[{"serializer_name_sym": 0, "serializer_version": 1, "fields_index": [0]}],
        )

        with pytest.raises(ValueError, match="invalid field index 0"):
            parse_send_tables(_wrap_flattened_serializer(flattened))

    def test_unresolved_serializer_reference_raises_value_error(self):
        from gem.proto.netmessages_pb2 import CSVCMsg_FlattenedSerializer
        from gem.schema.sendtable import parse_send_tables

        flattened = CSVCMsg_FlattenedSerializer(
            symbols=["Serializer", "Missing", "Missing*", "m_missing"],
            serializers=[{"serializer_name_sym": 0, "serializer_version": 1, "fields_index": [0]}],
            fields=[
                {
                    "var_type_sym": 2,
                    "var_name_sym": 3,
                    "field_serializer_name_sym": 1,
                    "field_serializer_version": 1,
                }
            ],
        )

        with pytest.raises(ValueError, match="unresolved serializer reference 'Missing'"):
            parse_send_tables(_wrap_flattened_serializer(flattened))

    def test_variable_array_without_generic_raises_value_error(self):
        from gem.proto.netmessages_pb2 import CSVCMsg_FlattenedSerializer
        from gem.schema.sendtable import parse_send_tables

        flattened = CSVCMsg_FlattenedSerializer(
            symbols=["Serializer", "CUtlVector", "m_vecItems"],
            serializers=[{"serializer_name_sym": 0, "serializer_version": 1, "fields_index": [0]}],
            fields=[{"var_type_sym": 1, "var_name_sym": 2}],
        )

        with pytest.raises(ValueError, match="has no generic type"):
            parse_send_tables(_wrap_flattened_serializer(flattened))

    def test_forward_serializer_reference_resolves(self):
        from gem.proto.netmessages_pb2 import CSVCMsg_FlattenedSerializer
        from gem.schema.sendtable import FIELD_MODEL_FIXED_TABLE, parse_send_tables

        flattened = CSVCMsg_FlattenedSerializer(
            symbols=["Parent", "Child", "Child*", "m_child", "uint32", "m_value"],
            serializers=[
                {"serializer_name_sym": 0, "serializer_version": 1, "fields_index": [0]},
                {"serializer_name_sym": 1, "serializer_version": 1, "fields_index": [1]},
            ],
            fields=[
                {
                    "var_type_sym": 2,
                    "var_name_sym": 3,
                    "field_serializer_name_sym": 1,
                    "field_serializer_version": 1,
                },
                {"var_type_sym": 4, "var_name_sym": 5},
            ],
        )

        serializers = parse_send_tables(_wrap_flattened_serializer(flattened))

        child = serializers["Child"]
        parent_field = serializers["Parent"].fields[0]
        assert parent_field.serializer is child
        assert parent_field.model == FIELD_MODEL_FIXED_TABLE

    def test_duplicate_serializer_names_resolve_exact_requested_version(self):
        from gem.proto.netmessages_pb2 import CSVCMsg_FlattenedSerializer
        from gem.schema.sendtable import parse_send_tables

        flattened = CSVCMsg_FlattenedSerializer(
            symbols=[
                "Parent",
                "Child",
                "Child*",
                "m_child",
                "uint32",
                "m_v0",
                "m_v1",
            ],
            serializers=[
                {"serializer_name_sym": 1, "serializer_version": 0, "fields_index": [1]},
                {"serializer_name_sym": 0, "serializer_version": 1, "fields_index": [0]},
                {"serializer_name_sym": 1, "serializer_version": 1, "fields_index": [2]},
            ],
            fields=[
                {
                    "var_type_sym": 2,
                    "var_name_sym": 3,
                    "field_serializer_name_sym": 1,
                    "field_serializer_version": 0,
                },
                {"var_type_sym": 4, "var_name_sym": 5},
                {"var_type_sym": 4, "var_name_sym": 6},
            ],
        )

        serializers = parse_send_tables(_wrap_flattened_serializer(flattened))

        latest_child = serializers["Child"]
        parent_field = serializers["Parent"].fields[0]
        exact_child = parent_field.serializer

        assert latest_child.version == 1
        assert len(latest_child.fields) == 1
        assert latest_child.fields[0].var_name == "m_v1"
        assert exact_child is not None
        assert exact_child.version == 0
        assert len(exact_child.fields) == 1
        assert exact_child.fields[0].var_name == "m_v0"
        assert exact_child is not latest_child

    def test_root_send_node_normalized_to_empty_string(self):
        from gem.proto.netmessages_pb2 import CSVCMsg_FlattenedSerializer
        from gem.schema.sendtable import parse_send_tables

        flattened = CSVCMsg_FlattenedSerializer(
            symbols=["Serializer", "uint32", "m_value", "(root)"],
            serializers=[{"serializer_name_sym": 0, "serializer_version": 1, "fields_index": [0]}],
            fields=[{"var_type_sym": 1, "var_name_sym": 2, "send_node_sym": 3}],
        )

        serializers = parse_send_tables(_wrap_flattened_serializer(flattened))

        assert serializers["Serializer"].fields[0].send_node == ""

    @pytest.fixture
    def sendtable_data(self):
        """Extract CDemoSendTables payload from the truncated fixture."""
        from pathlib import Path

        from gem.binary.stream import DemoStream
        from gem.proto import (
            network_connection_pb2,  # noqa: F401
            networkbasetypes_pb2,  # noqa: F401
        )

        fixture = Path(__file__).parent / "fixtures"
        dem_files = list(fixture.glob("*_truncated.dem"))
        if not dem_files:
            pytest.skip("No truncated fixture found")

        # EDemoCommands.DEM_SendTables = 4
        DEM_SEND_TABLES = 4
        with DemoStream(dem_files[0]) as stream:
            for _tick, msg_type, data in stream:
                if (msg_type & ~0x40) == DEM_SEND_TABLES:
                    return data

        pytest.skip("CDemoSendTables not found in truncated fixture")

    def test_returns_nonempty_dict(self, sendtable_data):
        from gem.schema.sendtable import parse_send_tables

        serializers = parse_send_tables(sendtable_data)
        assert isinstance(serializers, dict)
        assert len(serializers) > 0

    def test_known_entity_classes_present(self, sendtable_data):
        from gem.schema.sendtable import parse_send_tables

        serializers = parse_send_tables(sendtable_data)
        # These classes appear in every Dota 2 replay
        for name in ("CDOTAGamerulesProxy", "CDOTA_BaseNPC", "CWorld"):
            assert name in serializers, f"Missing expected serializer: {name}"

    def test_fields_have_decoders(self, sendtable_data):
        from gem.schema.sendtable import (
            FIELD_MODEL_FIXED_ARRAY,
            FIELD_MODEL_SIMPLE,
            parse_send_tables,
        )

        serializers = parse_send_tables(sendtable_data)
        errors = []
        for s in serializers.values():
            for f in s.fields:
                if f.model in (FIELD_MODEL_SIMPLE, FIELD_MODEL_FIXED_ARRAY) and f.decoder is None:
                    errors.append(f"{s.name}.{f.var_name}")
        assert not errors, f"Fields with no decoder: {errors[:5]}"

    def test_field_types_parsed(self, sendtable_data):
        from gem.schema.sendtable import parse_send_tables

        serializers = parse_send_tables(sendtable_data)
        for s in serializers.values():
            for f in s.fields:
                assert f.field_type.base_type, f"Empty base_type for {s.name}.{f.var_name}"

    def test_serializer_references_are_resolved(self, sendtable_data):
        from gem.schema.sendtable import parse_send_tables

        serializers = parse_send_tables(sendtable_data)
        errors = []
        for s in serializers.values():
            for f in s.fields:
                if f.serializer_name and f.serializer is None:
                    errors.append(f"{s.name}.{f.var_name}->{f.serializer_name}")
        assert not errors, f"Unresolved serializer references: {errors[:5]}"

    def test_variable_arrays_have_generic_type_and_child_decoder(self, sendtable_data):
        from gem.schema.sendtable import FIELD_MODEL_VARIABLE_ARRAY, parse_send_tables

        serializers = parse_send_tables(sendtable_data)
        errors = []
        for s in serializers.values():
            for f in s.fields:
                if f.model == FIELD_MODEL_VARIABLE_ARRAY and (
                    f.field_type.generic_type is None or f.child_decoder is None
                ):
                    errors.append(f"{s.name}.{f.var_name}:{f.var_type}")
        assert not errors, f"Invalid variable-array fields: {errors[:5]}"

    def test_real_fixture_resolves_cworld_body_component_version_zero(self, sendtable_data):
        from gem.schema.sendtable import parse_send_tables

        serializers = parse_send_tables(sendtable_data)
        body_component = serializers["CWorld"].fields[3]
        nested_field_names = [field.var_name for field in body_component.serializer.fields]

        assert body_component.var_name == "CBodyComponent"
        assert body_component.serializer_name == "CBodyComponentBaseModelEntity"
        assert body_component.serializer_version == 0
        assert body_component.serializer is not None
        assert body_component.serializer.version == 0
        assert len(body_component.serializer.fields) == 21
        assert "m_angRotation" in nested_field_names
        assert "m_nHitboxSet" in nested_field_names

    def test_serializer_repr(self, sendtable_data):
        from gem.schema.sendtable import parse_send_tables

        serializers = parse_send_tables(sendtable_data)
        s = next(iter(serializers.values()))
        r = repr(s)
        assert "Serializer(" in r
        assert "fields" in r


# ---------------------------------------------------------------------------
# The replay's declared encodings (HY-378)
# ---------------------------------------------------------------------------


def _one_field_tables(field: dict, symbols: list[str]) -> bytes:
    """Send tables with one serializer ``S`` holding one field."""
    from gem.proto.netmessages_pb2 import CSVCMsg_FlattenedSerializer

    flattened = CSVCMsg_FlattenedSerializer(
        symbols=["S", *symbols],
        serializers=[{"serializer_name_sym": 0, "serializer_version": 0, "fields_index": [0]}],
        fields=[field],
    )
    return _wrap_flattened_serializer(flattened)


# Build 6956's declared sizes: coord 14+5, coord_mp 11+3, normal 11, angle 20.
_DECLARED = {
    "coord_integer_bits": 14, "coord_fractional_bits": 5, "coord_integer_bits_mp": 11,
    "coord_fractional_bits_mp": 3, "normal_fractional_bits": 11, "angle_bits": 20,
}  # fmt: skip


@pytest.mark.parametrize(
    ("changed", "message"),
    [
        ({}, None),
        ({"coord_integer_bits_mp": 12}, None),  # gem has no coord_mp decoder
        ({"coord_integer_bits": 15}, "coord_integer_bits=15; gem decodes coord_integer_bits=14"),
        ({"angle_bits": 16}, "angle_bits=16; gem decodes angle_bits=20"),
    ],
    ids=["as-gem-decodes", "coord-mp", "coord-bits", "angle-bits"],
)
def test_declared_coord_sizes_must_match(changed, message) -> None:
    from gem.errors import UnsupportedReplayError
    from gem.proto.netmessages_pb2 import CSVCMsg_FlattenedSerializer
    from gem.schema.sendtable import parse_send_tables

    flattened = CSVCMsg_FlattenedSerializer(coord_size_params=_DECLARED | changed)
    if message is None:
        assert parse_send_tables(_wrap_flattened_serializer(flattened)) == {}
    else:
        with pytest.raises(UnsupportedReplayError, match=message):
            parse_send_tables(_wrap_flattened_serializer(flattened))


def _alias():
    from gem.proto.networkbasetypes_pb2 import QuantizedFloatEncoderAlias_t

    return QuantizedFloatEncoderAlias_t(
        name="origin_cell_offset", bit_count=13, encode_flags=1, min_value=0, max_value=256
    )


def test_a_field_naming_an_alias_decodes_with_its_settings() -> None:
    from gem.binary.reader import BitReader
    from gem.schema.field_decoder import QuantizedFloatDecoder
    from gem.schema.sendtable import parse_send_tables

    tables = _one_field_tables(
        {"var_type_sym": 1, "var_name_sym": 2, "var_encoder_sym": 3},
        ["float32", "m_vecX", "origin_cell_offset"],
    )
    field = parse_send_tables(tables, aliases=[_alias()])["S"].fields[0]

    expected = QuantizedFloatDecoder(bit_count=13, flags=1, low_value=0.0, high_value=256.0)
    data = bytes([0xA5, 0x3C, 0x00, 0x00])
    assert field.decoder is not None
    assert field.decoder(BitReader(data)) == expected.decode(BitReader(data))


def test_a_field_disagreeing_with_its_alias_is_refused() -> None:
    from gem.errors import UnsupportedReplayError
    from gem.schema.sendtable import parse_send_tables

    tables = _one_field_tables(
        {"var_type_sym": 1, "var_name_sym": 2, "var_encoder_sym": 3, "bit_count": 10},
        ["float32", "m_vecX", "origin_cell_offset"],
    )
    with pytest.raises(UnsupportedReplayError, match="bit_count=10 \\(the alias: 13\\)"):
        parse_send_tables(tables, aliases=[_alias()])


def test_a_signed_enum_read_unsigned_is_refused() -> None:
    from gem.errors import UnsupportedReplayError
    from gem.schema.sendtable import parse_send_tables

    tables = _one_field_tables(
        {"var_type_sym": 1, "var_name_sym": 2, "var_enum_info": {"is_signed_enum": True}},
        ["TeamFlag_t", "m_eTeam"],
    )
    with pytest.raises(UnsupportedReplayError, match="'m_eTeam' \\(TeamFlag_t\\) is a signed enum"):
        parse_send_tables(tables)


def _assert_native_schema(native, python):
    """Compare the full serializer graph, including reused fields and versioned links."""
    assert [name for name, _ in native.roots()] == list(python)
    seen = {}
    native_fields = {}

    def visit(native_id, serializer):
        if id(serializer) in seen:
            assert native_id == seen[id(serializer)]
            return
        seen[id(serializer)] = native_id
        name, version, field_ids = native.serializer(native_id)
        assert (name, version) == (serializer.name, serializer.version)
        for field_id, field in zip(field_ids, serializer.fields, strict=True):
            if id(field) in native_fields:
                assert field_id == native_fields[id(field)]
            native_fields[id(field)] = field_id
            metadata, nested_id = native.field(field_id)
            assert metadata == (
                field.var_name,
                field.var_type,
                field.send_node,
                field.serializer_name,
                field.serializer_version,
                field.encoder,
                (field.bit_count, field.encode_flags, field.low_value, field.high_value),
                field.parent_name,
                str(field.field_type),
                field.model_name(),
            ), f"{name} v{version}.{field.var_name}"
            if field.serializer is None:
                assert nested_id is None
            else:
                assert nested_id is not None
                visit(nested_id, field.serializer)

    for name, native_id in native.roots():
        visit(native_id, python[name])
    assert len(set(seen.values())) == len(seen)
    assert len(set(native_fields.values())) == len(native_fields)


@pytest.mark.parametrize(
    "replay_name",
    [
        "ti14_finals_g3_xg_vs_falcons_truncated.dem",
        pytest.param("opendota/8974053011.dem", marks=[pytest.mark.integration, pytest.mark.slow]),
        pytest.param("opendota/9101479361.dem", marks=[pytest.mark.integration, pytest.mark.slow]),
    ],
)
def test_native_replay_schema_parity(native_schema, replay_name):
    from pathlib import Path

    from gem.binary.packet import read_inner_messages
    from gem.binary.stream import DemoStream
    from gem.proto.demo_pb2 import CDemoPacket, DEM_Packet, DEM_SendTables, DEM_SignonPacket
    from gem.proto.netmessages_pb2 import CSVCMsg_ServerInfo, svc_ServerInfo
    from gem.schema.sendtable import parse_send_tables
    from gem.state.entities import game_build_from_game_dir

    path = Path(__file__).parent / "fixtures" / replay_name
    if not path.is_file():
        pytest.skip("full local replay fixture unavailable")
    build = 0
    aliases = []
    with DemoStream(path) as stream:
        for _, command, data in stream:
            if command == DEM_SendTables:
                break
            if command in (DEM_Packet, DEM_SignonPacket):
                for kind, payload in read_inner_messages(CDemoPacket.FromString(data).data):
                    if kind == svc_ServerInfo:
                        info = CSVCMsg_ServerInfo.FromString(payload)
                        build = game_build_from_game_dir(info.game_dir) or build
                        aliases = list(info.game_session_config.quantized_float_encoder_aliases)
        else:
            pytest.fail(f"no send tables in {replay_name}")

    python = parse_send_tables(data, build, aliases)
    native = native_schema.parse_send_tables(
        data, build, [_alias_settings(alias) for alias in aliases]
    )
    assert len(python) > 100
    _assert_native_schema(native, python)


@pytest.mark.parametrize("build", [0, 954, 955, 990, 991, 1015, 1016, 1027, 1028, 6956])
def test_native_build_patch_parity(native_schema, build):
    from gem.proto.netmessages_pb2 import CSVCMsg_FlattenedSerializer
    from gem.schema.sendtable import parse_send_tables

    names = [
        "CBodyComponentBaseAnimatingOverlay",
        "QAngle",
        "float32",
        "uint64",
        "m_angRotation",
        "m_flMana",
        "m_iPlayerSteamID",
        "m_flRuneTime",
    ]
    data = _wrap_flattened_serializer(
        CSVCMsg_FlattenedSerializer(
            symbols=names,
            serializers=[{"serializer_name_sym": 0, "fields_index": [0, 1, 2, 3]}],
            fields=[
                {"var_type_sym": 1, "var_name_sym": 4},
                {"var_type_sym": 2, "var_name_sym": 5, "bit_count": 16, "low_value": 1.0},
                {"var_type_sym": 3, "var_name_sym": 6},
                {"var_type_sym": 2, "var_name_sym": 7},
            ],
        )
    )
    _assert_native_schema(
        native_schema.parse_send_tables(data, build), parse_send_tables(data, build)
    )


@pytest.mark.parametrize(("requested", "resolved"), [(1, 1), (3, 2)], ids=["exact", "fallback"])
def test_native_versioned_links_and_decoders(native_schema, requested, resolved):
    from gem.proto.netmessages_pb2 import CSVCMsg_FlattenedSerializer
    from gem.schema.sendtable import parse_send_tables

    data = _wrap_flattened_serializer(
        CSVCMsg_FlattenedSerializer(
            symbols=[
                "Owner",
                "Nested",
                "CBodyComponent*",
                "m_pInner",
                "AbilityID_t",
                "m_nID",
                "CNetworkUtlVectorBase< int8 >",
                "m_Values",
                "fixed8",
            ],
            serializers=[
                {"serializer_name_sym": 0, "fields_index": [0, 1, 2]},
                {"serializer_name_sym": 1, "serializer_version": 1, "fields_index": [1]},
                {"serializer_name_sym": 1, "serializer_version": 2, "fields_index": [2]},
            ],
            fields=[
                {
                    "var_type_sym": 2,
                    "var_name_sym": 3,
                    "field_serializer_name_sym": 1,
                    "field_serializer_version": requested,
                },
                {"var_type_sym": 4, "var_name_sym": 5},
                {"var_type_sym": 6, "var_name_sym": 7, "var_encoder_sym": 8},
            ],
        )
    )
    native = native_schema.parse_send_tables(data)
    _assert_native_schema(native, parse_send_tables(data))
    _, _, (table, ability, array) = native.serializer(dict(native.roots())["Owner"])
    _, nested = native.field(table)
    assert native.serializer(nested)[1] == resolved
    assert native.decode(table, "base", b"\x01") == (True, 1)
    assert native.decode(ability, "value", b"\x01") == (-1, 8)
    assert native.decode(array, "base", b"\x81\x01") == (129, 16)
    assert native.decode(array, "child", b"\xff\x00") == (-1, 8)


def _alias_settings(alias):
    return alias.name, alias.bit_count, alias.encode_flags, alias.min_value, alias.max_value


def test_native_encoder_alias_parity(native_schema):
    from gem.schema.sendtable import parse_send_tables

    data = _one_field_tables(
        {"var_type_sym": 1, "var_name_sym": 2, "var_encoder_sym": 3},
        ["float32", "m_vecX", "origin_cell_offset"],
    )
    alias = _alias()
    native = native_schema.parse_send_tables(data, 6956, [_alias_settings(alias)])
    _assert_native_schema(native, parse_send_tables(data, 6956, [alias]))


@pytest.mark.parametrize(
    ("change", "error", "message"),
    [
        ({"field": {"var_type_sym": -1}}, ValueError, "invalid symbol index"),
        ({"field": {"field_serializer_name_sym": 1}}, ValueError, "unresolved serializer"),
        ({"field": {"var_enum_info": {"is_signed_enum": True}}}, ValueError, "signed enum"),
        ({"field": {"bit_count": 10, "var_encoder_sym": 3}}, ValueError, "alias"),
        ({"coords": {"angle_bits": 16}}, ValueError, "angle_bits=16"),
        ({"index": -1}, ValueError, "invalid field index"),
        ({"raw": b"\xff"}, ValueError, "invalid CDemoSendTables"),
        ({"raw": b"\x0a\x01\x02"}, EOFError, "unexpected end of buffer reading 2 bytes"),
        ({"raw": b"\x0a\x02\x01\xff"}, ValueError, "invalid CSVCMsg_FlattenedSerializer"),
    ],
)
def test_native_bad_sendtable_errors(native_schema, change, error, message):
    from gem.proto.netmessages_pb2 import CSVCMsg_FlattenedSerializer

    data = change.get("raw")
    if data is None:
        data = _wrap_flattened_serializer(
            CSVCMsg_FlattenedSerializer(
                symbols=["Owner", "uint32", "m_Value", "origin_cell_offset"],
                serializers=[{"serializer_name_sym": 0, "fields_index": [change.get("index", 0)]}],
                fields=[{"var_type_sym": 1, "var_name_sym": 2, **change.get("field", {})}],
                coord_size_params=change.get("coords"),
            )
        )
    with pytest.raises(error, match=message):
        native_schema.parse_send_tables(data, 6956, [_alias_settings(_alias())])


def test_native_default_serializer_symbol(native_schema):
    from gem.proto.netmessages_pb2 import CSVCMsg_FlattenedSerializer
    from gem.schema.sendtable import parse_send_tables

    data = _wrap_flattened_serializer(
        CSVCMsg_FlattenedSerializer(symbols=["Owner"], serializers=[{}])
    )
    _assert_native_schema(native_schema.parse_send_tables(data), parse_send_tables(data))
