"""Reproduce full-replay timing, CPU sampling, and Python allocation profiles.

Run each invocation in a fresh process, with no concurrent benchmarks. See
site/src/content/docs/deep-dives/parser-performance.md for the measurement protocol. This harness
does not change parsing logic (reference: manta/parser.go and field_reader.go).
The public scenario measures the installed Rust engine and Python assembly.
The core scenario can also measure the low-level Python reference parser.
"""

from __future__ import annotations

import argparse
import cProfile
import gc
import hashlib
import importlib
import importlib.metadata
import json
import os
import platform
import pstats
import subprocess
import sys
import time
import tracemalloc
from collections import defaultdict
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[1]
FIXTURE_MANIFEST = "tests/fixtures/opendota/manifest.json"
OUTPUT_BASELINES = "tests/fixtures/native_public_baselines.json"
EXPECTED_OUTPUT_SHA256 = {
    int(match_id): digest
    for match_id, digest in json.loads((ROOT / OUTPUT_BASELINES).read_text(encoding="utf-8"))[
        "sha256_by_match_id"
    ].items()
}


def _parser_commit(engine: str = "python") -> str:
    sources = ["src/gem", FIXTURE_MANIFEST, OUTPUT_BASELINES]
    if engine == "rust":
        sources.extend(("crates", "Cargo.toml", "Cargo.lock", "proto-upstream.lock.json"))
    status = subprocess.run(
        [
            "git",
            "-C",
            str(ROOT),
            "status",
            "--porcelain",
            "--untracked-files=all",
            "--",
            *sources,
        ],
        capture_output=True,
        text=True,
        check=True,
    ).stdout
    if status:
        raise RuntimeError(
            f"Refusing to profile dirty parser sources or fixture manifest:\n{status}"
        )
    return subprocess.run(
        ["git", "-C", str(ROOT), "rev-parse", "HEAD"],
        capture_output=True,
        text=True,
        check=True,
    ).stdout.strip()


def _checked_output(match: Any) -> dict[str, Any]:
    import gem

    expected = EXPECTED_OUTPUT_SHA256[match.match_id]
    payload = json.dumps(gem.to_dict(match), sort_keys=True, allow_nan=False).encode()
    digest = hashlib.sha256(payload).hexdigest()
    if digest != expected:
        raise RuntimeError(
            f"Public output mismatch for {match.match_id}: expected {expected}, got {digest}"
        )
    return {
        "bytes": len(payload),
        "sha256": digest,
        "players": len(match.players),
        "combat_log_entries": len(match.combat_log),
        "duration": match.duration,
    }


def _checked_fixture(replay: Path, scenario: str) -> dict[str, Any]:
    manifest = json.loads((ROOT / FIXTURE_MANIFEST).read_text())
    fixture = next((m for m in manifest["matches"] if m["dem"] == replay.name), None)
    if fixture is None:
        raise ValueError(f"Replay {replay.name} has no entry in {FIXTURE_MANIFEST}")
    if scenario == "public" and fixture["match_id"] not in EXPECTED_OUTPUT_SHA256:
        raise ValueError(f"No validated public output hash for {fixture['match_id']}")
    if replay.stat().st_size != fixture["dem_size_bytes"]:
        raise RuntimeError(f"Fixture size mismatch for {replay.name}")
    if _sha256_file(replay) != fixture["dem_sha256"]:
        raise RuntimeError(f"Fixture SHA-256 mismatch for {replay.name}")
    return fixture


def _sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        while block := stream.read(1024 * 1024):
            digest.update(block)
    return digest.hexdigest()


def _checked_native_metadata(replay: Any) -> dict[str, Any]:
    tick, _, error, truncated_at_tick = replay.progress()
    if error is not None or truncated_at_tick is not None:
        raise RuntimeError(f"Incomplete replay at {tick}: {error}")
    match_id, *_ = replay.terminal_metadata()
    return {"match_id": match_id, "tick": tick, "game_build": replay.game_build()}


def _command(*args: str) -> str:
    result = subprocess.run(args, capture_output=True, text=True, check=False)
    return (result.stdout + result.stderr).strip()


def _path(filename: str) -> str:
    return filename.removeprefix(str(ROOT) + "/")


def _rss() -> int:
    import psutil

    return psutil.Process().memory_info().rss


def _process_usage() -> tuple[float, float, int]:
    try:
        import resource
    except ImportError:
        import psutil

        process = psutil.Process()
        cpu = process.cpu_times()
        memory = process.memory_info()
        peak_rss = memory.peak_rss if hasattr(memory, "peak_rss") else memory.peak_wset
        return cpu.user, cpu.system, peak_rss

    usage = resource.getrusage(resource.RUSAGE_SELF)
    peak_rss = usage.ru_maxrss * (1 if sys.platform == "darwin" else 1024)
    return usage.ru_utime, usage.ru_stime, peak_rss


