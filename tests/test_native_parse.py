"""Check the public replay parser at the native boundary."""

import gc
import os
import sys
from errno import ENOENT
from pathlib import Path

import pytest

import gem
from gem.parser import ReplayParser
from gem.results._native_parse import NativeReplayState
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
    assert match.match_id == 4166767845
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
