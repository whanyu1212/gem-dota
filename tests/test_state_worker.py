"""Offline checks for scripts/_state_worker.py and the physical prefix comparison."""

from __future__ import annotations

import hashlib
import json
import subprocess
import sys
from pathlib import Path
from types import SimpleNamespace

import pyarrow as pa
import pyarrow.parquet as pq
import pytest

from scripts import _state_worker as worker, benchmark_state_export as benchmark


@pytest.mark.parametrize(
    "bad", [None, "archive_sha256", "archive_size_bytes", "dem_sha256", "dem_size_bytes"]
)
def test_stage_rejects_either_damaged_copy(tmp_path, monkeypatch, bad):
    # The staging helper also accepts an uncompressed Source 2 stream.
    monkeypatch.setattr(worker, "_REPLAYS", tmp_path)
    data = b"PBDEMS2\0test"
    archive = tmp_path / "42.dem.bz2"
    archive.write_bytes(data)
    row = {"match_id": 42, "dem": "42.dem"}
    for name in ("archive", "dem"):
        row[name + "_size_bytes"] = len(data)
        row[name + "_sha256"] = hashlib.sha256(data).hexdigest()
    if bad:
        row[bad] = 1 if bad.endswith("bytes") else "0" * 64
        with pytest.raises((ValueError, RuntimeError), match="mismatch"):
            worker._stage(row)
        assert not (tmp_path / "42.dem").exists()
        assert archive.is_file()
    else:
        worker._stage(row)
        assert (tmp_path / "42.dem").read_bytes() == data
        assert not archive.exists()


def test_compare_detects_value_only_changes_and_missing_tables(tmp_path):
    a = tmp_path / "baseline"
    b = tmp_path / "candidate"
    a.mkdir()
    b.mkdir()
    for root in (a, b):
        pq.write_table(pa.table({"hp": [None, 50]}), root / "same.parquet")
    pq.write_table(pa.table({"hp": [50, 51]}), a / "status.parquet")
    pq.write_table(pa.table({"hp": [51, 50]}), b / "status.parquet")
    pq.write_table(pa.table({"id": [1]}), a / "missing.parquet")
    for root, version in ((a, "0.18.2"), (b, "0.18.3")):
        pq.write_table(pa.table({"gem_version": [version]}), root / "state_metadata.parquet")
    assert worker._changed_tables(a, b) == ["missing", "state_metadata", "status"]


@pytest.mark.parametrize("reverse", [True, False])
def test_pair_isolates_revisions_and_discards_payloads(monkeypatch, reverse):
    order = []
    roots = []

    def run(cmd, **kwargs):
        assert kwargs["check"] and kwargs["timeout"] > 0
        name = cmd[0].split("/")[0]
        order.append(name)
        assert cmd[2:5] == ["scripts._state_worker", "42.dem", "six"]
        roots.append(Path(cmd[5]))
        result = {"name": name}
        if len(order) == 2:
            assert Path(cmd[6]) == roots[0]
            result["changed_tables"] = ["state_units"]
        return subprocess.CompletedProcess(cmd, 0, json.dumps(result))

    monkeypatch.setattr(subprocess, "run", run)
    data = worker._pair({"dem": "42.dem"}, "six", reverse)
    assert order == (["candidate", "baseline"] if reverse else ["baseline", "candidate"])
    assert data["baseline"] == {"name": "baseline"}
    assert data["candidate"] == {"name": "candidate"}
    assert data["changed_tables"] == ["state_units"]
    assert not roots[0].parent.exists()


