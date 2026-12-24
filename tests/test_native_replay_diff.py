"""Exercise native replay dispatch against the Python state machine."""

from __future__ import annotations

from pathlib import Path

import pytest

import gem
from gem.extractors.players import PlayerExtractor
from gem.parser import ReplayParser
from gem.proto.demo_pb2 import (
    CDemoClassInfo,
    CDemoFileInfo,
    CDemoFullPacket,
    CDemoPacket,
    CDemoSendTables,
    DEM_ClassInfo,
    DEM_FileInfo,
    DEM_FullPacket,
    DEM_Packet,
    DEM_SendTables,
    DEM_SignonPacket,
)
from gem.proto.dota_shared_enums_pb2 import (
    DOTA_COMBATLOG_GAME_STATE,
    DOTA_GAMERULES_STATE_POST_GAME,
    CMsgDOTACombatLogEntry,
)
from gem.proto.dota_usermessages_pb2 import DOTA_UM_CombatLogDataHLTV
from gem.proto.netmessages_pb2 import (
    CSVCMsg_CreateStringTable,
    CSVCMsg_FlattenedSerializer,
    CSVCMsg_PacketEntities,
    CSVCMsg_ServerInfo,
    CSVCMsg_UpdateStringTable,
    svc_CreateStringTable,
    svc_PacketEntities,
    svc_ServerInfo,
    svc_UpdateStringTable,
    svc_VoiceData,
)
from gem.proto.networkbasetypes_pb2 import CNETMsg_Tick, net_Tick
from gem.state.entities import Entity, EntityOp
from tests.binary.test_native_binary_diff import _build_dem
from tests.test_native_field_reader_diff import (
    _assert_field_tree,
    _bits,
    _state_snapshot,
    _varuint,
    _wire,
)
from tests.test_string_table import _build_entry_bits, _pack_bits

_FIXTURES = Path(__file__).parent / "fixtures"
_MASK = (1 << 64) - 1


class _TracedParser(ReplayParser):
    def __init__(self, path: Path):
        super().__init__(path)
        self.outer_count = 0
        self.entity_count = 0
        self.net_count = 0
        self.packet_count = 0
        self.digest = 0xCBF29CE484222325
        self.on_entity(self._trace_entity)
        self.on_tick_start(self._trace_tick)
        self._on_packet_end(self._trace_packet_end)

    def _digest(self, *words: int) -> None:
        # Keep the full callback order in one stream without materializing it.
        for word in words:
            self.digest = ((self.digest ^ word) * 0x100000001B3) & _MASK

    def _dispatch_outer(self, msg_type: int, data: bytes) -> None:
        self.outer_count += 1
        self._digest(1, self.tick, msg_type)
        super()._dispatch_outer(msg_type, data)

    def _trace_tick(self, net_tick: int) -> None:
        self.net_count += 1
        self._digest(3, self.tick, net_tick)

    def _trace_packet_end(self, tick: int) -> None:
        self.packet_count += 1
        self._digest(4, tick)

    def _trace_entity(self, entity: Entity, op: EntityOp) -> None:
        self.entity_count += 1
        self._digest(
            2,
            self.tick,
            entity.index,
            entity.serial,
            entity.get_class_id(),
            entity.active,
            int(op),
        )


def _compare_replay(native_schema, path: Path):
    reference = _TracedParser(path)
    reference.parse()
    native = native_schema.parse_replay(path)

    tick, net_tick, error, truncated = native.progress()
    assert tick == reference.tick
    assert net_tick == (reference.net_tick if reference._clock.net_tick_seen else None)
    assert (error is None) == (reference.parse_error is None), error
    assert truncated == reference.truncated_at_tick
    assert native.game_build() == reference.game_build
    assert native.trace() == (
        reference.outer_count,
        reference.entity_count,
        reference.net_count,
        reference.packet_count,
        reference.digest,
    )

    clock = reference.game_clock
    assert native.clock() == (
        clock.game_start_tick,
        clock.game_start_time_s,
        clock.net_tick_offset,
        reference._clock.raw_time_s,
        reference._clock.game_time_s,
        reference._clock.tick_start_raw_s,
        [(pause.start_tick, pause.end_tick) for pause in clock.pauses],
    )

    manager = reference.entity_manager
    expected = [entity for entity in manager.entities if entity is not None] if manager else []
    actual = native.entities()
    assert len(actual) == len(expected)
    for row, entity in zip(actual, expected, strict=True):
        assert row[:5] == (
            entity.index,
            entity.serial,
            entity.get_class_id(),
            entity.get_class_name(),
            entity.active,
        )
        _assert_field_tree(row[5], _state_snapshot(entity._field_state), (entity.index,))
    return native


