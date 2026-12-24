"""Exercise batch parsing through the installed native extension."""

import gc
import subprocess
import sys
import weakref
from pathlib import Path
from textwrap import dedent
from threading import Event

import pandas as pd
import pytest

import gem
from gem.parser import ReplayParser
from gem.results.models import ParsedMatch

_TRUNCATED = Path(__file__).parent / "fixtures/ti14_finals_g3_xg_vs_falcons_truncated.dem"


@pytest.fixture
def native_batch(native_schema, monkeypatch):
    def fail_python_parse(self):
        pytest.fail("Rust batch called the Python replay parser")

    monkeypatch.setattr(ReplayParser, "parse", fail_python_parse)


def test_results_isolate_replay_errors(native_batch, tmp_path):
    partial = tmp_path / "partial.dem"
    partial.write_bytes(b"bad replay")
    missing = tmp_path / "missing.dem"
    paths = [missing, _TRUNCATED, partial]

    results = gem.parse_many(paths, workers=2, progress=False)

    assert len(results) == len(paths)
    by_path = {result.path: result for result in results}
    assert by_path[missing].match is None
    assert isinstance(by_path[missing].error, FileNotFoundError)
    assert by_path[partial].ok
    assert by_path[partial].match.parse_error is not None
    assert by_path[_TRUNCATED].ok
    assert not by_path[_TRUNCATED].match.state_layers
    assert gem.to_json(by_path[_TRUNCATED].match) == gem.to_json(gem.parse(_TRUNCATED))


def test_explicit_false_disables_batch_state(native_batch):
    [result] = gem.parse_many([_TRUNCATED], state=False, progress=False)
    assert result.ok
    assert not result.match.state_layers
    with pytest.raises(RuntimeError, match="state=True"):
        result.match.at(tick=2000)


@pytest.mark.parametrize("invalid", ["heroes", 0, None])
def test_invalid_state_rejected_before_parsing(monkeypatch, invalid):
    def unexpected_parse(*args, **kwargs):
        pytest.fail("invalid batch started parsing")

    monkeypatch.setattr(gem, "parse", unexpected_parse)
    with pytest.raises(TypeError, match="bool or StateConfig"):
        gem.parse_many([_TRUNCATED], state=invalid, progress=False)


@pytest.mark.parametrize(
    "state",
    [
        True,
        gem.StateConfig.from_layers("heroes", "wards"),
        gem.StateConfig.from_layers("couriers"),
        gem.StateConfig(movement_hz=7),
        gem.StateConfig.from_layers("creeps"),
        gem.StateConfig.from_layers("projectiles", estimate_tracking=True),
    ],
)
def test_batch_state_matches_single_parse_despite_missing_file(native_batch, tmp_path, state):
    missing = tmp_path / "missing.dem"
    results = gem.parse_many([missing, _TRUNCATED], workers=2, state=state, progress=False)
    by_path = {result.path: result for result in results}
    assert isinstance(by_path[missing].error, FileNotFoundError)
    assert by_path[missing].match is None
    match = by_path[_TRUNCATED].match
    single = gem.parse(_TRUNCATED, state=state)
    assert match.state_layers == single.state_layers
    assert match.at(tick=2000) == single.at(tick=2000)
    assert gem.to_json(match) == gem.to_json(gem.parse(_TRUNCATED))


@pytest.mark.integration
@pytest.mark.slow
def test_batch_keeps_independent_courier_histories(
    native_batch, short_replay_path, patch_741_replay_path
):
    paths = [short_replay_path, patch_741_replay_path]
    config = gem.StateConfig.from_layers("couriers")
    results = gem.parse_many(paths, workers=2, state=config, progress=False)
    matches = {result.path: result.match for result in results if result.complete}
    assert set(matches) == set(paths)
    for path in paths:
        match = matches[path]
        single = gem.parse(path, state=config)
        assert match.at("05:00") == single.at(300)
        death = single.courier_deaths[0].tick
        for tick in (death - 1, death):
            snapshot = match.at(tick=tick)
            assert snapshot == single.at(tick=tick)
            assert snapshot.couriers and not snapshot.heroes
            assert all(c.status_tick <= tick for c in snapshot.couriers)


