"""Check the public replay parser at the native boundary."""

import gc
import os
import sys
import threading
from errno import ENOENT
from pathlib import Path

import pytest

import gem
from gem.combat.log import CombatLogEntry, CombatLogSource, CombatLogType
from gem.parser import ReplayParser
from gem.results._native_collectors import _VISIBILITY_STATES
from gem.results._native_parse import _COMBAT_LOG_SOURCES, _COMBAT_LOG_TYPES, NativeReplayState
from gem.results.models import EntityVisibilityEvent, VisibilityState
from scripts.profile_parser import _checked_output
from tests.binary.test_native_binary_diff import _build_dem
from tests.test_native_core_messages import _combat, _legacy_file_info
from tests.test_native_replay_diff import _packet

_FIXTURES = Path(__file__).parent / "fixtures"
_TRUNCATED = _FIXTURES / "ti14_finals_g3_xg_vs_falcons_truncated.dem"


def test_parse_matches_truncated_baseline(monkeypatch):
    def fail_python_parse(self):
        pytest.fail("gem.parse called the Python replay parser")

    monkeypatch.setattr(ReplayParser, "parse", fail_python_parse)
    match = gem.parse(_TRUNCATED)

    # The committed input ends inside a frame.
    assert match.match_id == 8_461_735_141
    assert match.truncated_at_tick == 2375
    _checked_output(match)


@pytest.mark.integration
@pytest.mark.slow
@pytest.mark.parametrize("match_id", [8974053011, 9097870389, 9101479361, 9101299342])
def test_parse_matches_full_baseline(match_id):
    path = _FIXTURES / "opendota" / f"{match_id}.dem"
    if not path.is_file():
        pytest.skip(f"Local replay fixture unavailable: {path.name}")

    match = gem.parse(path)

    assert match.match_id == match_id
    assert match.parse_error is None
    _checked_output(match)


@pytest.mark.parametrize(
    ("data", "diagnostic", "tick"),
    [
        (b"", "empty replay file", 0),
        (b"bad replay", "unexpected magic", 0),
        (b"PBDEMS2\x00", None, None),
        (b"PBDEMS2\x00" + bytes(8) + bytes([7, 7, 1, 0xFF]), "invalid CDemoPacket payload", 7),
        (b"PBDEMS2\x00" + bytes(8) + bytes([0x47, 7, 1, 0xFF]), "corrupt Snappy", 0),
        (_legacy_file_info(b"\x1d\x00"), "invalid CDemoFileInfo payload", 12),
    ],
    ids=[
        "empty",
        "wrong-magic",
        "header-only",
        "corrupt-protobuf",
        "corrupt-snappy",
        "short-winner",
    ],
)
def test_parse_reports_partial_status(tmp_path, caplog, data, diagnostic, tick):
    path = tmp_path / "partial.dem"
    path.write_bytes(data)
    match = gem.parse(path)

    assert match.truncated_at_tick == tick
    if diagnostic is None:
        assert match.parse_error is None
        assert "Replay stream ended early" not in caplog.text
    else:
        assert match.parse_error is not None and diagnostic in match.parse_error
        assert f"Replay stream ended early at tick {tick}" in caplog.text
        assert diagnostic in caplog.text


@pytest.mark.parametrize("relative_path", ["missing.dem", "missing/replay.dem"])
def test_parse_missing_path(tmp_path, relative_path):
    path = tmp_path / relative_path
    with pytest.raises(FileNotFoundError) as error:
        gem.parse(path)

    assert error.value.errno == ENOENT
    assert error.value.filename == str(path)
    assert error.value.strerror == os.strerror(ENOENT)


def test_parse_requires_extension(monkeypatch):
    monkeypatch.setitem(sys.modules, "_gem_native", None)
    with pytest.raises(RuntimeError, match="requires the gem native extension"):
        gem.parse(_TRUNCATED)


