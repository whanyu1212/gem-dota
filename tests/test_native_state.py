"""Differential coverage for the internal Rust replay-state engine."""

import pytest
import snappy

from gem.proto.gameevents_pb2 import CMsgSource1LegacyGameEvent, CMsgSource1LegacyGameEventList
from gem.proto.netmessages_pb2 import CSVCMsg_CreateStringTable, CSVCMsg_UpdateStringTable
from gem.state.game_events import GameEventManager
from gem.state.string_table import StringTables, handle_create, handle_update
from tests.test_string_table import _build_entry_bits, _pack_bits


@pytest.mark.parametrize("varint", [False, True])
@pytest.mark.parametrize("sent_key", [None, "", "replacement"])
def test_table_updates_match_python(native_schema, varint, sent_key):
    native = native_schema.StringTables()
    reference = StringTables()
    bits = _build_entry_bits(
        incr=False,
        jump=1,
        key="árbol",
        flags=1,
        compressed=True,
        value=snappy.compress(b"base"),
        varint_bit_counts=varint,
    )
    create = CSVCMsg_CreateStringTable(
        name="instancebaseline",
        num_entries=1,
        flags=1,
        using_varint_bitcounts=varint,
        data_compressed=True,
        string_data=snappy.compress(_pack_bits(bits)),
    )
    native.create(create.SerializeToString())
    table = handle_create(create, reference)
    assert native.items(table.name) == list(table.items.items())
    bits = _build_entry_bits(incr=False, jump=1, key=sent_key)
    bits += _build_entry_bits(incr=True, history_pos=0, history_size=2, history_suffix="!")
    update = CSVCMsg_UpdateStringTable(num_changed_entries=2, string_data=_pack_bits(bits))
    native.update(update.SerializeToString())
    handle_update(update, reference)
    assert (
        native.items(table.name)
        == list(table.items.items())
        == [(2, ("árbol", b"")), (3, ("ár!", b""))]
    )


def test_table_failures_are_atomic(native_schema):
    tables = native_schema.StringTables()
    with pytest.raises(KeyError):
        tables.update(b"")
    for data, error in [(b"LZSS", NotImplementedError), (b"corrupt", ValueError)]:
        create = CSVCMsg_CreateStringTable(name="bad", data_compressed=True, string_data=data)
        with pytest.raises(error):
            tables.create(create.SerializeToString())
    initial = _build_entry_bits(incr=True, key="old", value=b"keep")
    create = CSVCMsg_CreateStringTable(
        name="CombatLogNames", num_entries=1, string_data=_pack_bits(initial)
    )
    assert tables.create(create.SerializeToString()) == 0
    update = CSVCMsg_UpdateStringTable(num_changed_entries=4, string_data=b"\x01")
    with pytest.raises(EOFError, match="after 1 of 4 entries"):
        tables.update(update.SerializeToString())
    assert tables.items("CombatLogNames") == [(0, ("old", b"keep"))]
    tables.clear()
    assert tables.items("CombatLogNames") is None
    assert tables.create(create.SerializeToString()) == 0


def test_event_dispatch_matches_python(native_schema):
    manager = GameEventManager()
    native = native_schema.GameEvents()
    schemas = CMsgSource1LegacyGameEventList()
    desc = schemas.descriptors.add(eventid=3, name="player_event")
    event = CMsgSource1LegacyGameEvent(eventid=3)
    assert native.event(event.SerializeToString()) is None
    for kind, (field, value) in enumerate(
        [
            ("val_string", "hero"),
            ("val_float", 1.5),
            ("val_long", -99999),
            ("val_short", -12),
            ("val_byte", 245),
            ("val_bool", True),
            ("val_uint64", 2**64 - 1),
            ("val_long", 54321),
            ("val_short", -321),
        ],
        1,
    ):
        desc.keys.add(name=f"field{kind}", type=kind)
        event.keys.add(type=0, **{field: value})
    desc.keys.add(name="missing", type=99)
    manager.register_schema(
        {
            "eventid": desc.eventid,
            "name": desc.name,
            "keys": [{"type": k.type, "name": k.name} for k in desc.keys],
        }
    )
    received = []
    manager.on_game_event(desc.name, lambda e: received.append((e.name, list(e.to_dict().items()))))
    manager.dispatch(event)
    native.register(schemas.SerializeToString())
    assert native.event(event.SerializeToString()) == received[0]
    event.keys.add()
    with pytest.raises(ValueError, match="unsupported game event key type 99"):
        native.event(event.SerializeToString())


