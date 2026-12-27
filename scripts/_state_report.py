"""Summarize paired historical state checks.

Reference: scripts/benchmark_state_export.py and tests/_state_oracle.py.
"""

from __future__ import annotations

import csv
import math
import re
from collections import Counter
from collections.abc import Callable
from pathlib import Path
from statistics import median
from typing import Any

from scripts._state_heroes import ALIASES, CHECKS, COUNTS, HISTORIES, REQUIRED

BASE_CORPUS = "hy-682-v1"
BEX_CORPUS = "hy-728-v1"

_PHASES = ("parse", "parquet", "ipc", "read_parquet", "ipc_validate_compare", "verify")
_METRICS = {
    "parse_cpu_s": "Parse CPU (s)",
    "parse_wall_s": "Parse wall (s)",
    "parquet_wall_s": "Parquet write wall (s)",
    "read_parquet_wall_s": "Parquet read wall (s)",
    "total_cpu_s": "Benchmark CPU (s)",
    "total_wall_s": "Benchmark wall (s)",
    "peak_bytes": "Benchmark peak RSS (bytes)",
    "parquet_bytes": "Parquet (bytes)",
    "ipc_bytes": "Arrow IPC (bytes)",
}
_SIDES = ("baseline", "candidate")
_PLAN_FIELDS = ("baseline", "candidate", "harness", "corpus", "machine_type", "zone")


def _require(valid: bool, message: str) -> None:
    if not valid:
        raise ValueError(message)


def _integer(value: Any, minimum: int = 0) -> bool:
    return type(value) is int and value >= minimum


def _name(value: Any) -> bool:
    return isinstance(value, str) and bool(value.strip())


def _sha256(value: Any) -> bool:
    return isinstance(value, str) and re.fullmatch(r"[0-9a-f]{64}", value) is not None


def _items(value: Any, item_check: Callable[[Any], bool]) -> bool:
    return isinstance(value, list) and all(item_check(item) for item in value)


def _counts(value: Any) -> bool:
    return isinstance(value, dict) and all(
        _name(name) and _integer(count) for name, count in value.items()
    )


def _seconds(value: Any) -> bool:
    return type(value) in (int, float) and 0 <= value < math.inf


def _build(
    run: dict[str, Any], match: dict[str, Any], prefix_checks: int
) -> dict[str, int | float]:
    _require(type(run.get("id")) is int and run["id"] == match["match_id"], "match ID differs")
    _require(run.get("sha256") == match["dem_sha256"], "replay SHA-256 differs")
    _require(
        _integer(run.get("last_tick")) and run["last_tick"] == match["end"], "last tick differs"
    )
    _require(_integer(run.get("checks"), 1), "checks must be positive")
    _require(
        _integer(run.get("prefix_checks")) and run["prefix_checks"] == prefix_checks,
        f"expected {prefix_checks} prefix checks",
    )
    _require(
        _items(run.get("prefix_mismatches"), _integer)
        and len(run["prefix_mismatches"]) <= prefix_checks,
        "invalid prefix mismatches",
    )
    _require(
        _integer(run.get("mismatches")) and run["mismatches"] <= run["checks"],
        "invalid oracle mismatch count",
    )
    _require(_counts(run.get("mismatches_by_field")), "invalid oracle mismatch fields")
    _require(_items(run.get("ordering_errors"), _name), "invalid ordering errors")
    _require(_counts(run.get("rows")) and bool(run["rows"]), "invalid table row counts")
    for key in ("parquet_bytes", "ipc_bytes"):
        _require(_integer(run.get(key), 1), f"invalid {key}")
    for key in _PHASES:
        phase = run.get(key)
        _require(
            isinstance(phase, dict)
            and _seconds(phase.get("cpu_s"))
            and _seconds(phase.get("wall_s"))
            and _integer(phase.get("peak_bytes"), 1),
            f"invalid benchmark phase {key}",
        )

    return {
        "parse_cpu_s": run["parse"]["cpu_s"],
        "parse_wall_s": run["parse"]["wall_s"],
        "parquet_wall_s": run["parquet"]["wall_s"],
        "read_parquet_wall_s": run["read_parquet"]["wall_s"],
        "total_cpu_s": sum(run[key]["cpu_s"] for key in _PHASES),
        "total_wall_s": sum(run[key]["wall_s"] for key in _PHASES),
        "peak_bytes": max(run[key]["peak_bytes"] for key in _PHASES),
        "parquet_bytes": run["parquet_bytes"],
        "ipc_bytes": run["ipc_bytes"],
    }


