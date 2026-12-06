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

    results = gem.parse_many(paths, backend="rust", workers=2, progress=False)

    assert len(results) == len(paths)
    by_path = {result.path: result for result in results}
    assert by_path[missing].match is None
    assert isinstance(by_path[missing].error, FileNotFoundError)
    assert by_path[partial].ok
    assert by_path[partial].match.parse_error is not None
    assert by_path[_TRUNCATED].ok
    assert gem.to_json(by_path[_TRUNCATED].match) == gem.to_json(
        gem.parse(_TRUNCATED, backend="rust")
    )


def test_later_submission_can_finish_first(native_schema, monkeypatch, tmp_path):
    slow = tmp_path / "slow.dem"
    fast = tmp_path / "fast.dem"
    first_result = Event()

    def parse(path, *, backend):
        if path == slow:
            assert first_result.wait(5), "later replay never completed"
        return ParsedMatch()

    monkeypatch.setattr(gem, "parse", parse)
    monkeypatch.setattr("rich.progress.Progress.advance", lambda *args: first_result.set())
    results = gem.parse_many([slow, fast], backend="rust", workers=2)
    assert [result.path for result in results] == [fast, slow]
    assert all(result.ok for result in results)


def test_errors_release_parse_state(native_schema, monkeypatch, tmp_path):
    refs = []

    def decode():
        state = ParsedMatch()
        refs.append(weakref.ref(state))
        raise ValueError("invalid replay data")

    def parse(path, *, backend):
        try:
            decode()
        except ValueError as error:
            raise RuntimeError("could not parse replay") from error

    monkeypatch.setattr(gem, "parse", parse)
    replay = tmp_path / "corrupt.dem"

    [result] = gem.parse_many([replay], backend="rust", progress=False)

    assert isinstance(result.error, RuntimeError)
    assert str(result.error) == "could not parse replay"
    gc.collect()
    assert refs[0]() is None


def test_parquet_matches_single_export(native_batch, tmp_path):
    pytest.importorskip("pyarrow")
    expected = gem.to_parquet(
        gem.parse(_TRUNCATED, backend="rust"),
        tmp_path / "expected",
        include=["opendota"],
        index=True,
    )
    missing = tmp_path / "missing.dem"

    written = gem.parse_many_to_parquet(
        [missing, _TRUNCATED],
        tmp_path / "batch",
        backend="rust",
        workers=2,
        progress=False,
        include=["opendota"],
        index=True,
    )

    assert written == [tmp_path / "batch" / _TRUNCATED.stem / path.name for path in expected]
    assert written
    for actual, reference in zip(written, expected, strict=True):
        pd.testing.assert_frame_equal(pd.read_parquet(actual), pd.read_parquet(reference))


def test_dataframe_forwards_backend(native_batch, tmp_path):
    replay = tmp_path / "partial.dem"
    replay.write_bytes(b"bad replay")
    with pytest.warns(DeprecationWarning, match="parse_many_to_parquet"):
        tables = gem.parse_many_to_dataframe(
            [replay, tmp_path / "missing.dem"], backend="rust", workers=2, progress=False
        )

    assert tables["match"]["match_path"].tolist() == [str(replay)]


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
        results = gem.parse_many(paths, backend="rust", workers=2, progress=False)
        assert len(results) == 2 and all(result.ok for result in results)
        written = gem.parse_many_to_parquet(
            paths, paths[0].parent / "out", backend="rust", workers=2, progress=False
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