@pytest.mark.parametrize(
    "filename",
    [
        "ti14_finals_g3_xg_vs_falcons_truncated.dem",
        pytest.param(
            "opendota/8974053011.dem",
            id="patch-741",
            marks=[pytest.mark.integration, pytest.mark.slow],
        ),
        pytest.param(
            "opendota/9101479361.dem",
            id="patch-742",
            marks=[pytest.mark.integration, pytest.mark.slow],
        ),
    ],
)
def test_native_replay_state(native_schema, filename: str):
    path = _FIXTURES / filename
    if not path.is_file() and "/" in filename:
        pytest.skip("full replay fixture unavailable")
    native = _compare_replay(native_schema, path)
    assert native.trace()[1] > 1_000
    assert native.entities()
    assert (native.progress()[3] is not None) == ("truncated" in filename)


def _payload_bits(data: bytes) -> str:
    return "".join(_bits(byte) for byte in data)


def _inner_header(type_id: int, size: int) -> str:
    if type_id < 16:
        kind = _bits(type_id, 6)
    elif type_id < 256:
        kind = _bits((type_id & 15) | 16, 6) + _bits(type_id >> 4, 4)
    else:
        kind = _bits((type_id & 15) | 32, 6) + _bits(type_id >> 4, 8)
    return kind + _payload_bits(_varuint(size))


def _inner(type_id: int, message) -> str:
    data = message.SerializeToString()
    return _inner_header(type_id, len(data)) + _payload_bits(data)


def _packet(*messages: str) -> CDemoPacket:
    return CDemoPacket(data=_wire("".join(messages)))


def _delta(value: int) -> str:
    # Push the first field, end the field paths, then encode the scalar.
    return "010" + _bits(value)


def _match_id_replay(rules_id: int | None, file_id: int | None) -> bytes:
    proxy = "CDOTAGamerulesProxy"
    schema = CSVCMsg_FlattenedSerializer(
        symbols=[proxy, "Rules", "Rules*", "m_pGameRules", "MatchID_t", "m_unMatchID64"],
        serializers=[
            {"serializer_name_sym": 0, "fields_index": [0]},
            {"serializer_name_sym": 1, "fields_index": [1]},
        ],
        fields=[
            {"var_type_sym": 2, "var_name_sym": 3, "field_serializer_name_sym": 1},
            {"var_type_sym": 4, "var_name_sym": 5},
        ],
    ).SerializeToString()
    tables = CDemoSendTables(data=_varuint(len(schema)) + schema)
    classes = CDemoClassInfo(classes=[{"class_id": 0, "network_name": proxy}])
    # PushOneLeftDeltaOneRightZero selects the nested field [0, 0]. Finish is 10.
    fields = "10" if rules_id is None else "11011010" + "10" + _payload_bits(_varuint(rules_id))
    baseline = CSVCMsg_CreateStringTable(
        name="instancebaseline",
        num_entries=1,
        string_data=_pack_bits(_build_entry_bits(incr=True, key="0", value=_wire(fields))),
    )
    create = _bits(0, 6) + _bits(2, 2) + _bits(0, 1) + _bits(17, 17) + _bits(0) + "10"
    packet = _packet(
        _inner(svc_ServerInfo, CSVCMsg_ServerInfo(max_classes=1)),
        _inner(svc_CreateStringTable, baseline),
        _inner(
            svc_PacketEntities, CSVCMsg_PacketEntities(updated_entries=1, entity_data=_wire(create))
        ),
    )
    frames = [
        (DEM_SendTables, 0, tables.SerializeToString()),
        (DEM_ClassInfo, 0, classes.SerializeToString()),
        (DEM_Packet, 1, packet.SerializeToString()),
    ]
    if file_id is not None:
        info = CDemoFileInfo()
        info.game_info.dota.match_id = file_id
        frames.append((DEM_FileInfo, 2, info.SerializeToString()))
    return _build_dem(frames)