def _pair(
    result: dict[str, Any], match: dict[str, Any], prefix_checks: int
) -> tuple[dict[str, Any], list[str]]:
    row = {
        "match_id": match["match_id"],
        "mode": result["mode"],
        "patch": match["patch"],
        "last_tick": match["end"],
        "sha256": match["dem_sha256"],
    }
    metrics = {}
    failures = []
    for side in _SIDES:
        run = result.get(side)
        if not isinstance(run, dict):
            raise ValueError(f"missing {side} result")
        try:
            metrics[side] = _build(run, match, prefix_checks)
        except ValueError as exc:
            raise ValueError(f"{side} {exc}") from exc
        row[f"{side}_checks"] = run["checks"]
        row[f"{side}_prefix_checks"] = run["prefix_checks"]
        row[f"{side}_mismatches"] = run["mismatches"]
        row[f"{side}_prefix_mismatches"] = len(run["prefix_mismatches"])
        row[f"{side}_ordering_errors"] = len(run["ordering_errors"])
        if run["mismatches"]:
            fields = ", ".join(f"{field} ({n})" for field, n in run["mismatches_by_field"].items())
            failures.append(
                f"{side} oracle mismatches at {run['mismatches']} ticks"
                + (f" ({fields})" if fields else "")
            )
        if run["prefix_mismatches"]:
            ticks = ", ".join(map(str, run["prefix_mismatches"]))
            failures.append(f"{side} prefix mismatches at ticks {ticks}")
        if run["ordering_errors"]:
            failures.append(f"{side} ordering errors ({', '.join(run['ordering_errors'])})")

    changed = result.get("changed_tables", ())
    _require(_items(changed, _name), "invalid changed tables")
    baseline_rows = result["baseline"]["rows"]
    candidate_rows = result["candidate"]["rows"]
    row_changes = {
        name
        for name in baseline_rows.keys() | candidate_rows.keys()
        if baseline_rows.get(name) != candidate_rows.get(name)
    }
    tables = sorted(set(changed) | row_changes)
    row["changed_tables"] = " ".join(tables)
    if tables:
        failures.append(f"changed tables ({', '.join(tables)})")
    for key in _METRICS:
        baseline = metrics["baseline"][key]
        candidate = metrics["candidate"][key]
        row[f"baseline_{key}"] = baseline
        row[f"candidate_{key}"] = candidate
        row[f"delta_{key}"] = candidate - baseline
    return row, failures


def _readme(plan: dict[str, Any], rows: list[dict[str, Any]], failures: list[str]) -> str:
    patches = Counter(row["patch"] for row in rows if row["mode"] == plan["modes"][0])
    patch_counts = ", ".join(f"{patch} ({n:,})" for patch, n in sorted(patches.items()))
    status = "failed" if failures else "passed"
    lines = [
        "# Historical state validation",
        "",
        f"**Correctness {status} across {len(rows):,} paired runs.** "
        f"Corpus `{plan['corpus']}` contains {sum(patches.values()):,} replays.",
        f"Patch coverage includes {patch_counts}.",
        "",
        f"- Baseline `{plan['baseline']}`",
        f"- Candidate `{plan['candidate']}`",
        f"- Harness `{plan['harness']}`",
        f"- Manifest SHA-256 `{plan['manifest_sha256']}`",
        f"- Machine `{plan['machine_type']}` in `{plan['zone']}` with {plan['workers']} workers",
        f"- Tracking estimates {'enabled' if plan['include_estimates'] else 'disabled'}",
        "",
        "## Correctness",
        "",
        "Oracle and prefix counts below include both builds. Ordering counts are violations. "
        "Changed runs count each pair with at least one changed table.",
        "",
        "| Mode | Pairs | Oracle checks | Oracle mismatches | Prefix checks | Prefix mismatches |"
        " Ordering errors | Changed runs |",
        "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
    ]
    for mode in plan["modes"]:
        group = [row for row in rows if row["mode"] == mode]
        counts = [
            sum(row[f"{side}_{key}"] for row in group for side in _SIDES)
            for key in (
                "checks",
                "mismatches",
                "prefix_checks",
                "prefix_mismatches",
                "ordering_errors",
            )
        ]
        changed_runs = sum(bool(row["changed_tables"]) for row in group)
        lines.append(
            "| "
            + " | ".join([mode, *(f"{n:,}" for n in (len(group), *counts, changed_runs))])
            + " |"
        )
    if failures:
        lines.extend(["", "### Differences", "", *(f"- {line}" for line in failures[:12])])
        if len(failures) > 12:
            lines.append(
                f"- See the paired CSV and raw results for {len(failures) - 12:,} more pairs."
            )
    lines.extend(
        [
            "",
            "## Performance",
            "",
            "Deltas are medians of per-replay candidate minus baseline differences. "
            "Benchmark time sums the measured phases from parse through oracle verification. "
            "Peak RSS is the process high-water mark over those phases. Timing is informational "
            "and can vary with concurrent workers, host load and filesystem caching.",
            "",
            "| Mode | Metric | Median baseline | Median candidate | Median paired delta |",
            "| --- | --- | ---: | ---: | ---: |",
        ]
    )
    for mode in plan["modes"]:
        group = [row for row in rows if row["mode"] == mode]
        for key, label in _METRICS.items():
            baseline, candidate, delta = [
                median(row[f"{column}_{key}"] for row in group) for column in (*_SIDES, "delta")
            ]
            precision = ",.0f" if key.endswith("_bytes") else ",.3f"
            lines.append(
                f"| {mode} | {label} | {baseline:{precision}} | {candidate:{precision}} | "
                f"{delta:+{precision}} |"
            )
    lines.extend(["", "See [pairs.csv](pairs.csv) for per-replay results.", ""])
    return "\n".join(lines)