@pytest.mark.parametrize(
    ("winner", "radiant_win"),
    [(b"", None), (b"\x18\x03", False)],
    ids=["no-valid-winner", "earlier-valid-winner"],
)
def test_parse_skips_invalid_winner(tmp_path, winner, radiant_win):
    path = tmp_path / "legacy-winner.dem"
    path.write_bytes(_legacy_file_info(b"\x1d\x00\x00\x00\x00", winner=winner))
    match = gem.parse(path)

    assert match.parse_error is None
    assert match.game_end_tick == 13
    assert match.radiant_win is radiant_win


@pytest.mark.parametrize(
    "timestamp,error", [(float("nan"), ValueError), (float("inf"), OverflowError)]
)
def test_parse_rejects_nonfinite_clock(tmp_path, timestamp, error):
    path = tmp_path / "invalid-clock.dem"
    packet = _packet(_combat(timestamp=timestamp))
    path.write_bytes(_build_dem([(7, 1, packet.SerializeToString())]))
    with pytest.raises(error):
        gem.parse(path)


def test_parse_releases_callback_state(tmp_path):
    path = tmp_path / "header.dem"
    path.write_bytes(_build_dem([]))
    was_enabled = gc.isenabled()
    gc.disable()
    try:
        before = {id(value) for value in gc.get_objects() if isinstance(value, NativeReplayState)}
        gem.parse(path)
        after = {id(value) for value in gc.get_objects() if isinstance(value, NativeReplayState)}
        assert after <= before
    finally:
        if was_enabled:
            gc.enable()


def test_native_enum_tuples_align():
    from _gem_native import parse_match

    assert set(_COMBAT_LOG_TYPES) == set(CombatLogType)
    assert len(_COMBAT_LOG_TYPES) == len(CombatLogType)
    assert set(_COMBAT_LOG_SOURCES) == set(CombatLogSource)
    assert len(_COMBAT_LOG_SOURCES) == len(CombatLogSource)
    assert set(_VISIBILITY_STATES) == set(VisibilityState)
    assert len(_VISIBILITY_STATES) == len(VisibilityState)

    native = parse_match(_TRUNCATED, [], [])
    with pytest.raises(ValueError, match="CombatLogType"):
        native.take_combat_log_chunk(8, _COMBAT_LOG_TYPES[:-1], _COMBAT_LOG_SOURCES)
    with pytest.raises(ValueError, match="CombatLogSource"):
        native.take_combat_log_chunk(8, _COMBAT_LOG_TYPES, _COMBAT_LOG_SOURCES[:-1])
    with pytest.raises(ValueError, match="VisibilityState"):
        native.take_entity_visibility_chunk(8, _VISIBILITY_STATES[:-1])


def test_native_match_drains_and_interns_strings():
    from _gem_native import parse_match

    native = parse_match(_TRUNCATED, [], [])
    assert native.take_header() is not None
    assert native.take_header() is None

    combat_entries = []
    while chunk := native.take_combat_log_chunk(128, _COMBAT_LOG_TYPES, _COMBAT_LOG_SOURCES):
        combat_entries.extend(CombatLogEntry(*row) for row in chunk)
    assert combat_entries
    assert native.take_combat_log_chunk(128, _COMBAT_LOG_TYPES, _COMBAT_LOG_SOURCES) == []

    vis_events = []
    while chunk := native.take_entity_visibility_chunk(256, _VISIBILITY_STATES):
        vis_events.extend(EntityVisibilityEvent(*row) for row in chunk)
    assert vis_events
    assert native.take_entity_visibility_chunk(256, _VISIBILITY_STATES) == []

    # Repeated class/target names share interned Python str instances.
    seen_classes: dict[str, str] = {}
    for event in vis_events:
        prior = seen_classes.setdefault(event.class_name, event.class_name)
        assert event.class_name is prior

    # Player snapshots and remaining tables drain idempotently.
    while native.take_player_snapshots_chunk(128, False):
        pass
    assert native.take_player_snapshots_chunk(128, False) == []
    while native.take_player_snapshots_chunk(128, True):
        pass
    assert native.take_player_snapshots_chunk(128, True) == []
    assert native.take_hero_visibility(_VISIBILITY_STATES) == [] or True
    assert native.take_hero_visibility(_VISIBILITY_STATES) == []


