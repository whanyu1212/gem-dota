"""Feed the Python and Rust state engines the same inputs from each local full replay."""

import json
from collections import defaultdict
from pathlib import Path

import pytest

from gem.parser import ReplayParser
from gem.proto.dota_usermessages_pb2 import CHAT_MESSAGE_RUNE_PICKUP
from gem.proto.netmessages_pb2 import (
    svc_ClearAllStringTables,
    svc_CreateStringTable,
    svc_UpdateStringTable,
)
from gem.state.game_clock import GameClockTracker
from gem.state.game_events import GameEvent

_FIXTURES = Path(__file__).parent / "fixtures" / "opendota"


def _rules(entity):
    return (
        entity.get_float32("m_pGameRules.m_flGameStartTime"),
        entity.get_float32("m_pGameRules.m_fGameTime"),
        entity.get_bool("m_pGameRules.m_bGamePaused"),
        entity.get_int32("m_pGameRules.m_nPauseStartTick"),
        entity.get_int32("m_pGameRules.m_nTotalPausedTicks"),
    )


class _ComparedClock:
    def __init__(self, native):
        self.reference = GameClockTracker()
        self.native = native

    def __getattr__(self, name):
        return getattr(self.reference, name)

    def on_net_tick(self, tick):
        self.native.on_net_tick(tick)
        self.reference.on_net_tick(tick)

    def snapshot_tick_start(self, entity):
        self.native.snapshot_tick_start(_rules(entity) if entity is not None else None)
        self.reference.snapshot_tick_start(entity)
        assert self.native.live()[2:4] == [
            self.reference.tick_start_raw_s,
            self.reference.opendota_start_s,
        ]

    def update(self, entity, tick):
        self.native.update(_rules(entity), tick)
        self.reference.update(entity, tick)
        assert self.native.live()[:2] == [self.reference.raw_time_s, self.reference.game_time_s]

    def observe_game_start(self, entity, tick):
        started = self.reference.observe_game_start(entity, tick)
        assert self.native.observe_game_start(_rules(entity), tick) == started
        return started

    def combat_log_time(self, timestamp, state):
        expected = self.reference.combat_log_time(timestamp, state)
        assert self.native.combat_log_time(timestamp, state) == expected
        return expected

    def finish(self):
        self.native.finish()
        self.reference.finish()
        clock = self.reference.clock
        assert self.native.anchors() == (
            clock.game_start_tick,
            clock.game_start_time_s,
            clock.net_tick_offset,
        )
        assert self.native.pauses() == [(p.start_tick, p.end_tick) for p in clock.pauses]
        assert self.native.live()[4:] == [
            self.reference.combat_log_start_s,
            self.reference.combat_log_time_s,
            self.reference.duration_s,
        ]


class _ComparedParser(ReplayParser):
    def __init__(self, path, native):
        super().__init__(path)
        self.tables = native.StringTables()
        self.events = native.GameEvents()
        self.comparison = _ComparedClock(native.GameClockTracker())
        self._clock = self.comparison
        self.events_seen = 0

    def _dispatch_inner(self, type_id, payload):
        if type_id == svc_CreateStringTable:
            self.tables.create(payload)
        elif type_id == svc_UpdateStringTable:
            self.tables.update(payload)
        elif type_id == svc_ClearAllStringTables:
            self.tables.clear()
        super()._dispatch_inner(type_id, payload)

    def _on_game_event_list(self, msg):
        self.events.register(msg.SerializeToString())
        super()._on_game_event_list(msg)

    def _on_game_event(self, msg):
        schema = self.game_event_manager.get_schema(msg.eventid)
        expected = None
        if schema is not None:
            event = GameEvent(schema, msg)
            expected = (event.name, list(event.to_dict().items()))
            self.events_seen += 1
        assert self.events.event(msg.SerializeToString()) == expected
        super()._on_game_event(msg)


@pytest.mark.integration
@pytest.mark.slow
@pytest.mark.parametrize(
    "reference", sorted(_FIXTURES.glob("*.opendota.json")), ids=lambda p: p.name.split(".")[0]
)
def test_full_replay_state(native_schema, reference):
    replay = reference.with_suffix("").with_suffix(".dem")
    if not replay.is_file():
        pytest.skip(f"full local replay {replay.name} missing")
    parser = _ComparedParser(replay, native_schema)
    tracker = parser.comparison.native
    runes = defaultdict(list)

    def on_chat(event, tick):
        if event.type == CHAT_MESSAGE_RUNE_PICKUP:
            raw = tracker.live()[2]
            assert raw is not None
            runes[event.playerid_1].append((str(event.value), raw, tick))

    parser.on_chat_event(on_chat)
    parser.parse()
    assert parser.parse_error is None
    assert parser.events_seen > 0
    assert {"instancebaseline", "CombatLogNames"} <= parser.string_tables.name_index.keys()
    for table in parser.string_tables.tables.values():
        assert parser.tables.items(table.name) == list(table.items.items())

    start = tracker.live()[3]
    assert start is not None
    players = json.loads(reference.read_text())["players"]
    for player in players:
        slot = player["player_slot"]
        player_id = slot if slot < 128 else slot - 128 + 5
        actual = runes.pop(player_id, [])
        assert [(key, raw - start) for key, raw, _ in actual] == [
            (row["key"], row["time"]) for row in player["runes_log"]
        ]
        for _, _, tick in actual:
            assert tracker.game_seconds_at(tick) == parser.game_clock.game_seconds_at(tick)
            time = tracker.game_time_at(tick)
            assert time == parser.game_clock.game_time_at(tick)
            assert tracker.tick_at(time) == parser.game_clock.tick_at(time)
    assert not runes
