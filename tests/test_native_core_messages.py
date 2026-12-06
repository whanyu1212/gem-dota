"""Cross-language parity for native combat log, chat and the postgame summary."""

from __future__ import annotations

from dataclasses import astuple
from pathlib import Path

import pytest

from gem.catalog.items import item_key_by_id
from gem.parser import ReplayParser
from gem.proto.demo_pb2 import DEM_FileInfo, DEM_Packet
from gem.proto.dota_gcmessages_common_pb2 import CMsgDOTAMatch
from gem.proto.dota_match_metadata_pb2 import CDOTAMatchMetadataFile
from gem.proto.dota_shared_enums_pb2 import (
    DOTA_COMBATLOG_DAMAGE,
    DOTA_COMBATLOG_DEATH,
    DOTA_COMBATLOG_GAME_STATE,
    DOTA_COMBATLOG_PURCHASE,
    DOTA_GAMERULES_STATE_GAME_IN_PROGRESS,
    DOTA_GAMERULES_STATE_POST_GAME,
    CMsgDOTACombatLogEntry,
)
from gem.proto.dota_usermessages_pb2 import (
    CHAT_MESSAGE_MINIBOSS_KILL,
    CHAT_MESSAGE_RUNE_PICKUP,
    CDOTAUserMsg_ChatEvent,
    CDOTAUserMsg_ChatMessage,
    CDOTAUserMsg_CombatLogBulkData,
    CDOTAUserMsg_FoundNeutralItem,
    DOTA_UM_ChatEvent,
    DOTA_UM_ChatMessage,
    DOTA_UM_CombatLogBulkData,
    DOTA_UM_CombatLogDataHLTV,
    DOTA_UM_FoundNeutralItem,
    DOTA_UM_MatchDetails,
    DOTA_UM_MatchMetadata,
)
from gem.proto.gameevents_pb2 import (
    CMsgSource1LegacyGameEvent,
    CMsgSource1LegacyGameEventList,
    GE_Source1LegacyGameEvent,
    GE_Source1LegacyGameEventList,
)
from gem.proto.netmessages_pb2 import (
    CSVCMsg_CreateStringTable,
    CSVCMsg_UserMessage,
    svc_CreateStringTable,
    svc_UserMessage,
)
from gem.proto.usermessages_pb2 import CUserMessageSayText2, UM_SayText2
from gem.results.models import NeutralItemFoundEvent
from tests.binary.test_native_binary_diff import _build_dem
from tests.test_native_field_reader_diff import _varuint
from tests.test_native_replay_diff import _inner, _packet
from tests.test_string_table import _build_entry_bits, _pack_bits

_FIXTURES = Path(__file__).parent / "fixtures"
_TRUNCATED = _FIXTURES / "ti14_finals_g3_xg_vs_falcons_truncated.dem"
_FULL_REPLAYS = _FIXTURES / "opendota"
_GATE_REPLAYS = {_FULL_REPLAYS / f"{match_id}.dem" for match_id in (8822520406, 8856501050)}
_REPLAY_PATHS = sorted(set(_FULL_REPLAYS.glob("*.dem")) | _GATE_REPLAYS)


def _assert_proto(actual, expected) -> None:
    if expected is None:
        assert actual is None
        return
    assert type(expected).FromString(actual) == expected


def _neutral_item(tick, data) -> NeutralItemFoundEvent:
    event = CDOTAUserMsg_FoundNeutralItem.FromString(data)
    return NeutralItemFoundEvent(
        tick=tick,
        player_id=event.player_id,
        item_ability_id=event.item_ability_id,
        item_key=item_key_by_id(event.item_ability_id) or "",
        item_tier=event.item_tier,
        tier_item_count=event.tier_item_count,
        enhancement_ability_id=event.enhancement_ability_id,
        enhancement_key=item_key_by_id(event.enhancement_ability_id) or "",
        enhancement_level=event.enhancement_level,
        trinket_level=event.trinket_level,
    )