@pytest.mark.parametrize(
    ("rules_id", "file_id", "expected"),
    [
        (None, None, 0),
        (42, None, 42),
        (2**32, None, 2**32),
        (2**32 + 42, None, 2**32 + 42),
        (2**64 - 1, None, 2**64 - 1),
        (2**32 + 42, 9_102_638_098, 9_102_638_098),
    ],
)
def test_match_id_fallback(tmp_path, rules_id, file_id, expected):
    path = tmp_path / "partial.dem"
    path.write_bytes(_match_id_replay(rules_id, file_id))
    reference = ReplayParser(path)
    reference.parse()
    match = gem.parse(path, state=True)
    assert reference.parse_error is None
    assert match.parse_error is None
    assert (reference.match_id, match.match_id) == (expected, expected)
    for key in (None, "custom"):
        name, metadata = next(gem.iter_state_batches(match, replay_key=key))
        assert name == "state_metadata"
        assert metadata["match_id"].to_pylist() == [expected or None]
        assert metadata["replay_key"].to_pylist() == [key or (str(expected) if expected else None)]


@pytest.mark.parametrize("postgame", [False, True])
def test_player_sampling_respects_early_end(native_schema, tmp_path, postgame):
    hero = "CDOTA_Unit_Hero_Axe"
    serializer = CSVCMsg_FlattenedSerializer(
        symbols=[hero, "uint32", "m_iPlayerID"],
        serializers=[{"serializer_name_sym": 0, "fields_index": [0]}],
        fields=[{"var_type_sym": 1, "var_name_sym": 2}],
    ).SerializeToString()
    send_tables = CDemoSendTables(data=_varuint(len(serializer)) + serializer)
    classes = CDemoClassInfo(classes=[{"class_id": 0, "network_name": hero}])
    baseline = CSVCMsg_CreateStringTable(
        name="instancebaseline",
        num_entries=1,
        string_data=_pack_bits(_build_entry_bits(incr=True, key="0", value=_wire(_delta(0)))),
    )
    create_bits = _bits(0, 6) + _bits(2, 2) + _bits(0, 1) + _bits(17, 17) + _bits(0) + "10"
    create = CSVCMsg_PacketEntities(updated_entries=1, entity_data=_wire(create_bits))
    packet = _packet(
        _inner(svc_ServerInfo, CSVCMsg_ServerInfo(max_classes=1)),
        _inner(svc_CreateStringTable, baseline),
        _inner(svc_PacketEntities, create),
    )
    marker = _packet(
        _inner(
            DOTA_UM_CombatLogDataHLTV,
            CMsgDOTACombatLogEntry(
                type=DOTA_COMBATLOG_GAME_STATE, value=DOTA_GAMERULES_STATE_POST_GAME
            ),
        )
    )
    path = tmp_path / "early-end.dem"
    frames = [(DEM_Packet, 1, marker.SerializeToString())] if postgame else []
    frames.extend(
        [
            (DEM_SendTables, 2, send_tables.SerializeToString()),
            (DEM_ClassInfo, 2, classes.SerializeToString()),
            (DEM_Packet, 2, packet.SerializeToString()),
        ]
    )
    path.write_bytes(_build_dem(frames))

    reference = ReplayParser(path)
    players = PlayerExtractor()
    players.attach(reference)
    reference.parse()
    assert reference.parse_error is None
    assert len(players.snapshots) == (0 if postgame else 1)

    native = native_schema.parse_collectors(path, [])
    assert native.progress() == (2, None, None)
    assert native.player_snapshots(0, 1) == [vars(sample) for sample in players.snapshots]