def _snapshot() -> dict[str, Any]:
    current, peak = tracemalloc.get_traced_memory()
    snapshot = tracemalloc.take_snapshot()
    return {
        "current_bytes": current,
        "peak_bytes": peak,
        "tracer_metadata_bytes": tracemalloc.get_tracemalloc_memory(),
        "top_lines": [
            {
                "location": f"{_path(s.traceback[0].filename)}:{s.traceback[0].lineno}",
                "bytes": s.size,
                "blocks": s.count,
            }
            for s in snapshot.statistics("lineno")[:100]
        ],
    }


def _sample_summary(session: Any) -> dict[str, Any]:
    totals: dict[tuple[str, int, str], list[float]] = defaultdict(lambda: [0.0, 0.0])

    def visit(frame: Any, ancestors: frozenset[Any]) -> None:
        key = (_path(frame.file_path or ""), frame.line_no or 0, frame.function)
        # Count recursive inclusive time once per stack, and every exclusive frame.
        totals[key][0] += max(0.0, frame.total_self_time)
        if key not in ancestors:
            totals[key][1] += frame.time
        for child in frame.children:
            if not child.is_synthetic:
                visit(child, ancestors | {key})

    frame = session.root_frame()
    if frame is not None:
        visit(frame, frozenset())
    return {
        "duration_s": session.duration,
        "cpu_s": session.cpu_time,
        "sample_count": session.sample_count,
        "interval_s": 0.005,
        "functions": [
            {"file": k[0], "line": k[1], "function": k[2], "self_s": v[0], "inclusive_s": v[1]}
            for k, v in sorted(totals.items(), key=lambda item: -item[1][0])
        ],
    }


