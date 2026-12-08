"""Stage and verify the GCS hardening corpus on local SSD before benchmarking."""

from __future__ import annotations

import argparse
import bz2
import hashlib
import json
import os
import shutil
import subprocess
import time
from concurrent.futures import ProcessPoolExecutor, ThreadPoolExecutor, as_completed
from pathlib import Path
from typing import Any


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as fh:
        while chunk := fh.read(1024 * 1024):
            digest.update(chunk)
    return digest.hexdigest()


def download_one(bucket: str, archive_object: str, dest: Path) -> Path:
    if dest.exists() and dest.stat().st_size > 0:
        return dest
    dest.parent.mkdir(parents=True, exist_ok=True)
    uri = f"{bucket.rstrip('/')}/corpus/{archive_object.lstrip('/')}"
    tmp = dest.with_suffix(dest.suffix + ".part")
    proc = subprocess.run(
        ["gcloud", "storage", "cp", uri, str(tmp)],
        capture_output=True,
        text=True,
        check=False,
    )
    if proc.returncode != 0:
        tmp.unlink(missing_ok=True)
        raise RuntimeError(f"Failed downloading {uri}: {proc.stderr.strip()}")
    tmp.replace(dest)
    return dest


def decompress_and_verify(
    entry: dict[str, Any],
    bz2_path: Path,
    dem_path: Path,
    *,
    keep_bz2: bool,
) -> dict[str, Any]:
    expected_size = entry.get("dem_size_bytes")
    expected_sha = entry.get("dem_sha256")
    match_id = entry["match_id"]

    if dem_path.exists() and (expected_size is None or dem_path.stat().st_size == expected_size):
        actual_sha = sha256_file(dem_path)
        if expected_sha is None or actual_sha == expected_sha:
            if not keep_bz2 and bz2_path.exists():
                bz2_path.unlink(missing_ok=True)
            return {
                "match_id": match_id,
                "path": str(dem_path),
                "duration": entry.get("duration"),
                "dem_size_bytes": dem_path.stat().st_size,
                "dem_sha256": actual_sha,
                "game_mode": entry.get("game_mode"),
                "lobby_type": entry.get("lobby_type"),
                "tags": entry.get("tags", []),
            }

    dem_path.parent.mkdir(parents=True, exist_ok=True)
    tmp = dem_path.with_suffix(".dem.part")
    try:
        with bz2_path.open("rb") as head_f:
            magic = head_f.read(8)
        if magic.startswith(b"\x28\xb5\x2f\xfd"):
            if not shutil.which("zstd"):
                raise RuntimeError("zstd binary required for Zstandard replay archive")
            with tmp.open("wb") as out_f:
                proc = subprocess.run(
                    ["zstd", "-dc", str(bz2_path)],
                    stdout=out_f,
                    stderr=subprocess.PIPE,
                    check=False,
                )
            if proc.returncode != 0:
                raise RuntimeError(
                    f"zstd failed on {bz2_path}: {proc.stderr.decode(errors='replace')}"
                )
        elif magic.startswith(b"BZh"):
            if shutil.which("pbzip2"):
                # -p1 avoids N x N thread oversubscription inside ProcessPoolExecutor.
                cmd = ["pbzip2", "-dc", "-p1", str(bz2_path)]
            elif shutil.which("bzip2"):
                cmd = ["bzip2", "-dc", str(bz2_path)]
            else:
                cmd = None
            if cmd is not None:
                with tmp.open("wb") as out_f:
                    proc = subprocess.run(
                        cmd,
                        stdout=out_f,
                        stderr=subprocess.PIPE,
                        check=False,
                    )
                if proc.returncode != 0:
                    raise RuntimeError(
                        f"{cmd[0]} failed on {bz2_path}: {proc.stderr.decode(errors='replace')}"
                    )
            else:
                with bz2.open(bz2_path, "rb") as src, tmp.open("wb") as dst:
                    shutil.copyfileobj(src, dst, length=1024 * 1024)
        elif magic.startswith(b"PBDEMS2"):
            shutil.copy2(bz2_path, tmp)
        else:
            raise RuntimeError(f"Unknown archive magic for {bz2_path}: {magic!r}")

        actual_size = tmp.stat().st_size
        actual_sha = sha256_file(tmp)
        if expected_size is not None and actual_size != expected_size:
            raise RuntimeError(
                f"Size mismatch for {match_id}: expected {expected_size}, got {actual_size}"
            )
        if expected_sha is not None and actual_sha != expected_sha:
            raise RuntimeError(
                f"SHA-256 mismatch for {match_id}: expected {expected_sha}, got {actual_sha}"
            )
        tmp.replace(dem_path)
    except Exception:
        tmp.unlink(missing_ok=True)
        raise

    if not keep_bz2:
        bz2_path.unlink(missing_ok=True)

    return {
        "match_id": match_id,
        "path": str(dem_path),
        "duration": entry.get("duration"),
        "dem_size_bytes": actual_size,
        "dem_sha256": actual_sha,
        "game_mode": entry.get("game_mode"),
        "lobby_type": entry.get("lobby_type"),
        "tags": entry.get("tags", []),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--bucket",
        default=os.environ.get("GEM_CORPUS_BUCKET", ""),
        help="GCS bucket URI containing corpus/index.json (or set GEM_CORPUS_BUCKET)",
    )
    parser.add_argument(
        "--dest",
        type=Path,
        default=Path("/mnt/bench/replays"),
        help="Local staging directory",
    )
    parser.add_argument("--workers", type=int, default=os.cpu_count() or 4)
    parser.add_argument("--keep-bz2", action="store_true")
    parser.add_argument("--limit", type=int, default=0, help="Optional limit for quick smoke tests")
    args = parser.parse_args()
    if not args.bucket:
        parser.error("Specify --bucket or set GEM_CORPUS_BUCKET")

    t0 = time.monotonic()
    index_uri = f"{args.bucket.rstrip('/')}/corpus/index.json"
    print(f"Fetching {index_uri}...", flush=True)
    proc = subprocess.run(
        ["gcloud", "storage", "cat", index_uri],
        capture_output=True,
        text=True,
        check=True,
    )
    index = json.loads(proc.stdout)
    matches: list[dict[str, Any]] = index["matches"]
    if args.limit > 0:
        matches = matches[: args.limit]
    print(f"Staging {len(matches)} replays into {args.dest}...", flush=True)

    bz2_dir = args.dest / "bz2"
    dem_dir = args.dest / "dem"
    bz2_dir.mkdir(parents=True, exist_ok=True)
    dem_dir.mkdir(parents=True, exist_ok=True)

    # Skip download when verified .dem already exists
    to_download: list[tuple[dict[str, Any], Path, Path]] = []
    ready_entries: list[tuple[dict[str, Any], Path, Path]] = []
    for entry in matches:
        match_id = entry["match_id"]
        bz2_path = bz2_dir / f"{match_id}.dem.bz2"
        dem_path = dem_dir / f"{match_id}.dem"
        expected_size = entry.get("dem_size_bytes")
        expected_sha = entry.get("dem_sha256")
        if (
            dem_path.exists()
            and (expected_size is None or dem_path.stat().st_size == expected_size)
            and (expected_sha is None or sha256_file(dem_path) == expected_sha)
        ):
            ready_entries.append((entry, bz2_path, dem_path))
        else:
            to_download.append((entry, bz2_path, dem_path))

    if to_download:
        print(f"Downloading {len(to_download)} archives from GCS...", flush=True)
        with ThreadPoolExecutor(max_workers=min(8, args.workers)) as pool:
            download_futs = {
                pool.submit(download_one, args.bucket, e["archive_object"], bz2_p): e["match_id"]
                for e, bz2_p, _ in to_download
            }
            for done, fut in enumerate(as_completed(download_futs), start=1):
                fut.result()
                if done % 10 == 0 or done == len(download_futs):
                    print(f"  downloaded {done}/{len(download_futs)}", flush=True)

    print(
        f"Decompressing and verifying {len(matches)} replays across {args.workers} workers...",
        flush=True,
    )
    staged: list[dict[str, Any]] = []
    all_work = ready_entries + to_download
    with ProcessPoolExecutor(max_workers=args.workers) as pool:
        verify_futs = {
            pool.submit(
                decompress_and_verify,
                e,
                bz2_p,
                dem_p,
                keep_bz2=args.keep_bz2,
            ): e["match_id"]
            for e, bz2_p, dem_p in all_work
        }
        for done, verify_fut in enumerate(as_completed(verify_futs), start=1):
            staged.append(verify_fut.result())
            if done % 10 == 0 or done == len(verify_futs):
                print(f"  verified {done}/{len(verify_futs)}", flush=True)

    staged.sort(key=lambda item: (item.get("dem_size_bytes") or 0, item["match_id"]))
    total_bytes = sum(item["dem_size_bytes"] for item in staged)
    manifest_out = args.dest / "staged_manifest.json"
    manifest_out.write_text(
        json.dumps(
            {
                "bucket": args.bucket,
                "staged_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
                "count": len(staged),
                "total_bytes": total_bytes,
                "matches": staged,
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
    )
    elapsed = time.monotonic() - t0
    print(
        f"Staged {len(staged)} replays ({total_bytes / 1024**3:.2f} GiB) in {elapsed:.1f}s -> {manifest_out}",
        flush=True,
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