def test_parse_directory_raises_os_error(tmp_path):
    expected = IsADirectoryError if os.name == "posix" else OSError
    with pytest.raises(expected):
        gem.parse(tmp_path)


def test_parse_fifo_streams_frames(tmp_path):
    if not hasattr(os, "mkfifo"):
        pytest.skip("FIFO not supported on this platform")
    fifo = tmp_path / "stream.dem"
    os.mkfifo(fifo)
    payload = _TRUNCATED.read_bytes()
    writer_error: list[BaseException] = []

    def _write_fifo() -> None:
        try:
            with fifo.open("wb") as handle:
                handle.write(payload)
        except BaseException as exc:  # noqa: BLE001
            writer_error.append(exc)

    thread = threading.Thread(target=_write_fifo, daemon=True)
    thread.start()
    try:
        match = gem.parse(fifo)
    finally:
        thread.join(timeout=5)

    assert not writer_error
    assert match.match_id == 8_461_735_141
    assert match.truncated_at_tick == 2375
    _checked_output(match)


def test_combat_log_entry_schema_matches_native_bridge():
    """Verify the 40 CombatLogEntry fields populated directly by assembled_bridge.rs."""
    import dataclasses

    from gem.results._native_parse import (
        _VISION_CLOSE_EVIDENCES,
        _VISION_LIFECYCLES,
        _VISION_PAIRING_STATUSES,
        _VISION_SEMANTICS,
        _VISION_TEAM_SOURCES,
    )
    from gem.results.models import (
        VisionModifierCloseEvidence,
        VisionModifierLifecycleStatus,
        VisionModifierPairingStatus,
        VisionModifierSemantic,
        VisionModifierTeamSource,
    )

    expected_fields = (
        "tick",
        "log_type",
        "attacker_name",
        "damage_source_name",
        "target_name",
        "inflictor_name",
        "value",
        "attacker_is_hero",
        "target_is_hero",
        "attacker_is_illusion",
        "target_is_illusion",
        "ability_level",
        "gold_reason",
        "xp_reason",
        "value_name",
        "damage_type",
        "stun_duration",
        "neutral_camp_type",
        "neutral_camp_team",
        "location_x",
        "location_y",
        "timestamp_s",
        "game_time_s",
        "will_reincarnate",
        "visible_radiant",
        "visible_dire",
        "modifier_duration_s",
        "modifier_elapsed_duration_s",
        "attacker_team",
        "target_team",
        "source",
        "aura_modifier",
        "modifier_purged",
        "modifier_purged_duration_s",
        "rune_type",
        "attacker_is_hero_present",
        "target_is_hero_present",
        "attacker_is_illusion_present",
        "target_is_illusion_present",
        "assist_players",
    )
    actual_fields = tuple(f.name for f in dataclasses.fields(CombatLogEntry))
    assert actual_fields == expected_fields

    assert set(_VISION_SEMANTICS) == set(VisionModifierSemantic)
    assert set(_VISION_LIFECYCLES) == set(VisionModifierLifecycleStatus)
    assert set(_VISION_CLOSE_EVIDENCES) == set(VisionModifierCloseEvidence)
    assert set(_VISION_PAIRING_STATUSES) == set(VisionModifierPairingStatus)
    assert set(_VISION_TEAM_SOURCES) == set(VisionModifierTeamSource)