def _synthetic_replay(fault: str) -> bytes:
    flattened = CSVCMsg_FlattenedSerializer(
        symbols=["Test", "float32", "m_Value", "test_quantized"],
        serializers=[{"serializer_name_sym": 0, "fields_index": [0]}],
        fields=[{"var_type_sym": 1, "var_name_sym": 2, "var_encoder_sym": 3}],
    ).SerializeToString()
    send_tables = CDemoSendTables(data=_varuint(len(flattened)) + flattened)
    server_info = _packet(
        _inner(svc_PacketEntities, CSVCMsg_PacketEntities(updated_entries=1)),
        _inner(
            svc_ServerInfo,
            CSVCMsg_ServerInfo(
                max_classes=1,
                game_dir="/dota_v777/",
                game_session_config={
                    "quantized_float_encoder_aliases": [
                        {"name": "test_quantized", "bit_count": 8, "min_value": 0, "max_value": 1}
                    ],
                },
            ),
        ),
    )
    class_info = CDemoClassInfo(classes=[{"class_id": 0, "network_name": "Test"}])
    create_bits = _bits(0, 6) + _bits(2, 2) + _bits(0, 1) + _bits(17, 17) + _bits(0) + "10"
    create = CSVCMsg_PacketEntities(updated_entries=1, entity_data=_wire(create_bits))
    baseline = CSVCMsg_CreateStringTable(
        name="instancebaseline",
        num_entries=1,
        string_data=_pack_bits(_build_entry_bits(incr=True, key="0", value=_wire(_delta(11)))),
    )
    baseline_update = CSVCMsg_UpdateStringTable(
        table_id=0,
        num_changed_entries=1,
        string_data=_pack_bits(_build_entry_bits(incr=True, value=_wire(_delta(255)))),
    )
    # The tables arrive after the entity on the wire. Their priority must move
    # both before the create, while preserving the order between them.
    prioritized = _packet(
        _inner(svc_PacketEntities, create),
        _inner(svc_CreateStringTable, baseline),
        _inner(net_Tick, CNETMsg_Tick(tick=512)),
        _inner(svc_UpdateStringTable, baseline_update),
    )
    full = CDemoFullPacket(packet=_packet(_inner(net_Tick, CNETMsg_Tick(tick=513))))
    frames = [
        (DEM_SignonPacket, 0, server_info),
        (DEM_SendTables, 0, send_tables),
        (DEM_ClassInfo, 0, class_info),
        (DEM_Packet, 1, prioritized),
        (DEM_FullPacket, 2, full),
    ]
    if fault == "inner":
        # Framing the unread voice payload fails before the preceding valid net tick can apply.
        broken = _packet(_inner(net_Tick, CNETMsg_Tick(tick=514)), _inner_header(svc_VoiceData, 8))
        frames.append((DEM_Packet, 3, broken))
    if fault == "entity":
        broken = _packet(
            _inner(net_Tick, CNETMsg_Tick(tick=514)),
            _inner(
                svc_PacketEntities, CSVCMsg_PacketEntities(updated_entries=1, legacy_is_delta=True)
            ),
        )
        frames.append((DEM_Packet, 3, broken))

    replay = _build_dem([(cmd, tick, message.SerializeToString()) for cmd, tick, message in frames])
    return replay + (b"\x07\x07\x09" if fault == "outer" else b"")


@pytest.mark.parametrize(
    ("fault", "tick", "net_tick", "truncated", "net_count"),
    [
        ("none", 2, 513, None, 2),
        ("outer", 2, 513, 2, 2),
        ("inner", 3, 513, 3, 2),
        ("entity", 3, 514, 3, 3),
    ],
)
def test_prioritized_packet_prefix(
    native_schema, tmp_path, fault, tick, net_tick, truncated, net_count
):
    path = tmp_path / "priority.dem"
    path.write_bytes(_synthetic_replay(fault))
    native = _compare_replay(native_schema, path)
    actual_tick, actual_net_tick, _, actual_truncated = native.progress()
    assert (actual_tick, actual_net_tick, actual_truncated) == (tick, net_tick, truncated)
    assert native.game_build() == 777
    assert native.trace()[2:4] == (net_count, 3)
    (entity,) = native.entities()
    assert entity[:5] == (0, 17, 0, "Test", True)
    assert entity[5][1][0] == 1.0


@pytest.mark.parametrize("data", [b"", b"BADMAGIC"])
def test_invalid_header_records_tick_zero(native_schema, tmp_path, data):
    path = tmp_path / "invalid.dem"
    path.write_bytes(data)
    native = _compare_replay(native_schema, path)
    tick, _, error, truncated = native.progress()
    assert tick == truncated == 0
    assert error
    assert not native.entities()