def test_neutral_prefix_checks_the_last_packet_and_horn(tmp_path, monkeypatch):
    source = tmp_path / "42.dem"
    source.write_bytes(b"earlierlater")
    full = SimpleNamespace(match_id=42, at=lambda tick: tick)

    def parse(path, *, state):
        assert path.name == "cut.dem" and path.read_bytes() == b"earlier"
        assert state.movement_hz == 30 and not state.estimate_tracking
        return SimpleNamespace(
            match_id=42,
            game_end_tick=2500,
            parse_error=None,
            truncated_at_tick=None,
            at=lambda tick: -1 if tick in (200, 2500) else tick,
        )

    monkeypatch.setattr(benchmark.gem, "parse", parse)
    data = benchmark._prefix(
        full,
        source,
        benchmark._MODES["30hz"],
        tmp_path,
        {"horn": 200, "cut_tick": 2500, "cut_bytes": 7},
    )
    assert data == {"prefix_checks": 18, "prefix_mismatches": [200, 2500]}


@pytest.mark.parametrize("fail", [False, True])
def test_sweep_verifies_every_input_before_comparing_modes(monkeypatch, fail):
    rows = [{"match_id": 1}, {"match_id": 2}]
    staged = set()

    def compare(row, mode, reverse):
        assert staged == {1, 2}
        if fail:
            raise ValueError("comparison failed")
        return row["match_id"], mode, reverse

    monkeypatch.setattr(worker, "_stage", lambda row: staged.add(row["match_id"]))
    monkeypatch.setattr(worker, "_pair", compare)
    plan = {"workers": 2, "modes": ["six", "30hz"]}
    if fail:
        with pytest.raises(ValueError, match="comparison failed"):
            worker._sweep(plan, rows)
    else:
        assert sorted(worker._sweep(plan, rows)) == [
            (1, "30hz", False),
            (1, "six", False),
            (2, "30hz", True),
            (2, "six", True),
        ]


def test_worker_round_trip_from_committed_fixture(tmp_path, monkeypatch, capsys):
    if sys.platform == "win32":
        # Only the Linux benchmark host has POSIX resource counters.
        usage = SimpleNamespace(ru_maxrss=1)
        resource = SimpleNamespace(getrusage=lambda _: usage, RUSAGE_SELF=0)
        monkeypatch.setitem(sys.modules, "resource", resource)
    # The committed sample ends mid-frame. Retain through its last complete packet.
    source = Path(__file__).parent / "fixtures/ti14_finals_g3_xg_vs_falcons_truncated.dem"
    path = tmp_path / "8461735141.dem"
    path.write_bytes(source.read_bytes()[:5_241_481])
    row = {
        "match_id": 8461735141,
        "dem": path.name,
        "dem_size_bytes": path.stat().st_size,
        "dem_sha256": hashlib.sha256(path.read_bytes()).hexdigest(),
    }
    manifest = tmp_path / "tests/fixtures/opendota/manifest.json"
    manifest.parent.mkdir(parents=True)
    manifest.write_text(json.dumps({"matches": [row]}))
    monkeypatch.setattr(benchmark, "__file__", str(tmp_path / "scripts/benchmark_state_export.py"))
    monkeypatch.setattr(worker, "_REPLAYS", tmp_path)
    worker._measure(path.name, "six", tmp_path / "out", None)
    result = json.loads(capsys.readouterr().out)
    assert result["last_tick"] == 2375 and result["checks"] > 0
    assert not result["mismatches"] and not result["ordering_errors"]
    assert result["prefix_checks"] == 0
    assert "records" not in result and result["examples"] == []
    assert "state_tracking_estimates" not in result["rows"]


def test_measure_keeps_mismatch_locations_without_values(tmp_path, monkeypatch, capsys):
    def run(path, config, root, *, check_prefix, hero_coverage, bex_mechanics):
        assert not hero_coverage and not bex_mechanics
        assert check_prefix and config.estimate_tracking
        return {
            "examples": [{"tick": 10, "field": "heroes[0].hp", "expected": "10", "actual": "12"}],
            "records": {"heroes": 120},
        }

    monkeypatch.setattr(benchmark, "_run", run)
    worker._measure("42.dem", "full", tmp_path / "out", None)
    assert json.loads(capsys.readouterr().out) == {
        "examples": [{"tick": 10, "field": "heroes[0].hp"}]
    }
