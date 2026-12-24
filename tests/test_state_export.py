"""Public state dataset contract. Reference: gem-core/src/world/index/export.rs."""

from __future__ import annotations

import sys
from pathlib import Path

import pyarrow as pa
import pyarrow.parquet as pq
import pytest

import gem
from gem.results.state import DEFAULT_STATE_LAYERS, VALID_STATE_LAYERS
from tests._state_oracle import verify

_REPLAY = Path(__file__).parent / "fixtures/ti14_finals_g3_xg_vs_falcons_truncated.dem"


@pytest.fixture(scope="module")
def indexed() -> gem.ParsedMatch:
    return gem.parse(
        _REPLAY, state=gem.StateConfig(VALID_STATE_LAYERS, movement_hz=15, estimate_tracking=True)
    )


def test_disabled_and_default_layers(tmp_path, monkeypatch):
    with pytest.raises(RuntimeError, match="state=True"):
        gem.write_state_parquet(gem.parse(_REPLAY), tmp_path / "off")
    match = gem.parse(_REPLAY, state=True)
    tables = dict(gem.iter_state_batches(match))
    (meta,) = tables["state_metadata"].to_pylist()
    assert set(meta["layers"]) == DEFAULT_STATE_LAYERS
    assert meta["movement_hz"] is None
    assert meta["complete_layers"] and not meta["include_estimates"]
    assert "state_creeps" not in tables and "state_projectile_events" not in tables
    with pytest.raises(ValueError, match="not indexed"):
        gem.write_state_parquet(match, tmp_path / "missing", layers=["creeps"])
    monkeypatch.setitem(sys.modules, "pyarrow", None)
    with pytest.raises(ImportError, match="optional"):
        gem.write_state_parquet(match, tmp_path / "no-arrow")
    assert not list(tmp_path.iterdir())


def test_tracking_requires_both_options(indexed):
    observed = gem.parse(_REPLAY, state=gem.StateConfig.from_layers("projectiles"))
    with pytest.raises(ValueError, match="estimate_tracking"):
        list(gem.iter_state_batches(observed, include_estimates=True))
    with pytest.raises(ValueError, match="estimate_tracking"):
        list(gem.iter_state_batches(indexed, layers="heroes", include_estimates=True))
    with pytest.raises(ValueError, match="unavailable"):
        list(gem.iter_state_batches(indexed, tables=["state_tracking_estimates"]))
    plain = dict(gem.iter_state_batches(indexed, layers="projectiles"))
    enabled = dict(gem.iter_state_batches(indexed, layers="projectiles", include_estimates=True))
    assert enabled.keys() - plain.keys() == {"state_tracking_estimates"}
    assert not plain["state_metadata"]["include_estimates"][0].as_py()
    assert enabled["state_metadata"]["include_estimates"][0].as_py()
    assert "state_movement_schedule" not in plain
    for name in plain.keys() - {"state_metadata"}:
        assert plain[name].equals(enabled[name])


def test_projection_includes_join_keys_and_marks_partial(indexed):
    batches = dict(
        gem.iter_state_batches(indexed, tables=["state_courier_items", "state_movement_points"])
    )
    assert list(batches) == [
        "state_metadata",
        "state_pauses",
        "state_couriers",
        "state_courier_inventory",
        "state_courier_items",
        "state_movement_schedule",
        "state_movement_segments",
        "state_movement_points",
    ]
    assert not batches["state_metadata"]["complete_layers"][0].as_py()
    with pytest.raises(ValueError, match="complete"):
        verify(indexed, {"state_metadata": batches["state_metadata"]}, [0])
    with pytest.raises(ValueError, match="non-empty"):
        list(gem.iter_state_batches(indexed, tables=[]))
    with pytest.raises(ValueError, match="256"):
        list(gem.iter_state_batches(indexed, replay_key="🎮" * 65))


def test_typed_empty_and_truncated_round_trip(tmp_path, indexed):
    before = gem.to_json(indexed)
    dest = tmp_path / "dataset"
    paths = gem.write_state_parquet(indexed, dest, include_estimates=True, replay_key="partial")
    tables = {p.stem: pq.ParquetFile(p).read() for p in paths}
    (meta,) = tables["state_metadata"].to_pylist()
    assert meta["schema_version"] == gem.STATE_SCHEMA_VERSION == 1
    assert meta["tables"] == list(tables)
    assert meta["replay_key"] == "partial"
    assert meta["match_id"] == indexed.match_id
    assert meta["truncated_at_tick"] == indexed.truncated_at_tick == 2375
    assert meta["parse_failed"]
    empty = tables["state_projectile_events"]
    assert len(empty) == 0 and empty.schema.field("vector_z").type == pa.float32()
    assert tables["state_movement_schedule"]["replay_key"].unique().to_pylist() == ["partial"]
    result = verify(indexed, tables, [0, 2000, 2375, 2376])
    assert not result["ordering_errors"] and not result["mismatches"], result
    assert gem.to_json(indexed) == before
    with pytest.raises(FileExistsError):
        gem.write_state_parquet(indexed, dest)
    tables.pop("state_pauses")
    with pytest.raises(ValueError, match="metadata"):
        verify(indexed, tables, [0])


def test_failed_write_never_publishes_partial_files(tmp_path, indexed, monkeypatch):
    original = pq.ParquetWriter.write_batch

    def fail_after_metadata(writer, batch):
        if "schema_version" not in batch.schema.names:
            raise OSError("disk full")
        original(writer, batch)

    monkeypatch.setattr(pq.ParquetWriter, "write_batch", fail_after_metadata)
    with pytest.raises(OSError, match="disk full"):
        gem.write_state_parquet(indexed, tmp_path / "failed")
    assert not list(tmp_path.iterdir())


def test_truthy_strings_cannot_enable_estimates(indexed):
    with pytest.raises(TypeError, match="must be a bool"):
        list(gem.iter_state_batches(indexed, include_estimates="false"))


def test_short_pages_resume_by_actual_count_without_trailing_empty_batch(tmp_path, indexed):
    from dataclasses import replace

    class PagedIndex:
        layers = ["wards"]
        export_config = indexed._state_index.export_config

        def export_page(self, name, offset, layers, estimates):
            if name == "pauses":
                return indexed._state_index.export_page(name, offset, layers, estimates)
            # Two short pages followed by an empty probe at an exact page boundary.
            assert name == "wards" and offset in (0, 2, 3)
            data = {0: b"\x01\0\0\0\x02\0\0\0", 2: b"\x03\0\0\0", 3: b""}[offset]
            return len(data) // 4, bool(data), [("ward_id", "uint32", b"\x03", b"", data)]

    match = replace(indexed)
    match._state_index = PagedIndex()
    outputs = gem.write_state_parquet(match, tmp_path / "pages")
    wards = pq.ParquetFile(outputs[-1])
    assert wards.num_row_groups == 2
    assert wards.read()["ward_id"].to_pylist() == [1, 2, 3]