def _compare_messages(native_schema, path):
    python = ReplayParser(path)
    combat, chat, chat_events, neutrals = [], [], [], []
    python.on_combat_log_entry(combat.append)
    python.on_chat_message(chat.append)
    python.on_chat_event(
        lambda event, tick: chat_events.append((tick, python.opendota_tick_start_raw_s, event))
    )
    python.on_neutral_item_found(neutrals.append)
    python.parse()

    native = native_schema.parse_core(path)
    tick, _, error, partial = native.progress()
    assert tick == python.tick
    assert (error is None) == (python.parse_error is None), error
    assert partial == python.truncated_at_tick
    assert native.terminal_metadata() == (
        python.match_id,
        python.game_mode,
        python.leagueid,
        python.radiant_win,
        python.post_game_tick,
        python.opendota_start_s,
        python.duration_s,
    )

    assert native.combat_log_len() == len(combat)
    batch_size = 2048
    for start in range(0, len(combat), batch_size):
        batch = native.combat_log(start, batch_size)
        for actual, expected in zip(batch, combat[start : start + batch_size], strict=True):
            assert actual == vars(expected)

    assert native.chat() == [astuple(entry) for entry in chat]
    for actual, expected in zip(native.chat_events(), chat_events, strict=True):
        assert actual[:2] == expected[:2]
        _assert_proto(actual[2], expected[2])
    assert [_neutral_item(*event) for event in native.neutral_items()] == neutrals
    details, metadata = native.embedded_summaries()
    _assert_proto(details, python.match_details)
    _assert_proto(metadata, python.match_metadata)
    return native


@pytest.mark.parametrize(
    "path",
    [
        _TRUNCATED,
        *[
            pytest.param(
                path,
                id=path.stem,
                marks=[pytest.mark.integration, pytest.mark.slow],
            )
            for path in _REPLAY_PATHS
        ],
    ],
    ids=lambda p: p.stem,
)
def test_core_message_parity(native_schema, path):
    if path != _TRUNCATED and not path.is_file():
        pytest.skip("full replay fixture unavailable")
    native = _compare_messages(native_schema, path)
    if path != _TRUNCATED:
        assert native.combat_log_len() > 100
        if path.stem.isdecimal():
            assert native.terminal_metadata()[0] == int(path.stem)
        assert native.progress()[2:] == (None, None)


def _wrapped(type_id, message) -> str:
    return _inner(
        svc_UserMessage,
        CSVCMsg_UserMessage(msg_type=type_id, msg_data=message.SerializeToString()),
    )


def _combat(**fields) -> str:
    return _inner(DOTA_UM_CombatLogDataHLTV, CMsgDOTACombatLogEntry(**fields))