def _hero_rows(run: dict[str, Any], side: str) -> dict[str, dict[str, int]]:
    heroes = run.get("heroes")
    if not isinstance(heroes, dict) or len(heroes) != 10:
        raise ValueError(f"{side} expected ten heroes")
    for name, row in heroes.items():
        _require(
            isinstance(name, str) and re.fullmatch(r"npc_dota_hero_[a-z0-9_]+", name) is not None,
            f"{side} invalid hero key",
        )
        _require(_counts(row) and set(row) == set(COUNTS), f"{side} invalid hero counts for {name}")
        _require(
            row["alias_checks"] == len(ALIASES.get(name, ())) * CHECKS
            and row["alias_failures"] <= row["alias_checks"]
            and row["visible"] + row["hidden"] + row["unknown"] == CHECKS
            and row["last_seen"] <= row["hidden"]
            and row["hidden_current"] <= row["current"] <= row["visible"] + row["hidden_current"]
            and all(row[field] <= CHECKS for field in (*REQUIRED, "movement")),
            f"{side} inconsistent observations for {name}",
        )
    return heroes


def _compare_heroes(result: dict[str, Any], totals: dict[str, Counter[str]]) -> list[str]:
    baseline, candidate = (_hero_rows(result[side], side) for side in _SIDES)
    failures = []
    if baseline.keys() != candidate.keys():
        failures.append("changed hero roster")
    for name, row in candidate.items():
        counts = totals.setdefault(name, Counter())
        counts.update(row)
        counts["matches"] += 1
        counts["checks"] += CHECKS
        if name in baseline:
            # An alias fix may improve a baseline that predates the lookup.
            changes = [
                key for key in COUNTS if key != "alias_failures" and baseline[name][key] != row[key]
            ]
            if changes:
                failures.append(f"{name} changed {', '.join(changes)}")
        missing = [key for key in ("samples", "upgrades", *HISTORIES) if not row[key]]
        missing.extend(field for field in REQUIRED if row[field] != CHECKS)
        if missing:
            failures.append(f"{name} missing {', '.join(missing)}")
        if row["alias_failures"]:
            failures.append(f"{name} failed alias lookup")
        if row["hidden_current"]:
            failures.append(f"{name} hidden current sighting")
    return failures


def _write_heroes(output: Path, totals: dict[str, Counter[str]]) -> None:
    with (output / "heroes.csv").open("w", newline="", encoding="utf-8") as file:
        writer = csv.DictWriter(file, fieldnames=["hero", "matches", "checks", *COUNTS])
        writer.writeheader()
        for name, row in sorted(totals.items()):
            writer.writerow({"hero": name, **row})


def _bex_fixtures(corpus: str) -> tuple[list[str], dict[int, dict[str, int]]]:
    versions = [BASE_CORPUS]
    if corpus == BEX_CORPUS:
        versions.append(BEX_CORPUS)
    columns: list[str] = []
    expected: dict[int, dict[str, int]] = {}
    for version in versions:
        fixture = Path(__file__).resolve().parents[1] / f"benchmarks/bex-{version}.csv"
        with fixture.open(encoding="utf-8") as file:
            reader = csv.DictReader(file)
            columns.extend(key for key in reader.fieldnames or () if key not in columns)
            for row in reader:
                mid = int(row.pop("match_id"))
                _require(mid not in expected, f"duplicate frozen Bex match {mid}")
                expected[mid] = {k: int(v) for k, v in row.items()}
    return columns, expected


