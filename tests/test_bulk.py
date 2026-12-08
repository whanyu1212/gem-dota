"""Tests for gem.replays.batch — parallel replay parsing."""

from __future__ import annotations

import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from unittest.mock import patch

import pytest

import gem
from gem.replays.batch import ParseResult, _collect_paths, parse_many
from gem.results.models import ParsedMatch

# Fake single-replay parsers for tests that exercise the real batch worker pool.


def _ok(path: Path) -> ParsedMatch:
    return ParsedMatch(match_id=int(path.stem) if path.stem.isdigit() else 0)


def _fail(path: Path) -> ParsedMatch:
    raise ValueError("corrupt replay")


def _mixed(path: Path) -> ParsedMatch:
    return _fail(path) if path.name == "bad.dem" else _ok(path)


@pytest.mark.parametrize(
    "entrypoint", ["parse_many", "parse_many_to_dataframe", "parse_many_to_parquet"]
)
@pytest.mark.filterwarnings("ignore:parse_many_to_dataframe is deprecated:DeprecationWarning")
def test_missing_extension_starts_no_workers(tmp_path, monkeypatch, entrypoint):
    replays = [tmp_path / "one.dem", tmp_path / "two.dem"]
    for replay in replays:
        replay.touch()
    monkeypatch.setitem(sys.modules, "_gem_native", None)
    args = (replays, tmp_path / "out") if entrypoint == "parse_many_to_parquet" else (replays,)

    with (
        patch("gem.replays.batch.ThreadPoolExecutor") as thread_pool,
        patch("gem.replays.batch.subprocess.Popen") as popen,
        pytest.raises(RuntimeError, match="requires the gem native extension"),
    ):
        getattr(gem, entrypoint)(*args, workers=2, progress=False)

    thread_pool.assert_not_called()
    popen.assert_not_called()


@pytest.mark.parametrize(
    "entrypoint", ["parse_many", "parse_many_to_dataframe", "parse_many_to_parquet"]
)
def test_rejects_removed_backend_selector(tmp_path, entrypoint):
    args = ([tmp_path / "example.dem"],)
    if entrypoint == "parse_many_to_parquet":
        args += (tmp_path / "out",)

    with pytest.raises(TypeError, match="unexpected keyword argument 'backend'"):
        getattr(gem, entrypoint)(*args, backend="python")


@pytest.mark.parametrize("entrypoint", ["parse_many", "parse_many_to_parquet"])
def test_worker_interrupt_propagates(tmp_path, entrypoint):
    replay = tmp_path / "example.dem"
    args = ([replay], tmp_path / "out") if entrypoint == "parse_many_to_parquet" else ([replay],)
    interrupted = KeyboardInterrupt("worker interrupted")

    with (
        patch("gem.parse", side_effect=interrupted),
        pytest.raises(KeyboardInterrupt, match="worker interrupted") as caught,
    ):
        getattr(gem, entrypoint)(*args, progress=False)

    assert caught.value is interrupted


# ---------------------------------------------------------------------------
# _collect_paths
# ---------------------------------------------------------------------------


class TestCollectPaths:
    def test_list_of_paths(self, tmp_path):
        f1, f2 = tmp_path / "a.dem", tmp_path / "b.dem"
        f1.touch()
        f2.touch()
        assert set(_collect_paths([f1, f2], recursive=False)) == {f1, f2}

    def test_directory_non_recursive(self, tmp_path):
        (tmp_path / "a.dem").touch()
        (tmp_path / "b.dem").touch()
        sub = tmp_path / "sub"
        sub.mkdir()
        (sub / "c.dem").touch()
        result = _collect_paths(tmp_path, recursive=False)
        assert len(result) == 2
        assert all(p.parent == tmp_path for p in result)

    def test_directory_recursive(self, tmp_path):
        (tmp_path / "a.dem").touch()
        sub = tmp_path / "sub"
        sub.mkdir()
        (sub / "b.dem").touch()
        assert len(_collect_paths(tmp_path, recursive=True)) == 2

    def test_empty_directory_raises(self, tmp_path):
        with pytest.raises(ValueError, match="No .dem files found"):
            _collect_paths(tmp_path, recursive=False)

    def test_single_file_treated_as_list(self, tmp_path):
        f = tmp_path / "match.dem"
        f.touch()
        assert _collect_paths(f, recursive=False) == [f]