def _synthetic_messages() -> bytes:
    names = ["null", "npc_dota_hero_axe", "item_blink"]
    table = CSVCMsg_CreateStringTable(
        name="CombatLogNames",
        num_entries=len(names),
        string_data=_pack_bits(
            [bit for name in names for bit in _build_entry_bits(incr=True, key=name)]
        ),
    )
    descriptor = CMsgSource1LegacyGameEventList(
        descriptors=[
            {
                "eventid": 3,
                "name": "dota_combatlog",
                "keys": [{"name": "type", "type": 3}, {"name": "value", "type": 3}],
            }
        ]
    )
    legacy = CMsgSource1LegacyGameEvent(
        eventid=3, keys=[{"val_long": DOTA_COMBATLOG_PURCHASE}, {"val_long": 2}]
    )
    bulk = CDOTAUserMsg_CombatLogBulkData(
        combat_entries=[{"type": DOTA_COMBATLOG_PURCHASE, "value": 2, "timestamp": 11.0}]
    )
    terminal = CMsgDOTAMatch(match_id=9251234567, duration=3, tower_status=[1920, 1536])
    player = terminal.players.add(player_slot=128, hero_damage=12345, gold_per_min=641)
    player.permanent_buffs.add(permanent_buff=12)
    metadata = CDOTAMatchMetadataFile(match_id=terminal.match_id)
    metadata.metadata.teams.add().players.add(player_slot=128, ability_upgrades=[1, 2, 3])
    rune = CDOTAUserMsg_ChatEvent(type=CHAT_MESSAGE_RUNE_PICKUP, playerid_1=6, value=4)
    # Simulate a field added after the pinned schema in the direct and wrapped paths.
    unknown = _varuint(20000 << 3) + _varuint(47)
    for message in (terminal, metadata, rune):
        message.MergeFromString(unknown)
    frames = [
        _packet(
            _inner(svc_CreateStringTable, table),
            _inner(GE_Source1LegacyGameEventList, descriptor),
        ),
        _packet(
            _combat(
                type=DOTA_COMBATLOG_GAME_STATE,
                value=DOTA_GAMERULES_STATE_GAME_IN_PROGRESS,
                timestamp=10.5,
            )
        ),
        _packet(
            _combat(type=DOTA_COMBATLOG_DAMAGE, damage_type=4, attacker_name=1, timestamp=11.7),
            _inner(GE_Source1LegacyGameEvent, legacy),
            _inner(DOTA_UM_ChatEvent, rune),
            _inner(
                DOTA_UM_ChatMessage,
                CDOTAUserMsg_ChatMessage(source_player_id=6, channel_type=12, message_text="hello"),
            ),
            _inner(
                DOTA_UM_FoundNeutralItem,
                CDOTAUserMsg_FoundNeutralItem(
                    player_id=6,
                    item_ability_id=1861,
                    item_tier=4,
                    tier_item_count=2,
                    enhancement_ability_id=1865,
                    enhancement_level=1,
                    trinket_level=1,
                ),
            ),
            _wrapped(DOTA_UM_CombatLogBulkData, bulk),
            _wrapped(UM_SayText2, CUserMessageSayText2(param2="console")),
        ),
        _packet(
            _combat(
                type=DOTA_COMBATLOG_GAME_STATE, value=DOTA_GAMERULES_STATE_POST_GAME, timestamp=13.5
            ),
            _wrapped(DOTA_UM_MatchDetails, terminal),
            _inner(DOTA_UM_MatchMetadata, metadata),
        ),
    ]
    return _build_dem(
        [(DEM_Packet, tick, packet.SerializeToString()) for tick, packet in enumerate(frames)]
    )


def test_wire_paths_preserve_order(native_schema, tmp_path):
    path = tmp_path / "messages.dem"
    path.write_bytes(_synthetic_messages())
    native = _compare_messages(native_schema, path)
    assert [
        (line["log_type"], line["source"], line["game_time_s"]) for line in native.combat_log(0, 10)
    ] == [
        ("UNKNOWN", "s2_direct", 0),
        ("PICKUP_RUNE", "unknown", None),
        ("PURCHASE", "s2_bulk", 0),
        ("DAMAGE", "s2_direct", 1),
        ("PURCHASE", "s1_game_event", None),
        ("UNKNOWN", "s2_direct", 3),
    ]
    assert native.chat() == [(2, 6, "team", "hello"), (2, -1, "all", "console")]
    assert _neutral_item(*native.neutral_items()[0]).item_key == "stonefeather_satchel"
    assert native.terminal_metadata() == (9251234567, 0, 0, None, 3, 11, 3)


def test_collects_embedded_postgame(native_schema, tmp_path):
    path = tmp_path / "postgame.dem"
    path.write_bytes(_synthetic_messages())
    records = native_schema.parse_collectors(path, [])
    assert records.progress() == (3, None, None)
    assert records.building_status() == (1920, 1536, 63, 63)
    assert records.permanent_buffs() == [(5, 0, 1, 0)]