def test_later_submission_can_finish_first(native_schema, monkeypatch, tmp_path):
    slow = tmp_path / "slow.dem"
    fast = tmp_path / "fast.dem"
    first_result = Event()

    def parse(path):
        if path == slow:
            assert first_result.wait(5), "later replay never completed"
        return ParsedMatch()

    monkeypatch.setattr(gem, "parse", parse)
    monkeypatch.setattr("rich.progress.Progress.advance", lambda *args: first_result.set())
    results = gem.parse_many([slow, fast], workers=2)
    assert [result.path for result in results] == [fast, slow]
    assert all(result.ok for result in results)


def test_errors_release_parse_state(native_schema, monkeypatch, tmp_path):
    refs = []

    def decode():
        state = ParsedMatch()
        refs.append(weakref.ref(state))
        raise ValueError("invalid replay data")

    def parse(path):
        try:
            decode()
        except ValueError as error:
            raise RuntimeError("could not parse replay") from error

    monkeypatch.setattr(gem, "parse", parse)
    replay = tmp_path / "corrupt.dem"

    [result] = gem.parse_many([replay], progress=False)

    assert isinstance(result.error, RuntimeError)
    assert str(result.error) == "could not parse replay"
    gc.collect()
    assert refs[0]() is None


def test_parquet_matches_single_export(native_batch, tmp_path):
    pytest.importorskip("pyarrow")
    expected = gem.to_parquet(
        gem.parse(_TRUNCATED),
        tmp_path / "expected",
        include=["opendota"],
        index=True,
    )
    missing = tmp_path / "missing.dem"

    written = gem.parse_many_to_parquet(
        [missing, _TRUNCATED],
        tmp_path / "batch",
        workers=2,
        progress=False,
        include=["opendota"],
        index=True,
    )

    assert written == [tmp_path / "batch" / _TRUNCATED.stem / path.name for path in expected]
    assert written
    for actual, reference in zip(written, expected, strict=True):
        pd.testing.assert_frame_equal(pd.read_parquet(actual), pd.read_parquet(reference))


def test_parquet_subprocess_workers_respect_tables(native_batch, tmp_path):
    pytest.importorskip("pyarrow")
    selected = ["match", "player_summary", "player_gold_ledger"]
    first = tmp_path / "one.dem"
    second = tmp_path / "two.dem"
    raw = _TRUNCATED.read_bytes()
    first.write_bytes(raw)
    second.write_bytes(raw)

    expected = gem.to_parquet(gem.parse(_TRUNCATED), tmp_path / "expected", tables=selected)
    written = gem.parse_many_to_parquet(
        [first, second],
        tmp_path / "batch",
        workers=2,
        progress=False,
        tables=selected,
    )

    assert len(written) == 2 * len(selected)
    for stem in ("one", "two"):
        files = sorted((tmp_path / "batch" / stem).glob("*.parquet"))
        assert sorted(p.stem for p in files) == sorted(selected)
        for ref in expected:
            pd.testing.assert_frame_equal(
                pd.read_parquet(tmp_path / "batch" / stem / ref.name),
                pd.read_parquet(ref),
            )


@pytest.mark.parametrize("mode", ["stdin", "script"])
def test_runs_without_main_guard(native_schema, tmp_path, mode):
    pytest.importorskip("pyarrow")
    paths = [tmp_path / "first.dem", tmp_path / "second.dem"]
    for path in paths:
        path.write_bytes(b"bad replay")
    script = dedent("""\
        import multiprocessing
        import sys
        from pathlib import Path

        import gem

        multiprocessing.set_start_method("spawn")
        paths = [Path(arg) for arg in sys.argv[1:]]
        results = gem.parse_many(paths, workers=2, progress=False)
        assert len(results) == 2 and all(result.ok for result in results)
        written = gem.parse_many_to_parquet(
            paths, paths[0].parent / "out", workers=2, progress=False
        )
        assert {path.parent.name for path in written} == {"first", "second"}
        assert all(path.is_file() for path in written)
        """)
    script_path = tmp_path / "unguarded.py"
    if mode == "script":
        script_path.write_text(script, encoding="utf-8")

    result = subprocess.run(
        [sys.executable, "-" if mode == "stdin" else str(script_path), *(str(p) for p in paths)],
        input=script if mode == "stdin" else None,
        capture_output=True,
        text=True,
        timeout=30,
        check=False,
    )

    assert result.returncode == 0, result.stderr