# ---------------------------------------------------------------------------
# parse_many
# ---------------------------------------------------------------------------


class TestParseMany:
    def test_returns_one_result_per_path(self, tmp_path):
        paths = [tmp_path / f"{i}.dem" for i in range(3)]
        for p in paths:
            p.touch()

        with patch("gem.parse", _ok):
            results = parse_many(paths, progress=False)

        assert len(results) == 3
        assert all(isinstance(r, ParseResult) for r in results)
        assert all(r.ok for r in results)

    def test_failed_replay_captured_not_raised(self, tmp_path):
        p = tmp_path / "bad.dem"
        p.touch()

        with patch("gem.parse", _fail):
            results = parse_many([p], progress=False)

        assert len(results) == 1
        assert not results[0].ok
        assert isinstance(results[0].error, ValueError)
        assert results[0].match is None

    def test_mixed_success_and_failure(self, tmp_path):
        good, bad = tmp_path / "good.dem", tmp_path / "bad.dem"
        good.touch()
        bad.touch()

        with patch("gem.parse", _mixed):
            results = parse_many([good, bad], progress=False)

        assert len([r for r in results if r.ok]) == 1
        assert len([r for r in results if not r.ok]) == 1

    def test_workers_capped_at_path_count(self, tmp_path):
        p = tmp_path / "a.dem"
        p.touch()

        captured: dict[str, int] = {}

        class _CapturingExecutor(ThreadPoolExecutor):
            def __init__(self, max_workers):
                captured["max_workers"] = max_workers
                super().__init__(max_workers=max_workers)

        with (
            patch("gem.replays.batch.ThreadPoolExecutor", _CapturingExecutor),
            patch("gem.parse", _ok),
        ):
            parse_many([p], workers=16, progress=False)

        assert captured["max_workers"] == 1

    def test_directory_source(self, tmp_path):
        for i in range(3):
            (tmp_path / f"{i}.dem").touch()

        with patch("gem.parse", _ok):
            results = parse_many(tmp_path, progress=False)

        assert len(results) == 3

    def test_parse_result_ok_property(self):
        assert ParseResult(path=Path("a.dem"), match=ParsedMatch(), error=None).ok is True
        assert ParseResult(path=Path("b.dem"), match=None, error=ValueError()).ok is False


# ---------------------------------------------------------------------------
# parse_many_to_dataframe
# ---------------------------------------------------------------------------


@pytest.mark.filterwarnings("ignore:parse_many_to_dataframe is deprecated:DeprecationWarning")
class TestParseManyToDataframe:
    def test_emits_deprecation_warning(self, tmp_path):
        (tmp_path / "0.dem").touch()

        with (
            patch("gem.parse", _ok),
            pytest.warns(DeprecationWarning, match="parse_many_to_parquet"),
        ):
            gem.parse_many_to_dataframe(tmp_path, progress=False)

    def test_returns_dict_with_match_path_column(self, tmp_path):
        for i in range(2):
            (tmp_path / f"{i}.dem").touch()

        with patch("gem.parse", _ok):
            dfs = gem.parse_many_to_dataframe(tmp_path, progress=False)

        assert isinstance(dfs, dict)
        assert "player_summary" in dfs
        assert "match_path" in dfs["player_summary"].columns

    def test_skips_failed_replays(self, tmp_path):
        good, bad = tmp_path / "good.dem", tmp_path / "bad.dem"
        good.touch()
        bad.touch()

        with patch("gem.parse", _mixed):
            dfs = gem.parse_many_to_dataframe([good, bad], progress=False)

        assert all("bad.dem" not in str(v) for v in dfs["match"]["match_path"])

    def test_match_path_column_is_string(self, tmp_path):
        p = tmp_path / "123.dem"
        p.touch()

        with patch("gem.parse", _ok):
            dfs = gem.parse_many_to_dataframe([p], progress=False)

        assert dfs["match"]["match_path"].dtype == object

    def test_rows_concatenated_across_replays(self, tmp_path):
        for i in range(3):
            (tmp_path / f"{i}.dem").touch()

        with patch("gem.parse", _ok):
            dfs = gem.parse_many_to_dataframe(tmp_path, progress=False)

        # match table has one row per replay → 3 rows
        assert len(dfs["match"]) == 3


