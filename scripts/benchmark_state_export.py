"""Check one manifest replay per process against gem's public state contract.

Reference: gem-core/src/world/index.rs. Run from the checkout with a release
extension. Example: uv run python -m scripts.benchmark_state_export replay.dem full
The independent query reader lives only in tests/_state_oracle.py.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import random
import sys
import time
from collections.abc import Iterator
from itertools import groupby
from pathlib import Path
from tempfile import TemporaryDirectory

import pyarrow as pa
import pyarrow.parquet as pq

import gem
from gem.results.state import VALID_STATE_LAYERS
from tests._state_oracle import verify

_MODES = {
    "six": gem.StateConfig(),
    "observed": gem.StateConfig(VALID_STATE_LAYERS),
    "30hz": gem.StateConfig(VALID_STATE_LAYERS, movement_hz=30),
    "full": gem.StateConfig(VALID_STATE_LAYERS, movement_hz=30, estimate_tracking=True),
    "5hz": gem.StateConfig.from_layers("heroes", "couriers", movement_hz=5),
    "15hz": gem.StateConfig.from_layers("heroes", "couriers", movement_hz=15),
}


def _input(path: Path) -> dict:
    manifest = Path(__file__).resolve().parents[1] / "tests/fixtures/opendota/manifest.json"
    row = next(r for r in json.loads(manifest.read_text())["matches"] if r["dem"] == path.name)
    digest = hashlib.sha256()
    with path.open("rb") as file:
        for chunk in iter(lambda: file.read(1 << 20), b""):
            digest.update(chunk)
    if path.stat().st_size != row["dem_size_bytes"] or digest.hexdigest() != row["dem_sha256"]:
        raise ValueError(f"Replay differs from manifest: {path}")
    return row


def _ticks(match: gem.ParsedMatch, tables: dict[str, pa.Table]) -> list[int]:
    rng = random.Random(match.match_id)
    end = match.game_end_tick
    ticks = {0, end, end + 1, *rng.sample(range(end), min(end, 96))}
    changes = [match.game_start_tick, match.post_game_tick]
    for name, table in tables.items():
        for key in ("tick", "start_tick", "end_tick", "placed_tick", "spawn_tick", "sample_tick"):
            if key in table.column_names and len(table):
                col = table[key]
                changes.append(col[rng.randrange(len(col))].as_py())
                if name.endswith("pauses"):
                    changes.extend(col.to_pylist())
    for tick in changes:
        if tick is not None and 0 <= tick <= end:
            ticks.update((max(0, tick - 1), tick, tick + 1))
    return sorted(ticks)


def _write_ipc(path: Path, batches: Iterator[tuple[str, pa.RecordBatch]]) -> int:
    _, first = next(batches)
    count = len(first)
    with pa.ipc.new_file(str(path), first.schema) as writer:
        writer.write_batch(first)
        for _, batch in batches:
            writer.write_batch(batch)
            count += len(batch)
    return count


def _prefix(
    match: gem.ParsedMatch, path: Path, config: gem.StateConfig, root: Path, row: dict
) -> dict:
    # Use a neutral filename so a partial replay cannot inherit an ID from its path.
    cut = root / "cut.dem"
    remaining = row["cut_bytes"]
    with path.open("rb") as source, cut.open("xb") as output:
        while remaining:
            chunk = source.read(min(remaining, 1 << 20))
            if not chunk:
                raise ValueError(f"Short prefix for {path}")
            output.write(chunk)
            remaining -= len(chunk)
    partial = gem.parse(cut, state=config)
    end, horn = row["cut_tick"], row["horn"]
    if (
        partial.match_id != match.match_id
        or partial.parse_error
        or partial.truncated_at_tick is not None
        or partial.game_end_tick != end
    ):
        raise ValueError(f"Unexpected prefix identity or end tick for {path}")
    ticks = sorted(
        {
            horn,
            (horn + end) // 2,
            *range(end - 11, end + 1),
            *(end - delta for delta in (30, 120, 300, 600)),
        }
    )
    differences = [t for t in ticks if match.at(tick=t) != partial.at(tick=t)]
    return {"prefix_checks": len(ticks), "prefix_mismatches": differences}


def _run(
    path: Path,
    config: gem.StateConfig,
    root: Path,
    *,
    check_prefix: bool = False,
    hero_coverage: bool = False,
    bex_mechanics: bool = False,
) -> dict:
    import resource

    replay = _input(path)
    result = {"id": replay["match_id"], "sha256": replay["dem_sha256"]}
    wall, cpu = time.perf_counter(), time.process_time()

    def mark(name: str) -> None:
        nonlocal wall, cpu
        now, used = time.perf_counter(), time.process_time()
        result[name] = {
            "wall_s": now - wall,
            "cpu_s": used - cpu,
            "peak_bytes": resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
            * (1 if sys.platform == "darwin" else 1024),
        }
        wall, cpu = now, used

    match = gem.parse(path, state=config)
    mark("parse")
    if (
        match.match_id != replay["match_id"]
        or match.parse_error
        or match.truncated_at_tick is not None
    ):
        raise ValueError(f"Unexpected match ID or incomplete parse: {path}")
    result["last_tick"] = match.game_end_tick
    estimates = config.estimate_tracking
    paths = gem.write_state_parquet(match, root / "pq", include_estimates=estimates)
    mark("parquet")
    batches = gem.iter_state_batches(match, include_estimates=estimates)
    rows = {}
    for name, group in groupby(batches, key=lambda item: item[0]):
        rows[name] = _write_ipc(root / name, group)
    mark("ipc")
    result.update(
        rows=rows,
        parquet_bytes=sum(p.stat().st_size for p in paths),
        ipc_bytes=sum((root / n).stat().st_size for n in rows),
    )
    tables = {p.stem: pq.ParquetFile(p).read(use_threads=False) for p in paths}
    mark("read_parquet")
    if list(tables) != list(rows):
        raise ValueError("Table order mismatch")
    for name in rows:
        with pa.memory_map(str(root / name)) as source:
            data = pa.ipc.open_file(source).read_all()
            data.validate(full=True)
            tables[name].validate(full=True)
            if not data.equals(tables[name]):
                raise ValueError(f"IPC/Parquet mismatch in {name}")
    mark("ipc_validate_compare")
    ticks = _ticks(match, tables)
    result.update(verify(match, tables, ticks))
    mark("verify")
    if hero_coverage:
        from scripts._state_heroes import measure_heroes

        result["heroes"] = measure_heroes(match, tables, replay["horn"], replay["end"])
    if bex_mechanics:
        from scripts._state_bex import measure_bex
        from scripts._state_bex_cases import check_cases

        result["bex"] = measure_bex(match, tables)
        check_cases(match, tables)
    if check_prefix:
        del tables
        result.update(_prefix(match, path, config, root, replay))
    else:
        result.update(prefix_checks=0, prefix_mismatches=[])
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("replay", type=Path)
    parser.add_argument("mode", choices=_MODES)
    args = parser.parse_args()
    with TemporaryDirectory() as temp:
        report = _run(args.replay, _MODES[args.mode], Path(temp))
        print(json.dumps({"mode": args.mode, **report}))
        sys.exit(int(bool(report["mismatches"] or report["ordering_errors"])))