def test_objectives_follow_dispatch_order(native_schema, tmp_path):
    names = [
        "null",
        "npc_dota_hero_axe",
        "npc_dota_hero_lina",
        "npc_dota_miniboss",
        "npc_dota_goodguys_tower1_top",
    ]
    table = CSVCMsg_CreateStringTable(
        name="CombatLogNames",
        num_entries=len(names),
        string_data=_pack_bits(
            [bit for name in names for bit in _build_entry_bits(incr=True, key=name)]
        ),
    )
    descriptor = CMsgSource1LegacyGameEventList(
        descriptors=[
            {
                "eventid": 3,
                "name": "dota_combatlog",
                "keys": [
                    {"name": "type", "type": 3},
                    {"name": "attackername", "type": 3},
                    {"name": "targetname", "type": 3},
                    {"name": "sourcename", "type": 3},
                ],
            }
        ]
    )
    legacy = CMsgSource1LegacyGameEvent(
        eventid=3,
        keys=[{"val_long": value} for value in (DOTA_COMBATLOG_DEATH, 1, 4, 2)],
    )
    bulk = CDOTAUserMsg_CombatLogBulkData(
        combat_entries=[{"type": DOTA_COMBATLOG_DEATH, "attacker_name": 1, "target_name": 3}]
    )

    def killer_chat(player_id):
        return _inner(
            DOTA_UM_ChatEvent,
            CDOTAUserMsg_ChatEvent(type=CHAT_MESSAGE_MINIBOSS_KILL, playerid_1=player_id),
        )

    frames = [
        _packet(
            _inner(svc_CreateStringTable, table), _inner(GE_Source1LegacyGameEventList, descriptor)
        ),
        # The bulk death dispatches first, then the chat, then the direct death.
        _packet(
            _combat(type=DOTA_COMBATLOG_DEATH, attacker_name=2, target_name=3),
            _wrapped(DOTA_UM_CombatLogBulkData, bulk),
            killer_chat(4),
        ),
        _packet(killer_chat(7), _inner(GE_Source1LegacyGameEvent, legacy)),
    ]
    path = tmp_path / "objectives.dem"
    path.write_bytes(
        _build_dem(
            [(DEM_Packet, tick, packet.SerializeToString()) for tick, packet in enumerate(frames)]
        )
    )

    native = native_schema.parse_collectors(path, [])
    assert native.progress() == (2, None, None)
    objectives = native.objectives()
    assert objectives["tormentor_kills"] == [
        (1, "npc_dota_hero_axe", 4, 1, None, []),
        (1, "npc_dota_hero_lina", 7, 2, None, []),
    ]
    assert objectives["tower_kills"] == [
        (2, 2, "npc_dota_hero_axe", "npc_dota_goodguys_tower1_top", "npc_dota_hero_lina", None),
    ]


def _legacy_file_info(dota_tail: bytes = b"", *, winner: bytes = b"\x18\x03") -> bytes:
    def field(tag: int, data: bytes) -> bytes:
        return _varuint(tag << 3 | 2) + _varuint(len(data)) + data

    player = field(2, b"invalid-\xff")
    dota = b"\x08" + _varuint(8822520406) + b"\x10\x02" + winner + field(4, player) + dota_tail
    return _build_dem([(DEM_FileInfo, 12, field(4, field(4, dota))), (DEM_Packet, 13, b"")])


def test_legacy_name_keeps_match_identity(native_schema, tmp_path):
    path = tmp_path / "legacy-name.dem"
    path.write_bytes(_legacy_file_info())
    native = _compare_messages(native_schema, path)
    assert native.progress() == (13, None, None, None)
    assert native.terminal_metadata()[:4] == (8822520406, 2, 0, False)


def test_legacy_name_preserves_decode_errors(native_schema, tmp_path):
    path = tmp_path / "legacy-name-corrupt.dem"
    # The field declares fixed32 with only one payload byte available.
    path.write_bytes(_legacy_file_info(b"\x1d\x00"))
    native = _compare_messages(native_schema, path)
    tick, _, error, partial = native.progress()
    assert tick == partial == 12
    assert error is not None