# ---------------------------------------------------------------------------
# parse_many_to_parquet
# ---------------------------------------------------------------------------


class TestParseManyToParquet:
    @pytest.mark.skipif(
        not __import__("importlib").util.find_spec("pyarrow"),
        reason="pyarrow not installed",
    )
    def test_writes_subdir_per_replay(self, tmp_path):
        replay_dir = tmp_path / "replays"
        replay_dir.mkdir()
        out_dir = tmp_path / "out"
        for name in ("123", "456"):
            (replay_dir / f"{name}.dem").touch()

        with patch("gem.parse", _ok):
            written = gem.parse_many_to_parquet(replay_dir, out_dir, workers=1, progress=False)

        subdirs = {p.parent.name for p in written}
        assert {"123", "456"}.issubset(subdirs)
        assert all(p.suffix == ".parquet" for p in written)
        assert all(p.exists() for p in written)

    def test_skips_failed_replays(self, tmp_path):
        p = tmp_path / "bad.dem"
        p.touch()

        with patch("gem.parse", _fail):
            written = gem.parse_many_to_parquet([p], tmp_path / "out", workers=1, progress=False)

        assert written == []

    @pytest.mark.parametrize("workers", [0, -1])
    def test_rejects_non_positive_workers(self, tmp_path, workers):
        p = tmp_path / "123.dem"
        p.touch()

        with pytest.raises(ValueError, match="max_workers must be greater than 0"):
            gem.parse_many_to_parquet([p], tmp_path / "out", workers=workers, progress=False)


# ---------------------------------------------------------------------------
# read_parquet_table
# ---------------------------------------------------------------------------


_needs_pyarrow = pytest.mark.skipif(
    not __import__("importlib").util.find_spec("pyarrow"),
    reason="pyarrow not installed",
)


class TestReadParquetTable:
    @_needs_pyarrow
    def test_concatenates_one_table_across_replays(self, tmp_path):
        replay_dir = tmp_path / "replays"
        replay_dir.mkdir()
        out_dir = tmp_path / "out"
        for name in ("123", "456"):
            (replay_dir / f"{name}.dem").touch()

        with patch("gem.parse", _ok):
            gem.parse_many_to_parquet(replay_dir, out_dir, workers=1, progress=False)

        match_df = gem.read_parquet_table(out_dir, "match")

        assert list(match_df.columns[:2]) == ["replay", "match_id"]
        assert sorted(match_df["replay"]) == ["123", "456"]
        assert sorted(match_df["match_id"]) == [123, 456]

    @_needs_pyarrow
    def test_include_groups_are_written(self, tmp_path):
        p = tmp_path / "123.dem"
        p.touch()

        with patch("gem.parse", _ok):
            written = gem.parse_many_to_parquet(
                [p], tmp_path / "out", workers=1, progress=False, include=["opendota"]
            )

        assert "opendota_teamfights" in {path.stem for path in written}

    @_needs_pyarrow
    def test_one_shot_include_iterable_applies_to_every_replay(self, tmp_path):
        replay_dir = tmp_path / "replays"
        replay_dir.mkdir()
        for name in ("123", "456"):
            (replay_dir / f"{name}.dem").touch()

        with patch("gem.parse", _ok):
            written = gem.parse_many_to_parquet(
                replay_dir,
                tmp_path / "out",
                workers=1,
                progress=False,
                include=(group for group in ["opendota"]),
            )

        replays_with_group = {p.parent.name for p in written if p.stem == "opendota_teamfights"}
        assert replays_with_group == {"123", "456"}

    def test_unknown_include_group_fails_before_parsing(self, tmp_path):
        (tmp_path / "123.dem").touch()

        with (
            patch("gem.parse") as parse,
            pytest.raises(ValueError, match="Unknown DataFrame group"),
        ):
            gem.parse_many_to_parquet(tmp_path, tmp_path / "out", include=["nope"])

        parse.assert_not_called()

    def test_missing_table_raises(self, tmp_path):
        with pytest.raises(FileNotFoundError, match="combat_log"):
            gem.read_parquet_table(tmp_path, "combat_log")