def test_history_wrap_and_insertion(native_schema):
    tables = native_schema.StringTables()
    reference = StringTables()
    entries = [_build_entry_bits(incr=False, jump=1, key="first")]
    entries.extend(_build_entry_bits(incr=True, key=f"k{i:02}") for i in range(32))
    entries.append(_build_entry_bits(incr=True, history_pos=0, history_size=3, history_suffix="!"))
    create = CSVCMsg_CreateStringTable(
        name="CombatLogNames",
        num_entries=len(entries),
        string_data=_pack_bits([bit for entry in entries for bit in entry]),
    )
    tables.create(create.SerializeToString())
    table = handle_create(create, reference)
    update = CSVCMsg_UpdateStringTable(num_changed_entries=1, string_data=b"\x01")
    tables.update(update.SerializeToString())
    handle_update(update, reference)
    assert tables.items(table.name) == list(table.items.items())
    assert tables.items(table.name)[-2:] == [(35, ("k00!", b"")), (0, ("", b""))]


@pytest.mark.parametrize("width", [0, 5, 8, 31, 257])
def test_fixed_width_values(native_schema, width):
    bits = _build_entry_bits(incr=True, key="fixed")
    bits[-1] = 1
    bits.extend(i % 2 for i in range(width))
    tables = native_schema.StringTables()
    create = CSVCMsg_CreateStringTable(
        name="fixed",
        flags=1,
        user_data_fixed_size=True,
        user_data_size_bits=width,
        num_entries=1,
        string_data=_pack_bits(bits),
    )
    tables.create(create.SerializeToString())
    expected = handle_create(create, StringTables())
    assert tables.items("fixed") == list(expected.items.items())


def test_tick_start_and_pauses(native_schema):
    clock = native_schema.GameClockTracker()
    rules = (10.5, None, False, 0, 0)
    assert clock.tick_at(0) is None
    clock.snapshot_tick_start(rules)
    assert clock.live()[2:4] == [None, None]
    clock.on_net_tick(390)
    assert clock.observe_game_start(rules, 300)
    clock.snapshot_tick_start(rules)
    assert clock.live()[:4] == [13, 2, 13, 11]
    clock.on_net_tick(392)
    clock.update((10.5, None, True, 391, 1), 302)
    assert not clock.observe_game_start((10.5, None, True, 391, 2), 302)
    clock.on_net_tick(492)
    clock.update((10.5, None, False, 391, 101), 402)
    assert clock.pauses() == [(301, 402)]
    assert clock.combat_log_time(12.5, 5) == 0
    assert clock.combat_log_time(23.5, 6) == 11
    assert clock.combat_log_time(25, 6) == 12
    assert clock.live()[3:] == [11, 13, 12, 11]
    clock.snapshot_tick_start((10.5, 30.5, False, None, None))
    assert clock.live()[2] == 31
    clock.update((None, None, True, None, None), 403)
    clock.finish()
    clock.finish()
    assert clock.pauses() == [(301, 402), (403, None)]
    assert clock.tick_at(500) is None


@pytest.mark.parametrize(
    "value, error", [(float("inf"), OverflowError), (float("nan"), ValueError)]
)
def test_nonfinite_clock_values(native_schema, value, error):
    clock = native_schema.GameClockTracker()
    assert clock.tick_at(value) is None
    with pytest.raises(error):
        clock.combat_log_time(value, 5)
    clock.observe_game_start((10.5, None, None, None, None), 100)
    with pytest.raises(error):
        clock.tick_at(value)
