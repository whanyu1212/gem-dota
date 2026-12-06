"""Check the public Rust backend against the Python parser."""

import gc
from hashlib import sha256
from pathlib import Path

import pytest

import gem
from gem.parser import ReplayParser
from gem.results._native_parse import NativeReplayState
from tests.binary.test_native_binary_diff import _build_dem
from tests.test_native_core_messages import _combat
from tests.test_native_replay_diff import _packet

_FIXTURES = Path(__file__).parent / "fixtures"
_TRUNCATED = _FIXTURES / "ti14_finals_g3_xg_vs_falcons_truncated.dem"


@pytest.mark.parametrize(
    "path",
    [
        _TRUNCATED,
        *(
            pytest.param(path, marks=[pytest.mark.integration, pytest.mark.slow])
            for path in sorted((_FIXTURES / "opendota").glob("*.dem"))
        ),
    ],
    ids=lambda path: path.stem,
)
def test_native_parse_matches_python(native_schema, path, monkeypatch):
    expected = sha256(gem.to_json(gem.parse(path)).encode()).hexdigest()

    def fail_python_parse(self):
        pytest.fail("Rust backend called the Python replay parser")

    monkeypatch.setattr(ReplayParser, "parse", fail_python_parse)
    actual = sha256(gem.to_json(gem.parse(path, backend="rust")).encode()).hexdigest()
    assert actual == expected, "Rust and Python produced different match JSON"


@pytest.mark.parametrize(
    "data",
    [
        b"",
        b"bad replay",
        b"PBDEMS2\x00",
        b"PBDEMS2\x00" + bytes(8) + bytes([7, 7, 1, 0xFF]),
        b"PBDEMS2\x00" + bytes(8) + bytes([0x47, 7, 1, 0xFF]),
    ],
    ids=["empty", "wrong-magic", "header-only", "corrupt-protobuf", "corrupt-snappy"],
)
def test_native_parse_preserves_partial_status(native_schema, tmp_path, data):
    path = tmp_path / "partial.dem"
    path.write_bytes(data)
    assert gem.to_json(gem.parse(path, backend="rust")) == gem.to_json(gem.parse(path))


def test_native_parse_missing_path(native_schema, tmp_path):
    with pytest.raises(FileNotFoundError):
        gem.parse(tmp_path / "missing.dem", backend="rust")


@pytest.mark.parametrize(
    "timestamp,error", [(float("nan"), ValueError), (float("inf"), OverflowError)]
)
def test_native_parse_raises_for_nonfinite_clock(native_schema, tmp_path, timestamp, error):
    path = tmp_path / "invalid-clock.dem"
    packet = _packet(_combat(timestamp=timestamp))
    path.write_bytes(_build_dem([(7, 1, packet.SerializeToString())]))
    for backend in ("python", "rust"):
        with pytest.raises(error):
            gem.parse(path, backend=backend)


def test_native_parse_releases_callback_state(native_schema, tmp_path):
    path = tmp_path / "header.dem"
    path.write_bytes(_build_dem([]))
    was_enabled = gc.isenabled()
    gc.disable()
    try:
        before = {id(value) for value in gc.get_objects() if isinstance(value, NativeReplayState)}
        gem.parse(path, backend="rust")
        after = {id(value) for value in gc.get_objects() if isinstance(value, NativeReplayState)}
        assert after <= before
    finally:
        if was_enabled:
            gc.enable()
