"""Exercise the paired historical state report at its batch boundary."""

from __future__ import annotations

import csv
from copy import deepcopy
from pathlib import Path
from typing import Any

import pytest

from scripts._state_report import write_report


def _match(match_id: int, patch: str) -> dict[str, Any]:
    return {"match_id": match_id, "patch": patch, "dem_sha256": f"{match_id:064x}", "end": 100}


def _result(match: dict[str, Any], mode: str) -> dict[str, Any]:
    baseline = {
        "id": match["match_id"],
        "sha256": match["dem_sha256"],
        "last_tick": match["end"],
        "checks": 12,
        "mismatches": 0,
        "ordering_errors": [],
        "mismatches_by_field": {},
        "prefix_checks": 18 if mode == "full" else 0,
        "prefix_mismatches": [],
        "rows": {"state_heroes": 10},
        "parquet_bytes": 100_000,
        "ipc_bytes": 120_000,
    }
    for phase in ("parse", "parquet", "ipc", "read_parquet", "ipc_validate_compare", "verify"):
        baseline[phase] = {"wall_s": 4.0, "cpu_s": 1.0, "peak_bytes": 256 * 1024 * 1024}
    candidate = deepcopy(baseline)
    candidate["parse"]["cpu_s"] = 1.5
    candidate["parquet_bytes"] = 85_000
    return {
        "mode": mode,
        "baseline": baseline,
        "candidate": candidate,
        "changed_tables": [],
    }


@pytest.fixture
def batch() -> tuple[dict[str, Any], list[dict[str, Any]], list[dict[str, Any]]]:
    plan = {
        "corpus": "frozen-113",
        "baseline": "base-revision",
        "candidate": "candidate-revision",
        "harness": "harness-revision",
        "manifest_sha256": "a" * 64,
        "modes": ["six", "full"],
        "workers": 4,
        "machine_type": "c4-standard-8",
        "zone": "us-central1-a",
        "include_estimates": True,
    }
    matches = [_match(123, "7.41"), _match(456, "7.42")]
    results = [_result(match, mode) for match in reversed(matches) for mode in plan["modes"]]
    return plan, matches, results


def test_reports_both_builds_and_passes(tmp_path: Path, batch) -> None:
    assert write_report(tmp_path, *batch)
    with (tmp_path / "pairs.csv").open(newline="", encoding="utf-8") as csv_file:
        rows = list(csv.DictReader(csv_file))
    assert [(row["match_id"], row["mode"]) for row in rows] == [
        ("123", "full"),
        ("123", "six"),
        ("456", "full"),
        ("456", "six"),
    ]
    assert rows[0]["baseline_checks"] == rows[0]["candidate_checks"] == "12"
    assert rows[0]["candidate_prefix_checks"] == "18"
    assert rows[1]["candidate_prefix_checks"] == "0"
    assert float(rows[0]["delta_parse_cpu_s"]) == pytest.approx(0.5)
    assert int(rows[0]["delta_parquet_bytes"]) == -15_000

    readme = (tmp_path / "README.md").read_text(encoding="utf-8")
    assert "Correctness passed across 4 paired runs" in readme
    assert "7.41 (1), 7.42 (1)" in readme
    assert "| full | 2 | 48 | 0 | 72 | 0 | 0 | 0 |" in readme
    assert "| full | Parse CPU (s) | 1.000 | 1.500 | +0.500 |" in readme
    assert "| full | Parquet (bytes) | 100,000 | 85,000 | -15,000 |" in readme


@pytest.mark.parametrize(
    ("side", "key", "value", "error"),
    [
        ("baseline", "sha256", "b" * 64, "baseline replay SHA-256 differs"),
        ("candidate", "last_tick", 999, "candidate last tick differs"),
        ("candidate", "id", 123, "candidate match ID differs"),
        ("baseline", "checks", 0, "baseline checks must be positive"),
        ("candidate", "checks", True, "candidate checks must be positive"),
        ("candidate", "prefix_checks", 18, "candidate expected 0 prefix checks"),
        ("baseline", "rows", {}, "baseline invalid table row counts"),
        ("candidate", "parse", {"cpu_s": float("nan")}, "candidate invalid benchmark phase parse"),
    ],
)
def test_rejects_incomplete_build_data(
    tmp_path: Path, batch, side: str, key: str, value: Any, error: str
) -> None:
    batch[2][0][side][key] = value
    with pytest.raises(ValueError, match=error):
        write_report(tmp_path, *batch)
    assert list(tmp_path.iterdir()) == []


@pytest.mark.parametrize("problem", ["missing", "duplicate", "unexpected"])
def test_requires_exact_batch(tmp_path: Path, batch, problem: str) -> None:
    results = batch[2]
    if problem == "missing":
        results.pop()
    elif problem == "duplicate":
        results.append(results[0])
    else:
        results[0]["mode"] = "unknown"
    with pytest.raises(ValueError, match=problem):
        write_report(tmp_path, *batch)
    assert list(tmp_path.iterdir()) == []


def test_reports_detected_differences(tmp_path: Path, batch) -> None:
    six, full = batch[2][:2]
    six["baseline"]["ordering_errors"] = ["state_heroes key order"]
    six["candidate"].update(mismatches=1, mismatches_by_field={"heroes": 1})
    full["baseline"]["prefix_mismatches"] = [10, 17]
    full["changed_tables"] = ["state_pauses"]
    full["candidate"]["rows"]["state_heroes"] = 9

    assert not write_report(tmp_path, *batch)
    readme = (tmp_path / "README.md").read_text(encoding="utf-8")
    assert "Correctness failed across 4 paired runs" in readme
    assert "| six | 2 | 48 | 1 | 0 | 0 | 1 | 0 |" in readme
    assert "| full | 2 | 48 | 0 | 72 | 2 | 0 | 1 |" in readme
    assert "Match 456 in six mode had baseline ordering errors (state_heroes key order)" in readme
    assert "candidate oracle mismatches at 1 ticks (heroes (1))" in readme
    assert "Match 456 in full mode had baseline prefix mismatches at ticks 10, 17" in readme
    assert "changed tables (state_heroes, state_pauses)" in readme
