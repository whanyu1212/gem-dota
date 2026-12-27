"""Internal worker for scripts/validate_state_corpus.py, run from its isolated bundle.

References: scripts/benchmark_state_export.py, benchmarks/cross_parser/stage_corpus.py.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor, as_completed
from pathlib import Path
from tempfile import TemporaryDirectory

from benchmarks.cross_parser.stage_corpus import decompress_and_verify, sha256_file

_REPLAYS = Path("replays")
_MANIFEST = Path("tests/fixtures/opendota/manifest.json")


def _stage(row: dict) -> None:
    archive = _REPLAYS / (row["dem"] + ".bz2")
    if (
        archive.stat().st_size != row["archive_size_bytes"]
        or sha256_file(archive) != row["archive_sha256"]
    ):
        raise ValueError(f"Archive mismatch for {row['match_id']}")
    decompress_and_verify(row, archive, _REPLAYS / row["dem"], keep_bz2=False)


def _changed_tables(first: Path, second: Path) -> list[str]:
    import pyarrow.parquet as pq

    names = {p.name for root in (first, second) for p in root.glob("*.parquet")}
    changed = []
    for name in sorted(names):
        a, b = first / name, second / name
        if (
            not a.exists()
            or not b.exists()
            or not pq.ParquetFile(a)
            .read(use_threads=False)
            .equals(pq.ParquetFile(b).read(use_threads=False))
        ):
            changed.append(a.stem)
    return changed


def _measure(
    filename: str,
    mode: str,
    root: Path,
    previous: Path | None,
    *,
    hero_coverage: bool = False,
    bex_mechanics: bool = False,
) -> None:
    # Each invocation runs in its own release environment. Compare only after
    # recording the timings and process peak, before disposing of both exports.
    from scripts.benchmark_state_export import _MODES, _run

    root.mkdir()
    final = mode in ("full", "30hz")
    data = _run(
        _REPLAYS / filename,
        _MODES[mode],
        root,
        check_prefix=final,
        hero_coverage=final and hero_coverage,
        bex_mechanics=final and bex_mechanics,
    )
    # Preserve reproducible failure locations without copying replay values.
    data["examples"] = [
        {"tick": example["tick"], "field": example["field"]} for example in data["examples"]
    ]
    data.pop("records")
    if previous:
        data["changed_tables"] = _changed_tables(previous / "pq", root / "pq")
    print(json.dumps(data, allow_nan=False))


def _pair(row: dict, mode: str, reverse: bool) -> dict:
    result: dict = {"mode": mode}
    revisions = ("candidate", "baseline") if reverse else ("baseline", "candidate")
    with TemporaryDirectory() as folder:
        previous = None
        for name in revisions:
            root = Path(folder) / name
            cmd = [
                f"{name}/.venv/bin/python",
                "-m",
                "scripts._state_worker",
                row["dem"],
                mode,
                str(root),
            ]
            if previous:
                cmd.append(str(previous))
            data = subprocess.run(
                cmd,
                check=True,
                stdout=subprocess.PIPE,
                timeout=240,
                env={**os.environ, "OPENBLAS_NUM_THREADS": "1", "OMP_NUM_THREADS": "1"},
            )
            result[name] = json.loads(data.stdout)
            if previous:
                result["changed_tables"] = result[name].pop("changed_tables")
            previous = root
    return result


def _sweep(plan: dict, rows: list[dict]) -> list[dict]:
    results = []
    with ThreadPoolExecutor(plan["workers"]) as pool:
        list(pool.map(_stage, rows))
        print(f"Verified {len(rows)} archives and replays", flush=True)
        for mode in plan["modes"]:
            jobs = [pool.submit(_pair, row, mode, bool(i % 2)) for i, row in enumerate(rows)]
            try:
                for count, job in enumerate(as_completed(jobs), 1):
                    results.append(job.result())
                    if count % 20 == 0 or count == len(rows):
                        print(f"{mode} {count}/{len(rows)} pairs complete", flush=True)
            except BaseException:
                for job in jobs:
                    job.cancel()
                raise
    return results


def _main() -> None:
    plan = json.loads(Path("plan.json").read_bytes())
    if sha256_file(_MANIFEST) != plan["manifest_sha256"]:
        raise ValueError("Manifest changed in transit")
    rows = json.loads(_MANIFEST.read_bytes())["matches"]
    rows.sort(key=lambda row: -row["dem_size_bytes"])
    _REPLAYS.mkdir()
    subprocess.run(
        [
            "gcloud",
            "storage",
            "cp",
            "--quiet",
            *(plan["bucket"] + "/" + row["object"] for row in rows),
            "replays/",
        ],
        check=True,
        timeout=360,
    )
    results = _sweep(plan, rows)
    Path("results.json").write_text(json.dumps(results, allow_nan=False))


if __name__ == "__main__":
    if len(sys.argv) == 1:
        _main()
    else:
        plan = json.loads(Path("plan.json").read_bytes())
        _measure(
            sys.argv[1],
            sys.argv[2],
            Path(sys.argv[3]),
            Path(sys.argv[4]) if len(sys.argv) > 4 else None,
            hero_coverage=plan.get("hero_coverage", False),
            bex_mechanics=plan.get("bex_mechanics", False),
        )