def _run(args: argparse.Namespace) -> dict[str, Any]:
    commit = _parser_commit(args.engine)
    sys.path.insert(0, str(ROOT / "src"))
    import gem
    from gem.parser import ReplayParser

    assert Path(gem.__file__).resolve().is_relative_to(ROOT / "src")
    # Equal imports in public/core runs; do not initialize a parser for warmup.
    for module in (
        "gem.combat.aggregator",
        "gem.extractors.courier",
        "gem.extractors.draft",
        "gem.extractors.intervals",
        "gem.extractors.objectives",
        "gem.extractors.players",
        "gem.extractors.smoke_vision",
        "gem.extractors.wards",
        "gem.results.assembly",
    ):
        importlib.import_module(module)
    _rss()
    _process_usage()  # Import measurement dependencies before profiling starts.
    native_parse = None
    native_sha256 = None
    if args.engine == "rust":
        try:
            if args.scenario == "core":
                from _gem_native import parse_core as native_entry

                native_parse = native_entry
            else:
                from _gem_native import parse_match as native_entry
        except ImportError as exc:
            raise RuntimeError("Rust timing requires a release build of gem-dota") from exc
        native_binary = importlib.import_module(native_entry.__module__).__file__
        if native_binary is None:
            raise RuntimeError("Cannot locate the gem-native binary for profiling provenance")
        native_sha256 = _sha256_file(Path(native_binary))

    replay = args.replay.resolve()
    fixture = _checked_fixture(replay, args.scenario)

    report: dict[str, Any] = {
        "started_utc": datetime.now(timezone.utc).isoformat(),
        "mode": args.mode,
        "scenario": args.scenario,
        "engine": args.engine,
        "commit": commit,
        "harness_sha256": hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
        "python": sys.version,
        "executable": sys.executable,
        "platform": platform.platform(),
        "machine": platform.machine(),
        "cpu_count": os.cpu_count(),
        "gc_enabled": gc.isenabled(),
        "hash_seed": os.environ.get("PYTHONHASHSEED"),
        "packages": {d.metadata["Name"]: d.version for d in importlib.metadata.distributions()},
        "fixture": {
            k: fixture[k] for k in ("match_id", "duration", "dem_size_bytes", "dem_sha256")
        },
        "power_start": _command("pmset", "-g", "batt") if sys.platform == "darwin" else None,
    }
    if native_sha256 is not None:
        report["native_sha256"] = native_sha256
    parsed: dict[str, Any] = {}
    parser = ReplayParser(replay) if args.engine == "python" else None
    sample = None
    deterministic = None
    original_build = None
    if args.mode == "sample":
        if args.profiler_path:
            sys.path.insert(0, str(args.profiler_path.resolve()))
        from pyinstrument import Profiler

        sample = Profiler(interval=0.005, async_mode="disabled")
        report["pyinstrument_version"] = importlib.metadata.version("pyinstrument")
    elif args.mode == "cprofile":
        deterministic = cProfile.Profile()
    elif args.mode == "memory" and args.scenario == "public":
        from gem.results import _native_parse

        original_build = _native_parse.build_parsed_match

        def measured_build(**kwargs: Any) -> Any:
            report["before_assembly"] = _snapshot()
            return original_build(**kwargs)

        _native_parse.build_parsed_match = measured_build  # type: ignore[assignment]

    gc.collect()
    report["rss_before_bytes"] = _rss()
    get_load = getattr(os, "getloadavg", lambda: None)
    report["load_start"] = get_load()
    if args.mode == "memory":
        tracemalloc.start(1)
    if sample:
        sample.start()
    if deterministic:
        deterministic.enable()
    match = native_replay = None
    user_start, system_start, _ = _process_usage()
    start = time.perf_counter()
    try:
        if native_parse is not None:
            native_replay = native_parse(replay)
        elif parser is not None:
            parser.parse()
        else:
            match = gem.parse(replay)
        elapsed = time.perf_counter() - start
    finally:
        if original_build is not None:
            _native_parse.build_parsed_match = original_build
    user_end, system_end, peak_rss = _process_usage()
    if sample:
        sample.stop()
    if deterministic:
        deterministic.disable()
    # Capture before serialization, profile rendering, snapshots, or collection.
    report.update(
        elapsed_s=elapsed,
        user_s=user_end - user_start,
        system_s=system_end - system_start,
        peak_rss_bytes=peak_rss,
        rss_after_parse_bytes=_rss(),
        load_end=get_load(),
        parser=parsed,
    )
    if args.mode == "memory":
        report["after_parse"] = _snapshot()
    gc.collect()
    report["rss_after_gc_bytes"] = _rss()
    if args.mode == "memory":
        report["after_gc"] = _snapshot()
        tracemalloc.stop()
    report["power_end"] = _command("pmset", "-g", "batt") if sys.platform == "darwin" else None
    if native_replay is not None:
        parsed.update(_checked_native_metadata(native_replay))
    elif parser is not None:
        if parser.parse_error is not None:
            raise RuntimeError(f"Incomplete replay at {parser.tick}") from parser.parse_error
        parsed.update(match_id=parser.match_id, tick=parser.tick, game_build=parser.game_build)
    elif match is not None:
        if match.parse_error is not None or match.truncated_at_tick is not None:
            raise RuntimeError(f"Incomplete replay at {match.game_end_tick}: {match.parse_error}")
        parsed.update(match_id=match.match_id, tick=match.game_end_tick)
    if parsed["match_id"] != fixture["match_id"]:
        raise RuntimeError(
            f"Replay match ID mismatch: expected {fixture['match_id']}, got {parsed['match_id']}"
        )
    if match is not None:
        assert match.match_id == fixture["match_id"] and len(match.players) == 10
        assert match.duration == fixture["duration"]
        # All output, without removing fields; no full JSON artifacts are needed.
        report["output"] = _checked_output(match)
    if sample:
        assert sample.last_session is not None
        report["sampling"] = _sample_summary(sample.last_session)
    if deterministic:
        stats = pstats.Stats(deterministic)
        report["cprofile"] = {
            "total_s": stats.total_tt,  # type: ignore[attr-defined]
            "functions": [
                {
                    "file": _path(k[0]),
                    "line": k[1],
                    "function": k[2],
                    "primitive_calls": v[0],
                    "calls": v[1],
                    "self_s": v[2],
                    "inclusive_s": v[3],
                }
                for k, v in sorted(stats.stats.items(), key=lambda item: -item[1][2])  # type: ignore[attr-defined]
            ],
        }
    if _parser_commit(args.engine) != commit:
        raise RuntimeError("Git HEAD changed during profiling")
    return report


def main() -> None:
    """Run one fresh-process measurement and save its auditable JSON result."""
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--replay", type=Path, required=True)
    cli.add_argument("--scenario", choices=("public", "core"), required=True)
    cli.add_argument("--mode", choices=("timing", "sample", "memory", "cprofile"), default="timing")
    cli.add_argument("--engine", choices=("python", "rust"), default="rust")
    cli.add_argument("--output", type=Path, required=True)
    cli.add_argument(
        "--profiler-path", type=Path, help="Optional isolated pyinstrument installation"
    )
    args = cli.parse_args()
    if args.engine == "python" and args.scenario != "core":
        cli.error("--engine python requires --scenario core")
    if args.engine == "rust" and args.scenario == "core" and args.mode != "timing":
        cli.error("Rust core profiling requires --mode timing")
    if args.output.exists():
        cli.error(f"Refusing to overwrite {args.output}")
    report = _run(args)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with args.output.open("x") as stream:
        json.dump(report, stream, indent=2)
        stream.write("\n")
    print(
        json.dumps(
            {
                "output": str(args.output),
                **{
                    k: report[k]
                    for k in ("engine", "mode", "scenario", "elapsed_s", "user_s", "peak_rss_bytes")
                },
            }
        ),
        flush=True,
    )


if __name__ == "__main__":
    main()