def _check_bex(output: Path, results: list[dict], mode: str, corpus: str) -> list[str]:
    columns, expected = _bex_fixtures(corpus)
    failures = []
    candidates = {}
    for result in results:
        if result["mode"] != mode:
            continue
        mid = result["candidate"]["id"]
        # Every unlisted match is a negative control, including draft bans.
        wanted = expected.get(mid, {})
        for side in _SIDES:
            actual = result[side].get("bex")
            _require(
                _counts(actual) and all(re.fullmatch(r"[a-z][a-z0-9_]*", key) for key in actual),
                f"Match {mid} invalid {side} Bex evidence",
            )
            changed = sorted(
                k for k in actual.keys() | wanted.keys() if actual.get(k, 0) != wanted.get(k, 0)
            )
            if changed:
                failures.append(f"Match {mid} {side} Bex differences in {', '.join(changed)}.")
        candidates[mid] = result["candidate"]["bex"]
    _require(expected.keys() <= candidates.keys(), "missing frozen Bex replays")
    with (output / "bex.csv").open("w", newline="", encoding="utf-8") as file:
        writer = csv.DictWriter(file, fieldnames=columns, restval=0, extrasaction="ignore")
        writer.writeheader()
        for mid, row in sorted(candidates.items()):
            writer.writerow({**row, "match_id": mid})
    return failures


def write_report(
    output: Path, plan: dict[str, Any], matches: list[dict[str, Any]], results: list[dict[str, Any]]
) -> bool:
    """Write the paired CSV and Markdown summary after validating the complete batch.

    Args:
        output: Existing directory for this run's report.
        plan: Frozen run configuration including the ordered validation modes.
        matches: Frozen manifest entries for the selected replays.
        results: Baseline and candidate results for each replay and mode.

    Returns:
        Whether every pair passed the correctness checks.

    Raises:
        ValueError: The plan, manifest selection, or batch is malformed or incomplete.
    """
    _require(isinstance(plan, dict), "invalid plan")
    _require(type(plan.get("hero_coverage", False)) is bool, "invalid hero coverage setting")
    _require(type(plan.get("bex_mechanics", False)) is bool, "invalid Bex mechanics setting")
    modes = plan.get("modes", ())
    _require(_items(modes, _name) and bool(modes), "missing or invalid modes")
    _require(len(set(modes)) == len(modes), "duplicate mode")
    for field in _PLAN_FIELDS:
        _require(_name(plan.get(field)), f"missing or invalid plan {field}")
    _require(_sha256(plan.get("manifest_sha256")), "invalid manifest SHA-256")
    _require(_integer(plan.get("workers"), 1), "invalid worker count")
    _require(type(plan.get("include_estimates")) is bool, "invalid estimates setting")

    _require(_items(matches, lambda x: isinstance(x, dict)) and bool(matches), "invalid match list")
    manifest = {}
    for match in matches:
        match_id = match.get("match_id")
        _require(_integer(match_id, 1), "invalid manifest match ID")
        _require(match_id not in manifest, f"duplicate manifest match {match_id}")
        _require(
            _sha256(match.get("dem_sha256"))
            and _integer(match.get("end"))
            and _name(match.get("patch")),
            f"incomplete manifest match {match_id}",
        )
        manifest[match_id] = match

    expected = {(match_id, mode) for match_id in manifest for mode in modes}
    _require(_items(results, lambda x: isinstance(x, dict)), "invalid result list")
    heroes: dict[str, Counter[str]] = {}
    rows = {}
    failures = []
    for result in results:
        mode = result.get("mode")
        baseline = result.get("baseline")
        match_id = baseline.get("id") if isinstance(baseline, dict) else None
        _require(_integer(match_id, 1) and _name(mode), "invalid result match ID or mode")
        key = (match_id, mode)
        _require(key in expected, f"unexpected result for match {match_id} in {mode} mode")
        _require(key not in rows, f"duplicate result for match {match_id} in {mode} mode")
        context = f"Match {match_id} in {mode} mode"
        try:
            rows[key], differences = _pair(
                result, manifest[match_id], 18 if mode == modes[-1] else 0
            )
            if plan.get("hero_coverage") and mode == modes[-1]:
                differences.extend(_compare_heroes(result, heroes))
        except ValueError as exc:
            raise ValueError(f"{context} has an invalid result ({exc})") from exc
        if differences:
            failures.append(f"{context} had {' and '.join(differences)}.")

    missing = sorted(expected - rows.keys())
    _require(not missing, f"missing {len(missing)} results (first pairs {missing[:5]})")
    ordered = [rows[key] for key in sorted(rows)]
    with (output / "pairs.csv").open("w", newline="", encoding="utf-8") as csv_file:
        writer = csv.DictWriter(csv_file, fieldnames=list(ordered[0]))
        writer.writeheader()
        writer.writerows(ordered)
    if plan.get("bex_mechanics"):
        failures.extend(_check_bex(output, results, modes[-1], plan["corpus"]))
    summary = _readme(plan, ordered, failures)
    if plan.get("bex_mechanics"):
        summary += "\n[Bex & Bogg mechanics](bex.csv) lists candidate observations for every match, including negative controls.\n"
    if heroes:
        _write_heroes(output, heroes)
        summary += f"\n[Hero coverage](heroes.csv) includes {len(heroes)} candidate heroes across {len(matches)} matches in {modes[-1]} mode.\n"
    (output / "README.md").write_text(summary, encoding="utf-8")
    return not failures