def test_subprocess_duplicate_stems_roundtrip(native_batch, tmp_path):
    pytest.importorskip("pyarrow")
    dir_a = tmp_path / "a"
    dir_b = tmp_path / "b"
    dir_c = tmp_path / "c"
    for d in (dir_a, dir_b, dir_c):
        d.mkdir()
    first = dir_a / "dup.dem"
    second = dir_b / "dup.dem"
    other = dir_c / "other.dem"
    for target in (first, second, other):
        target.write_bytes(_TRUNCATED.read_bytes())

    expected = gem.to_parquet(gem.parse(_TRUNCATED), tmp_path / "expected")
    written = gem.parse_many_to_parquet(
        [first, second, other],
        tmp_path / "out",
        workers=2,
        progress=False,
    )
    assert {p.parent.name for p in written} == {"dup", "other"}
    assert len(written) == 3 * len(expected)
    for stem in ("dup", "other"):
        for ref in expected:
            pd.testing.assert_frame_equal(
                pd.read_parquet(tmp_path / "out" / stem / ref.name),
                pd.read_parquet(ref),
            )


def test_subprocess_export_error_propagates(native_batch, tmp_path):
    pytest.importorskip("pyarrow")
    blocker = tmp_path / "not_a_dir"
    blocker.write_text("file blocking output directory")
    r1 = tmp_path / "one.dem"
    r2 = tmp_path / "two.dem"
    r1.write_bytes(b"bad replay")
    r2.write_bytes(b"bad replay")

    with pytest.raises(OSError):
        gem.parse_many_to_parquet([r1, r2], blocker, workers=2, progress=False)


def test_subprocess_worker_recycling_and_cleanup(native_batch, tmp_path):
    pytest.importorskip("pyarrow")
    from gem.replays.batch import _SubprocessParquetPool

    replays = []
    for name in ("one", "two", "three"):
        p = tmp_path / f"{name}.dem"
        p.write_bytes(b"bad replay")
        replays.append(p)

    pool = _SubprocessParquetPool(
        2,
        output_dir=tmp_path / "out",
        include=(),
        index=False,
        max_tasks_per_child=1,
    )
    pids: set[int] = set()
    procs = []
    try:
        pool.submit(replays[0])
        pool.submit(replays[1])
        for worker in pool._workers:
            pids.add(worker.proc.pid)
            procs.append(worker.proc)

        done_paths: list[Path] = []
        while len(done_paths) < 2:
            for path, written in pool.wait_completed(timeout=30.0):
                assert written
                done_paths.append(path)

        # Submitting a third replay must recycle one of the completed workers.
        pool.submit(replays[2])
        for worker in pool._workers:
            pids.add(worker.proc.pid)
            procs.append(worker.proc)
        assert len(pids) == 3

        while len(done_paths) < 3:
            for path, written in pool.wait_completed(timeout=30.0):
                assert written
                done_paths.append(path)
    finally:
        pool.close(abort=False)

    assert all(proc.poll() is not None for proc in procs)


def test_subprocess_worker_crash_raises(native_batch, tmp_path):
    from gem.replays.batch import _SubprocessParquetPool

    replay = tmp_path / "crash.dem"
    replay.write_bytes(_TRUNCATED.read_bytes())

    pool = _SubprocessParquetPool(
        2,
        output_dir=tmp_path / "out",
        include=(),
        index=False,
    )
    try:
        pool.submit(replay)
        worker = pool._workers[0]
        worker.proc.kill()
        with pytest.raises(RuntimeError, match="exited unexpectedly"):
            pool.wait_completed(timeout=10.0)
    finally:
        pool.close(abort=True)
    assert worker.proc.poll() is not None