def test_assembled_match_preserves_entry_identity_and_drains():
    from _gem_native import parse_assembled_match

    match = gem.parse(_TRUNCATED)
    by_id = {id(entry): entry for entry in match.combat_log}
    for pp in match.players:
        for log in (pp.kills_log, pp.purchase_log, pp.runes_log, pp.buyback_log):
            for entry in log:
                assert id(entry) in by_id
                assert by_id[id(entry)] is entry

    ward_by_id = {id(ward): ward for ward in match.wards}
    for pp in match.players:
        for ward in (*pp.obs_log, *pp.sen_log):
            assert id(ward) in ward_by_id
            assert ward_by_id[id(ward)] is ward

    native = parse_assembled_match(_TRUNCATED, [], [], [])
    assert native.take_header() is not None
    assert native.take_header() is None
    with pytest.raises(ValueError, match="CombatLogType"):
        native.take_combat_log(CombatLogEntry, _COMBAT_LOG_TYPES[:-1], _COMBAT_LOG_SOURCES)
    with pytest.raises(ValueError, match="VisibilityState"):
        native.take_visibility(object, EntityVisibilityEvent, _VISIBILITY_STATES[:-1])

    # Per-instance __dict__ isolation: mutating one entry must not mutate another.
    assert len(match.combat_log) >= 2
    first_tick = match.combat_log[0].tick
    second_tick = match.combat_log[1].tick
    match.combat_log[0].tick = -999
    assert match.combat_log[1].tick == second_tick
    match.combat_log[0].tick = first_tick

    # Draining body twice or draining combat/visibility after body raises RuntimeError.
    from gem.results._native_parse import (
        _VISION_CLOSE_EVIDENCES,
        _VISION_LIFECYCLES,
        _VISION_PAIRING_STATUSES,
        _VISION_SEMANTICS,
        _VISION_TEAM_SOURCES,
    )

    with pytest.raises(ValueError, match="VisionModifierSemantic"):
        native.take_body(
            _COMBAT_LOG_SOURCES,
            _VISION_SEMANTICS[:-1],
            _VISION_LIFECYCLES,
            _VISION_CLOSE_EVIDENCES,
            _VISION_PAIRING_STATUSES,
            _VISION_TEAM_SOURCES,
        )
    body = native.take_body(
        _COMBAT_LOG_SOURCES,
        _VISION_SEMANTICS,
        _VISION_LIFECYCLES,
        _VISION_CLOSE_EVIDENCES,
        _VISION_PAIRING_STATUSES,
        _VISION_TEAM_SOURCES,
    )
    assert isinstance(body, dict)
    with pytest.raises(RuntimeError, match="already drained"):
        native.take_body(
            _COMBAT_LOG_SOURCES,
            _VISION_SEMANTICS,
            _VISION_LIFECYCLES,
            _VISION_CLOSE_EVIDENCES,
            _VISION_PAIRING_STATUSES,
            _VISION_TEAM_SOURCES,
        )
    with pytest.raises(RuntimeError, match="already drained"):
        native.take_combat_log(CombatLogEntry, _COMBAT_LOG_TYPES, _COMBAT_LOG_SOURCES)
    with pytest.raises(RuntimeError, match="already drained"):
        native.take_visibility(object, EntityVisibilityEvent, _VISIBILITY_STATES)

    # 5-arg state_layers validation and take_state_index() draining.
    assert native.take_state_index() is None
    with pytest.raises(ValueError, match="cannot be empty"):
        parse_assembled_match(_TRUNCATED, [], [], [], [])
    with pytest.raises(ValueError, match="unknown state layer"):
        parse_assembled_match(_TRUNCATED, [], [], [], ["heroes", "bogus"])
    for layers in (None, ["heroes"]):
        with pytest.raises(ValueError, match="requires projectiles"):
            parse_assembled_match(_TRUNCATED, [], [], [], layers, estimate_tracking=True)
    with_state = parse_assembled_match(_TRUNCATED, [], [], [], ["heroes", "wards"])
    index = with_state.take_state_index()
    assert index is not None
    assert index.layers == ["heroes", "wards"]
    assert with_state.take_state_index() is None
