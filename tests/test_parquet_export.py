"""Tests for parquet export helpers in gem public API."""

from __future__ import annotations

from pathlib import Path

import pytest

import gem
import gem.api
from gem.results.models import ParsedMatch


def _has_parquet_engine() -> bool:
    try:
        import pyarrow  # noqa: F401

        return True
    except ImportError:
        try:
            import fastparquet  # noqa: F401

            return True
        except ImportError:
            return False


class TestParquetExport:
    def test_to_parquet_raises_helpful_error_when_engine_missing(self, monkeypatch, tmp_path):
        import pandas as pd

        def _raise_import_error(self, path, index=False):  # noqa: ANN001, ARG001
            raise ImportError("no parquet engine")

        monkeypatch.setattr(pd.DataFrame, "to_parquet", _raise_import_error)

        with pytest.raises(ImportError, match="Install 'pyarrow' or 'fastparquet'"):
            gem.to_parquet(ParsedMatch(), tmp_path)

    def test_parse_to_parquet_delegates_to_parse_and_to_parquet(self, monkeypatch, tmp_path):
        fake_match = ParsedMatch(match_id=123)

        monkeypatch.setattr(gem.api, "parse", lambda path: fake_match)

        def _fake_to_parquet(match, output_dir, *, include=(), tables=None, index=False):
            assert match is fake_match
            assert Path(output_dir) == tmp_path
            assert include == ()
            assert tables == ("match", "player_summary")
            assert index is True
            return [tmp_path / "match.parquet", tmp_path / "player_summary.parquet"]

        monkeypatch.setattr(gem.api, "to_parquet", _fake_to_parquet)

        written = gem.parse_to_parquet(
            "dummy.dem",
            tmp_path,
            tables=(t for t in ["player_summary", "match"]),
            index=True,
        )
        assert written == [tmp_path / "match.parquet", tmp_path / "player_summary.parquet"]

    def test_parse_to_parquet_validates_tables_before_parsing(self, monkeypatch, tmp_path):
        def _fail_parse(path):
            raise AssertionError("parse should not run for unknown tables")

        monkeypatch.setattr(gem.api, "parse", _fail_parse)

        with pytest.raises(ValueError, match="Unknown DataFrame table"):
            gem.parse_to_parquet("dummy.dem", tmp_path, tables=["unknown_table"])

    @pytest.mark.skipif(not _has_parquet_engine(), reason="No parquet engine installed")
    def test_to_parquet_writes_selected_tables_only(self, tmp_path):
        import pandas as pd

        from gem.results.dataframes import build_dataframes
        from tests.test_dataframes import _populated_match

        match = _populated_match()
        selected = ["match", "player_summary", "player_gold_ledger"]
        written = gem.to_parquet(match, tmp_path, tables=(t for t in selected))

        assert [p.stem for p in written] == selected
        assert sorted(p.name for p in tmp_path.glob("*.parquet")) == sorted(
            f"{name}.parquet" for name in selected
        )
        expected = build_dataframes(match, tables=selected)
        for path in written:
            pd.testing.assert_frame_equal(
                pd.read_parquet(path), expected[path.stem], check_exact=True, check_dtype=True
            )

    @pytest.mark.skipif(not _has_parquet_engine(), reason="No parquet engine installed")
    def test_to_parquet_writes_files(self, tmp_path):
        written = gem.to_parquet(ParsedMatch(), tmp_path)

        assert written
        assert all(p.suffix == ".parquet" for p in written)
        assert all(p.exists() for p in written)

    @pytest.mark.skipif(not _has_parquet_engine(), reason="No parquet engine installed")
    def test_to_parquet_accepts_one_shot_include_generator(self, tmp_path):
        from gem.results.dataframes import CORE_TABLES, OPTIONAL_GROUPS

        written = gem.to_parquet(
            ParsedMatch(),
            tmp_path,
            include=(group for group in ["opendota"]),
        )
        expected = list(CORE_TABLES) + list(OPTIONAL_GROUPS["opendota"])
        assert [p.stem for p in written] == expected

    @pytest.mark.skipif(not _has_parquet_engine(), reason="No parquet engine installed")
    @pytest.mark.parametrize("index", [False, True])
    def test_to_parquet_round_trips_nullable_dtypes(self, tmp_path, index):
        import pandas as pd

        from gem.results.dataframes import OPTIONAL_GROUPS, build_dataframes
        from tests.test_dataframes import _populated_match

        match = _populated_match()
        groups = list(OPTIONAL_GROUPS)
        expected = build_dataframes(match, include=groups)
        written = gem.to_parquet(match, tmp_path, include=groups, index=index)

        assert [p.stem for p in written] == list(expected.keys())
        for path in written:
            read_back = pd.read_parquet(path)
            pd.testing.assert_frame_equal(
                read_back, expected[path.stem], check_exact=True, check_dtype=True
            )

    def test_to_parquet_without_pyarrow_uses_pandas_fallback(self, monkeypatch, tmp_path):
        import pandas as pd

        import gem.results.dataframes as df_mod

        calls: list[tuple[Path, bool]] = []

        def _fake_to_parquet(self, path, index=False):  # noqa: ANN001
            calls.append((Path(path), index))

        monkeypatch.setattr(df_mod, "_import_pyarrow", lambda: None)
        monkeypatch.setattr(pd.DataFrame, "to_parquet", _fake_to_parquet)

        written = gem.to_parquet(ParsedMatch(), tmp_path)
        assert written
        assert [p for p, _ in calls] == written
        assert all(idx is False for _, idx in calls)

    def test_to_parquet_missing_pyarrow_parquet_falls_back(self, monkeypatch, tmp_path):
        """Missing pyarrow.parquet falls back to pandas before consuming column dicts."""
        import sys

        monkeypatch.setitem(sys.modules, "pyarrow.parquet", None)
        monkeypatch.setitem(sys.modules, "fastparquet", None)

        with pytest.raises(ImportError, match="Install 'pyarrow' or 'fastparquet'"):
            gem.to_parquet(ParsedMatch(), tmp_path)

    @pytest.mark.skipif(not _has_parquet_engine(), reason="No parquet engine installed")
    def test_to_parquet_metadata_pins_python_string_storage(self, tmp_path):
        """Direct PyArrow Parquet metadata keeps python string storage under pyarrow mode."""
        import json

        import pandas as pd
        import pyarrow.parquet as pq

        import gem.results.dataframes as df_mod

        df_mod._arrow_pandas_metadata.cache_clear()
        with pd.option_context("mode.string_storage", "pyarrow"):
            gem.to_parquet(ParsedMatch(), tmp_path)

        schema = pq.read_schema(tmp_path / "combat_log.parquet")
        pandas_meta = json.loads(schema.metadata[b"pandas"].decode())
        str_cols = [c for c in pandas_meta["columns"] if c["name"] == "log_type"]
        assert str_cols[0]["pandas_type"] == "unicode"
        assert str_cols[0]["numpy_type"] == "string"
