"""Run paired replay checks on demand. See benchmarks/state-corpus.md.

Reference: scripts/benchmark_state_export.py and benchmarks/cross_parser/stage_corpus.py.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

if not __package__:
    sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from scripts._state_gce import provision
from scripts._state_report import BASE_CORPUS, BEX_CORPUS, write_report

_ROOT = Path(__file__).resolve().parents[1]
_FROZEN = {
    BASE_CORPUS: ("21d09d49d4644c655dc411de7817725138c2789deadddcfd296064927b059852", 113),
    BEX_CORPUS: ("8e12e20b87e18a98ee332e2dc4fe1a342ac899351e6f21c4826e68f5eb1669d7", 127),
}
_SOURCES = (
    "Cargo.toml",
    "Cargo.lock",
    "crates",
    "src",
    "README.md",
    "LICENSE",
    "THIRD_PARTY_LICENSES",
    "uv.lock",
    "pyproject.toml",
)
_RUNNER = (
    "scripts/__init__.py",
    "scripts/benchmark_state_export.py",
    "scripts/_state_worker.py",
    "scripts/_state_heroes.py",
    "scripts/_state_bex.py",
    "scripts/_state_bex_cases.py",
    "scripts/_state_setup.sh",
    "tests/_state_oracle.py",
    "tests/__init__.py",
    "benchmarks/cross_parser/stage_corpus.py",
)


def _revision(ref: str) -> str:
    return subprocess.run(
        ["git", "rev-parse", "--verify", "--end-of-options", f"{ref}^{{commit}}"],
        cwd=_ROOT,
        check=True,
        text=True,
        stdout=subprocess.PIPE,
        timeout=30,
    ).stdout.strip()


def _plan(args: argparse.Namespace) -> dict:
    if not re.fullmatch(r"[a-z][a-z0-9-]{4,28}[a-z0-9]", args.project or ""):
        raise ValueError("Specify --project or CLOUDSDK_CORE_PROJECT with a project ID")
    if not re.fullmatch(r"[a-z]+-[a-z]+[0-9]+-[a-z]", args.zone):
        raise ValueError("Expected a Compute Engine zone such as us-central1-a")
    if not re.fullmatch(r"gs://[a-z0-9][a-z0-9._-]+[a-z0-9]/?", args.bucket or ""):
        raise ValueError("Specify a gs:// bucket using --bucket or GEM_CORPUS_BUCKET")
    if not re.fullmatch(r"[a-z0-9][a-z0-9_-]*", args.corpus):
        raise ValueError("Invalid corpus version")
    if args.bex_mechanics and args.corpus not in _FROZEN:
        raise ValueError("--bex-mechanics requires the frozen hy-682-v1 or hy-728-v1 corpus")
    digest = args.manifest_sha256
    if args.corpus in _FROZEN:
        pinned, _ = _FROZEN[args.corpus]
        if digest and digest != pinned:
            raise ValueError("Cannot override the frozen manifest digest")
        digest = pinned
    if not re.fullmatch(r"[0-9a-f]{64}", digest or ""):
        raise ValueError("Supply the trusted --manifest-sha256 for this corpus version")
    return {
        "project": args.project,
        "zone": args.zone,
        "machine_type": args.machine_type,
        "bucket": args.bucket.rstrip("/"),
        "corpus": args.corpus,
        "manifest_sha256": digest,
        "baseline": _revision(args.baseline),
        "candidate": _revision(args.candidate),
        "harness": _revision("HEAD"),
        "include_estimates": args.include_estimates,
        "hero_coverage": args.hero_coverage or args.bex_mechanics,
        "bex_mechanics": args.bex_mechanics,
        "modes": ["six", "observed", "5hz", "15hz", "full" if args.include_estimates else "30hz"],
        "workers": 16 if args.machine_type == "c3-standard-22" else 6,
    }


def _validate_match(row: dict, version: str) -> None:
    mid = row["match_id"]
    if not re.fullmatch(r"[0-9]+[.][0-9]+[a-z]?", row["patch"]):
        raise ValueError(f"Invalid patch for {mid}")
    if type(mid) is not int or mid <= 0 or row["dem"] != f"{mid}.dem":
        raise ValueError("Invalid match ID or filename")
    prefixes: tuple[str, ...] = ("fixtures", "corpus/matches", f"corpus/versions/{version}/matches")
    if version == BEX_CORPUS:
        # The combined manifest reuses the original 113 objects in place.
        prefixes += (f"corpus/versions/{BASE_CORPUS}/matches",)
    if row["object"] not in {f"{p}/{mid}.dem.bz2" for p in prefixes}:
        raise ValueError(f"Invalid archive object for {mid}")
    for key in ("archive_sha256", "dem_sha256"):
        if not re.fullmatch("[a-f0-9]{64}", row[key]):
            raise ValueError(f"Invalid {key} for {mid}")
    for key in ("archive_size_bytes", "dem_size_bytes", "cut_bytes", "horn", "cut_tick", "end"):
        if type(row[key]) is not int or row[key] <= 0:
            raise ValueError(f"Invalid {key} for {mid}")
    if (
        row["cut_bytes"] >= row["dem_size_bytes"]
        or not row["horn"] + 1200 < row["cut_tick"] < row["end"]
    ):
        raise ValueError(f"Invalid physical cut for {mid}")


def _manifest(plan: dict) -> bytes:
    uri = f"{plan['bucket']}/corpus/versions/{plan['corpus']}/manifest.json"
    data = subprocess.run(
        ["gcloud", "storage", "cat", uri, f"--project={plan['project']}"],
        check=True,
        stdout=subprocess.PIPE,
        timeout=90,
    ).stdout
    if hashlib.sha256(data).hexdigest() != plan["manifest_sha256"]:
        raise ValueError("Manifest SHA-256 mismatch")
    manifest = json.loads(data)
    if manifest["version"] != plan["corpus"] or manifest["schema_version"] != 1:
        raise ValueError("Incorrect corpus version or manifest schema")
    rows = manifest["matches"]
    pinned = _FROZEN.get(plan["corpus"])
    if not rows or (pinned and len(rows) != pinned[1]):
        raise ValueError("Unexpected corpus size")
    for row in rows:
        _validate_match(row, plan["corpus"])
    if len({r["match_id"] for r in rows}) != len(rows) or len(
        {r["dem_sha256"] for r in rows}
    ) != len(rows):
        raise ValueError("Duplicate replay in manifest")
    return data


def _bundle(root: Path, plan: dict, manifest: bytes) -> Path:
    # git archive limits the upload to committed build inputs. Never copy a
    # working directory, local fixtures, ignored files or git credentials.
    bundle = root / "input.tar"
    with tarfile.open(bundle, "w") as archive:
        for name, paths in (("baseline", _SOURCES), ("candidate", _SOURCES), ("harness", _RUNNER)):
            source = root / f"{name}.tar.gz"
            subprocess.run(
                ["git", "archive", "--format=tar.gz", "-o", str(source), plan[name], "--", *paths],
                cwd=_ROOT,
                check=True,
                timeout=120,
            )
            archive.add(source, source.name)
        (root / "plan.json").write_text(json.dumps(plan))
        (root / "manifest.json").write_bytes(manifest)
        archive.add(root / "plan.json", "plan.json")
        archive.add(root / "manifest.json", "tests/fixtures/opendota/manifest.json")
    return bundle


def _run(plan: dict, output: Path) -> bool:
    output.mkdir(parents=True, exist_ok=False)
    (output / "plan.json").write_text(json.dumps(plan, indent=2))
    manifest = _manifest(plan)
    with tempfile.TemporaryDirectory() as folder:
        bundle = _bundle(Path(folder), plan, manifest)
        with provision(plan["project"], plan["zone"], plan["machine_type"]) as worker:
            results = worker.run(bundle)
            (output / "results.json").write_text(json.dumps(results, separators=(",", ":")))
    return write_report(output, plan, json.loads(manifest)["matches"], results)


def main() -> int:
    """Validate a pinned state corpus, provisioning a VM only with --backend gce.

    Returns:
        Zero for a plan or a successful validation, nonzero on any difference or error.
    """
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--backend", choices=["plan", "gce"], default="plan")
    parser.add_argument("--project", default=os.getenv("CLOUDSDK_CORE_PROJECT"))
    parser.add_argument("--zone", default="us-central1-a")
    parser.add_argument("--bucket", default=os.getenv("GEM_CORPUS_BUCKET"))
    parser.add_argument(
        "--machine-type", choices=["c3-standard-8", "c3-standard-22"], default="c3-standard-22"
    )
    parser.add_argument("--baseline", default="origin/main")
    parser.add_argument("--candidate", default="HEAD")
    parser.add_argument("--corpus", default=BASE_CORPUS)
    parser.add_argument("--manifest-sha256")
    parser.add_argument(
        "--hero-coverage",
        action="store_true",
        help="Check per-hero coverage in the final mode and write heroes.csv",
    )
    parser.add_argument(
        "--bex-mechanics",
        action="store_true",
        help="Include per-hero coverage and frozen Bex & Bogg checks on hy-682-v1 or hy-728-v1",
    )
    parser.add_argument("--include-estimates", action="store_true")
    parser.add_argument("--output", type=Path, help="New local report directory")
    args = parser.parse_args()
    try:
        plan = _plan(args)
        print(json.dumps(plan, indent=2), flush=True)
        if args.backend == "plan":
            return 0
        if args.output is None:
            parser.error("--output is required for a GCE run")
        ok = _run(plan, args.output)
        print(f"{'PASS' if ok else 'DIFFERENCES'} — {args.output / 'README.md'}")
        return int(not ok)
    except (OSError, ValueError, KeyError, subprocess.SubprocessError, RuntimeError) as exc:
        print(f"State validation failed: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
