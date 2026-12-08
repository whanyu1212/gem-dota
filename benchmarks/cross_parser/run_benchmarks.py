"""Cross-parser benchmark suite for gem vs source2-demo, manta, clarity, and odota/parser.

Designed to run on a dedicated Linux GCE VM (e.g., c3-standard-8) against a
locally staged copy of the GCS replay corpus.
"""

from __future__ import annotations

import argparse
import gc
import hashlib
import http.client
import json
import os
import platform
import random
import re
import resource
import shutil
import statistics
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
from concurrent.futures import ThreadPoolExecutor, as_completed
from contextlib import nullcontext
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

GNU_TIME_USER_RE = re.compile(r"User time \(seconds\):\s*([0-9.]+)")
GNU_TIME_SYS_RE = re.compile(r"System time \(seconds\):\s*([0-9.]+)")
GNU_TIME_RSS_RE = re.compile(r"Maximum resident set size \(kbytes\):\s*(\d+)")
VM_HWM_RE = re.compile(r"^VmHWM:\s*(\d+)\s*kB", re.MULTILINE)
VM_RSS_RE = re.compile(r"^VmRSS:\s*(\d+)\s*kB", re.MULTILINE)
PPID_RE = re.compile(r"^PPid:\s*(\d+)", re.MULTILINE)


def _sample_tree_rss_kib(root_pid: int) -> int | None:
    """Return total resident set size (KiB) of root_pid and all live descendants."""
    try:
        import psutil
    except ImportError:
        psutil = None

    if psutil is not None:
        try:
            root = psutil.Process(root_pid)
            procs = [root, *root.children(recursive=True)]
        except psutil.Error:
            return None
        total_bytes = 0
        for proc in procs:
            try:
                total_bytes += proc.memory_info().rss
            except psutil.Error:
                continue
        return total_bytes // 1024

    proc_root = Path("/proc")
    if not proc_root.is_dir():
        return None
    children_by_ppid: dict[int, list[int]] = {}
    rss_by_pid: dict[int, int] = {}
    for entry in proc_root.iterdir():
        if not entry.name.isdigit():
            continue
        pid = int(entry.name)
        try:
            text = (entry / "status").read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        ppid_match = PPID_RE.search(text)
        rss_match = VM_RSS_RE.search(text)
        if ppid_match is not None:
            children_by_ppid.setdefault(int(ppid_match.group(1)), []).append(pid)
        if rss_match is not None:
            rss_by_pid[pid] = int(rss_match.group(1))
    if root_pid not in rss_by_pid:
        return None
    total_kib = 0
    stack = [root_pid]
    seen: set[int] = set()
    while stack:
        pid = stack.pop()
        if pid in seen:
            continue
        seen.add(pid)
        total_kib += rss_by_pid.get(pid, 0)
        stack.extend(children_by_ppid.get(pid, ()))
    return total_kib


class _ProcessTreeRssMonitor:
    """Background sampler tracking peak aggregate RSS across a process tree."""

    def __init__(self, root_pid: int, *, interval_s: float = 0.05) -> None:
        self._root_pid = root_pid
        self._interval_s = interval_s
        self._stop = threading.Event()
        self._thread: threading.Thread | None = None
        self.peak_kib: int | None = None

    def _poll_once(self) -> None:
        sample = _sample_tree_rss_kib(self._root_pid)
        if sample is not None and (self.peak_kib is None or sample > self.peak_kib):
            self.peak_kib = sample

    def _run(self) -> None:
        while not self._stop.is_set():
            self._poll_once()
            self._stop.wait(self._interval_s)
        self._poll_once()

    def __enter__(self) -> _ProcessTreeRssMonitor:
        self._poll_once()
        self._thread = threading.Thread(target=self._run, daemon=True)
        self._thread.start()
        return self

    def __exit__(self, *_: object) -> None:
        self._stop.set()
        if self._thread is not None:
            self._thread.join(timeout=2.0)
            self._thread = None


def read_proc_vm_hwm_kib(pid: int) -> int | None:
    try:
        text = Path(f"/proc/{pid}/status").read_text(encoding="utf-8")
    except OSError:
        return None
    match = VM_HWM_RE.search(text)
    return int(match.group(1)) if match else None


def read_self_maxrss_kib() -> int:
    # On Linux ru_maxrss is in KiB; on macOS it is bytes.
    rss = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
    return rss // 1024 if sys.platform == "darwin" else rss


def run_timed_subprocess(
    cmd: list[str],
    *,
    timeout_s: int = 1800,
    env: dict[str, str] | None = None,
) -> dict[str, Any]:
    """Run cmd wrapped with /usr/bin/time -v and return timing + parsed JSON stdout lines."""
    use_gnu_time = Path("/usr/bin/time").exists() and sys.platform.startswith("linux")
    full_cmd = ["/usr/bin/time", "-v", *cmd] if use_gnu_time else cmd
    t0 = time.monotonic()
    proc = subprocess.run(
        full_cmd,
        capture_output=True,
        text=True,
        timeout=timeout_s,
        env=env,
        check=False,
    )
    proc_wall_s = time.monotonic() - t0
    if proc.returncode != 0:
        raise RuntimeError(
            f"Command failed (rc={proc.returncode}): {' '.join(cmd)}\n"
            f"STDOUT:\n{proc.stdout[-2000:]}\nSTDERR:\n{proc.stderr[-2000:]}"
        )

    user_cpu_s: float | None = None
    sys_cpu_s: float | None = None
    peak_rss_kib: int | None = None
    if use_gnu_time:
        if m := GNU_TIME_USER_RE.search(proc.stderr):
            user_cpu_s = float(m.group(1))
        if m := GNU_TIME_SYS_RE.search(proc.stderr):
            sys_cpu_s = float(m.group(1))
        if m := GNU_TIME_RSS_RE.search(proc.stderr):
            peak_rss_kib = int(m.group(1))

    records: list[dict[str, Any]] = []
    for line in proc.stdout.splitlines():
        line = line.strip()
        if line.startswith("{") and line.endswith("}"):
            records.append(json.loads(line))

    return {
        "cmd": cmd,
        "proc_wall_s": proc_wall_s,
        "user_cpu_s": user_cpu_s,
        "sys_cpu_s": sys_cpu_s,
        "peak_rss_kib": peak_rss_kib,
        "records": records,
    }


def _gem_worker_main(argv: list[str]) -> int:
    """Internal isolated Python worker for gem.parse / parse_many / parquet benchmarks."""
    parser = argparse.ArgumentParser()
    parser.add_argument("--mode", choices=["parse", "parse_many", "parquet"], required=True)
    parser.add_argument("--workers", type=int, default=1)
    parser.add_argument("--warmup", type=int, default=0)
    parser.add_argument("--label", default="gem-parse")
    parser.add_argument("files", nargs="+")
    args = parser.parse_args(argv)

    import gem

    if args.mode == "parse":
        for idx, file_path in enumerate(args.files):
            gc.collect()
            t0 = time.monotonic()
            match = gem.parse(file_path)
            wall_s = time.monotonic() - t0
            if match.parse_error is not None:
                raise RuntimeError(f"gem.parse failed on {file_path}: {match.parse_error}")
            if idx >= args.warmup:
                print(
                    json.dumps(
                        {
                            "engine": args.label,
                            "file": file_path,
                            "wall_s": round(wall_s, 6),
                            "end_tick": match.game_end_tick,
                            "combat_log_entries": len(match.combat_log),
                            "players": len(match.players),
                            "wards": len(match.wards),
                            "rss_kib": read_self_maxrss_kib(),
                        }
                    ),
                    flush=True,
                )
            # Release previous ParsedMatch before next gc.collect() / gem.parse() so
            # teardown isn't charged to the next replay and peak RSS stays bounded.
            del match
    elif args.mode == "parse_many":
        gc.collect()
        t0 = time.monotonic()
        results = gem.parse_many(args.files, workers=args.workers, progress=False)
        wall_s = time.monotonic() - t0
        failures = [r.path for r in results if not r.ok or r.match is None or r.match.parse_error]
        if failures:
            raise RuntimeError(f"gem.parse_many failed on {len(failures)} replays: {failures[:5]}")
        print(
            json.dumps(
                {
                    "engine": args.label,
                    "workers": args.workers,
                    "count": len(results),
                    "wall_s": round(wall_s, 6),
                    "total_combat_log": sum(len(r.match.combat_log) for r in results if r.match),
                    "rss_kib": read_self_maxrss_kib(),
                }
            ),
            flush=True,
        )
    elif args.mode == "parquet":
        rss_mon = _ProcessTreeRssMonitor(os.getpid()) if args.workers > 1 else None
        with tempfile.TemporaryDirectory(prefix="gem-bench-parquet-") as tmpdir:
            gc.collect()
            with rss_mon if rss_mon is not None else nullcontext():
                t0 = time.monotonic()
                written = gem.parse_many_to_parquet(
                    args.files, tmpdir, workers=args.workers, progress=False
                )
                wall_s = time.monotonic() - t0
            expected_stems = {Path(f).stem for f in args.files}
            written_stems = {p.parent.name for p in written}
            missing = sorted(expected_stems - written_stems)
            if missing:
                raise RuntimeError(
                    f"gem.parse_many_to_parquet missed {len(missing)} replays: {missing[:5]}"
                )
            parquet_bytes = sum(p.stat().st_size for p in written)
            print(
                json.dumps(
                    {
                        "engine": args.label,
                        "workers": args.workers,
                        "count": len(expected_stems),
                        "files_written": len(written),
                        "wall_s": round(wall_s, 6),
                        "parquet_bytes": parquet_bytes,
                        "rss_kib": read_self_maxrss_kib(),
                        "tree_peak_rss_kib": rss_mon.peak_kib if rss_mon is not None else None,
                    }
                ),
                flush=True,
            )
    return 0


class OdotaHttpServer:
    """Manages a persistent odota/parser HTTP server on 127.0.0.1:5600."""

    PORT = 5600

    def __init__(self, jar_path: Path, *, heap: str = "16g") -> None:
        self.jar_path = jar_path
        self.heap = heap
        self.proc: subprocess.Popen[bytes] | None = None
        self._stderr_file: Any = None

    def _healthz_ok(self) -> bool:
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{self.PORT}/healthz", timeout=1.0) as r:
                return bool(r.status == 200 and r.read().strip() == b"ok")
        except Exception:
            return False

    def __enter__(self) -> OdotaHttpServer:
        if self._healthz_ok():
            raise RuntimeError(
                f"Port {self.PORT} is already serving /healthz; stop the existing server first"
            )
        # Redirect stderr to a temp file rather than a 64 KiB pipe so long batch runs
        # cannot deadlock if Clarity/SLF4J writes diagnostic output.
        self._stderr_file = tempfile.TemporaryFile(mode="w+b")
        try:
            self.proc = subprocess.Popen(
                ["java", f"-Xmx{self.heap}", "-jar", str(self.jar_path)],
                stdout=subprocess.DEVNULL,
                stderr=self._stderr_file,
            )
            deadline = time.monotonic() + 30.0
            while time.monotonic() < deadline:
                if self.proc.poll() is not None:
                    self._stderr_file.seek(0)
                    err = self._stderr_file.read().decode("utf-8", errors="replace")
                    raise RuntimeError(f"odota/parser exited early ({self.proc.returncode}): {err}")
                if self._healthz_ok():
                    return self
                time.sleep(0.2)
            raise RuntimeError("Timed out waiting for odota/parser /healthz")
        except BaseException:
            self.__exit__(None, None, None)
            raise

    def __exit__(self, *_: object) -> None:
        if self.proc is not None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait(timeout=5)
            self.proc = None
        if self._stderr_file is not None:
            self._stderr_file.close()
            self._stderr_file = None

    def peak_rss_kib(self) -> int | None:
        return read_proc_vm_hwm_kib(self.proc.pid) if self.proc else None

    def parse_one(self, path: str, *, decode_json: bool = False) -> dict[str, Any]:
        t0 = time.monotonic()
        payload = Path(path).read_bytes()
        conn = http.client.HTTPConnection("127.0.0.1", self.PORT, timeout=600)
        try:
            conn.request(
                "POST", "/?blob", body=payload, headers={"Content-Length": str(len(payload))}
            )
            resp = conn.getresponse()
            body = resp.read()
        finally:
            conn.close()
        http_wall_s = time.monotonic() - t0
        if resp.status != 200 or not body:
            raise RuntimeError(f"odota/parser HTTP {resp.status} (len={len(body)}) for {path}")

        json_wall_s = 0.0
        if decode_json:
            tj = time.monotonic()
            parsed = json.loads(body)
            json_wall_s = time.monotonic() - tj
            if not isinstance(parsed, dict) or not parsed.get("players"):
                raise RuntimeError(f"odota/parser returned invalid match JSON for {path}")

        return {
            "file": path,
            "http_wall_s": round(http_wall_s, 6),
            "json_decode_s": round(json_wall_s, 6),
            "total_wall_s": round(http_wall_s + json_wall_s, 6),
            "output_bytes": len(body),
        }


def collect_env_info(work_dir: Path) -> dict[str, Any]:
    lscpu = ""
    if shutil.which("lscpu"):
        lscpu = subprocess.run(["lscpu"], capture_output=True, text=True, check=False).stdout
    meminfo = ""
    if Path("/proc/meminfo").exists():
        meminfo = "\n".join(Path("/proc/meminfo").read_text(encoding="utf-8").splitlines()[:5])
    build_manifest: dict[str, Any] = {}
    manifest_path = work_dir / "build_manifest.json"
    if manifest_path.exists():
        build_manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    return {
        "timestamp_utc": datetime.now(timezone.utc).isoformat(),
        "hostname": platform.node(),
        "platform": platform.platform(),
        "machine": platform.machine(),
        "cpu_count": os.cpu_count(),
        "lscpu": lscpu.strip(),
        "meminfo": meminfo.strip(),
        "build_manifest": build_manifest,
    }


def prewarm_page_cache(paths: list[str]) -> None:
    """Read staged files once so all parsers observe the same warm OS page cache."""
    for p in paths:
        with Path(p).open("rb") as fh:
            while fh.read(4 * 1024 * 1024):
                pass


def select_micro_replays(matches: list[dict[str, Any]], count: int = 5) -> list[dict[str, Any]]:
    ordered = sorted(matches, key=lambda m: (m["dem_size_bytes"], m["match_id"]))
    if len(ordered) <= count:
        return ordered
    indices = sorted({round(i * (len(ordered) - 1) / (count - 1)) for i in range(count)})
    return [ordered[i] for i in indices]


def build_commands(work_dir: Path) -> dict[str, Any]:
    return {
        "gem_py": sys.executable,
        "gem_core": str(work_dir / "gem-core-bench"),
        "source2_demo": str(work_dir / "source2-demo-bench"),
        "manta": str(work_dir / "manta-bench"),
        "clarity_jar": str(work_dir / "clarity-bench.jar"),
        "odota_jar": str(work_dir / "odota-parser.jar"),
        "odota_cli_cp": f"{work_dir / 'odota-cli-classes'}:{work_dir / 'odota-parser.jar'}",
    }


def run_smoke(work_dir: Path, sample_match: dict[str, Any]) -> dict[str, Any]:
    bins = build_commands(work_dir)
    path = sample_match["path"]
    print(
        f"==> Smoke testing all engines on match {sample_match['match_id']} ({sample_match['dem_size_bytes'] / 1048576:.1f} MiB)...",
        flush=True,
    )
    results: dict[str, Any] = {}

    tests = [
        ("gem-parse", [bins["gem_py"], __file__, "--gem-worker", "--mode", "parse", path]),
        ("gem-core-full", [bins["gem_core"], "--mode", "full", path]),
        ("gem-core-minimal", [bins["gem_core"], "--mode", "minimal", path]),
        ("source2-demo", [bins["source2_demo"], path]),
        ("manta", [bins["manta"], path]),
        ("clarity-cold", ["java", "-Xmx4g", "-jar", bins["clarity_jar"], path]),
        ("odota-cli-cold", ["java", "-Xmx4g", "-cp", bins["odota_cli_cp"], "OdotaCli", path]),
    ]
    for name, cmd in tests:
        res = run_timed_subprocess(cmd)
        rec = res["records"][0]
        results[name] = {
            "wall_s": rec["wall_s"],
            "proc_wall_s": round(res["proc_wall_s"], 6),
            "peak_rss_mib": round((res["peak_rss_kib"] or 0) / 1024.0, 2),
            "record": rec,
        }
        print(
            f"  [OK] {name:18s} wall={rec['wall_s']:.3f}s  proc={res['proc_wall_s']:.3f}s  "
            f"rss={results[name]['peak_rss_mib']:.1f} MiB  summary={rec}",
            flush=True,
        )

    with OdotaHttpServer(Path(bins["odota_jar"])) as srv:
        http_res = srv.parse_one(path, decode_json=True)
        results["odota-http"] = {
            **http_res,
            "server_peak_rss_mib": round((srv.peak_rss_kib() or 0) / 1024.0, 2),
        }
        print(
            f"  [OK] {'odota-http':18s} http={http_res['http_wall_s']:.3f}s  "
            f"+json={http_res['total_wall_s']:.3f}s  bytes={http_res['output_bytes']}",
            flush=True,
        )

    # Cross-check combat log counts and Track B hero sampling parity across engines
    cl_counts = {
        k: results[k]["record"]["combat_log_entries"]
        for k in (
            "gem-parse",
            "gem-core-full",
            "gem-core-minimal",
            "source2-demo",
            "manta",
            "clarity-cold",
        )
    }
    for eng, cnt in cl_counts.items():
        if cnt <= 0:
            raise RuntimeError(
                f"Smoke parity check failed: {eng} reported {cnt} combat-log entries"
            )

    core_engines = ("gem-core-minimal", "source2-demo", "manta", "clarity-cold")
    hero_samples = {k: results[k]["record"]["hero_samples"] for k in core_engines}
    end_ticks = {k: results[k]["record"]["end_tick"] for k in core_engines}
    if any(v <= 0 for v in hero_samples.values()) or len(set(hero_samples.values())) != 1:
        raise RuntimeError(f"Smoke parity check failed: hero_samples mismatch {hero_samples}")
    if len(set(end_ticks.values())) != 1:
        raise RuntimeError(f"Smoke parity check failed: end_tick mismatch {end_ticks}")

    print(f"  Combat-log counts across engines: {cl_counts}", flush=True)
    print(f"  Track B hero_samples parity: {hero_samples}", flush=True)
    return {
        "match": sample_match,
        "engines": results,
        "combat_log_counts": cl_counts,
        "hero_samples": hero_samples,
    }


def run_micro(
    work_dir: Path,
    micro_matches: list[dict[str, Any]],
    warmup_matches: list[dict[str, Any]],
    *,
    repeats: int = 3,
) -> dict[str, Any]:
    bins = build_commands(work_dir)
    micro_paths = [m["path"] for m in micro_matches]
    warmup_paths = [m["path"] for m in warmup_matches]
    print(f"==> Pre-warming page cache for {len(micro_paths)} micro replays...", flush=True)
    prewarm_page_cache(micro_paths)

    cold_engines = [
        (
            "gem-parse-cold",
            lambda p: [
                bins["gem_py"],
                __file__,
                "--gem-worker",
                "--mode",
                "parse",
                "--label",
                "gem-parse-cold",
                p,
            ],
        ),
        ("gem-core-full", lambda p: [bins["gem_core"], "--mode", "full", p]),
        ("gem-core-minimal", lambda p: [bins["gem_core"], "--mode", "minimal", p]),
        ("source2-demo", lambda p: [bins["source2_demo"], p]),
        ("manta", lambda p: [bins["manta"], p]),
        (
            "clarity-cold",
            lambda p: ["java", "-Xmx4g", "-jar", bins["clarity_jar"], "--label", "clarity-cold", p],
        ),
        (
            "odota-cli-cold",
            lambda p: [
                "java",
                "-Xmx4g",
                "-cp",
                bins["odota_cli_cp"],
                "OdotaCli",
                "--label",
                "odota-cli-cold",
                p,
            ],
        ),
    ]

    observations: list[dict[str, Any]] = []
    print(
        f"==> Running micro cold suite ({len(micro_matches)} replays x {repeats} interleaved reps)...",
        flush=True,
    )
    for rep in range(repeats):
        order = cold_engines[rep % len(cold_engines) :] + cold_engines[: rep % len(cold_engines)]
        if rep % 2 == 1:
            order = list(reversed(order))
        for match in micro_matches:
            for engine_name, cmd_fn in order:
                res = run_timed_subprocess(cmd_fn(match["path"]))
                rec = res["records"][0]
                obs = {
                    "tier": "micro_cold",
                    "engine": engine_name,
                    "rep": rep + 1,
                    "match_id": match["match_id"],
                    "dem_size_bytes": match["dem_size_bytes"],
                    "duration": match["duration"],
                    "wall_s": rec["wall_s"],
                    "proc_wall_s": round(res["proc_wall_s"], 6),
                    "user_cpu_s": res["user_cpu_s"],
                    "sys_cpu_s": res["sys_cpu_s"],
                    "peak_rss_kib": res["peak_rss_kib"],
                    "record": rec,
                }
                observations.append(obs)
                print(
                    f"  [rep {rep + 1}/{repeats}] {match['match_id']} {engine_name:18s} "
                    f"wall={rec['wall_s']:.3f}s  proc={res['proc_wall_s']:.3f}s  "
                    f"rss={(res['peak_rss_kib'] or 0) / 1024:.1f} MiB",
                    flush=True,
                )

    # Warm in-process runs (3 untimed warmup replays, then micro_paths repeated `repeats` times)
    repeated_micro = [p for _ in range(repeats) for p in micro_paths]
    warm_seq = warmup_paths + repeated_micro
    warm_specs = [
        (
            "gem-parse-warm",
            [
                bins["gem_py"],
                __file__,
                "--gem-worker",
                "--mode",
                "parse",
                "--label",
                "gem-parse-warm",
                "--warmup",
                str(len(warmup_paths)),
                *warm_seq,
            ],
        ),
        (
            "clarity-warm",
            [
                "java",
                "-Xmx4g",
                "-jar",
                bins["clarity_jar"],
                "--label",
                "clarity-warm",
                "--warmup",
                str(len(warmup_paths)),
                *warm_seq,
            ],
        ),
        (
            "odota-cli-warm",
            [
                "java",
                "-Xmx4g",
                "-cp",
                bins["odota_cli_cp"],
                "OdotaCli",
                "--label",
                "odota-cli-warm",
                "--warmup",
                str(len(warmup_paths)),
                *warm_seq,
            ],
        ),
    ]
    by_path = {m["path"]: m for m in micro_matches}
    print("==> Running micro warm in-process loops (gem, clarity, odota-cli)...", flush=True)
    for engine_name, cmd in warm_specs:
        res = run_timed_subprocess(cmd)
        for idx, rec in enumerate(res["records"]):
            match = by_path[rec["file"]]
            observations.append(
                {
                    "tier": "micro_warm",
                    "engine": engine_name,
                    "rep": (idx // len(micro_paths)) + 1,
                    "match_id": match["match_id"],
                    "dem_size_bytes": match["dem_size_bytes"],
                    "duration": match["duration"],
                    "wall_s": rec["wall_s"],
                    "proc_wall_s": None,
                    "user_cpu_s": None,
                    "sys_cpu_s": None,
                    "peak_rss_kib": res["peak_rss_kib"],
                    "record": rec,
                }
            )
        print(
            f"  [warm] {engine_name:18s} completed {len(res['records'])} parses, "
            f"peak_rss={(res['peak_rss_kib'] or 0) / 1024:.1f} MiB",
            flush=True,
        )

    print("==> Running micro warm HTTP server (odota/parser POST /?blob)...", flush=True)
    with OdotaHttpServer(Path(bins["odota_jar"])) as srv:
        for wp in warmup_paths:
            srv.parse_one(wp, decode_json=False)
        for rep in range(repeats):
            for match in micro_matches:
                r = srv.parse_one(match["path"], decode_json=True)
                rss_kib = srv.peak_rss_kib()
                observations.append(
                    {
                        "tier": "micro_warm",
                        "engine": "odota-http-warm",
                        "rep": rep + 1,
                        "match_id": match["match_id"],
                        "dem_size_bytes": match["dem_size_bytes"],
                        "duration": match["duration"],
                        "wall_s": r["http_wall_s"],
                        "proc_wall_s": None,
                        "user_cpu_s": None,
                        "sys_cpu_s": None,
                        "peak_rss_kib": rss_kib,
                        "record": r,
                    }
                )
                observations.append(
                    {
                        "tier": "micro_warm",
                        "engine": "odota-http-warm+json",
                        "rep": rep + 1,
                        "match_id": match["match_id"],
                        "dem_size_bytes": match["dem_size_bytes"],
                        "duration": match["duration"],
                        "wall_s": r["total_wall_s"],
                        "proc_wall_s": None,
                        "user_cpu_s": None,
                        "sys_cpu_s": None,
                        "peak_rss_kib": rss_kib,
                        "record": r,
                    }
                )
        print(
            f"  [warm] odota-http         server peak_rss={(srv.peak_rss_kib() or 0) / 1024:.1f} MiB",
            flush=True,
        )

    return {
        "micro_matches": micro_matches,
        "warmup_matches": warmup_matches,
        "repeats": repeats,
        "observations": observations,
    }


def _summarize_per_replay(
    per_replay: list[dict[str, Any]], total_bytes: int, total_wall_s: float
) -> dict[str, Any]:
    walls = sorted(float(r["wall_s"]) for r in per_replay)
    n = len(walls)
    return {
        "count": n,
        "total_bytes": total_bytes,
        "total_wall_s": round(total_wall_s, 4),
        "mib_per_s": round((total_bytes / 1048576.0) / total_wall_s, 2)
        if total_wall_s > 0
        else 0.0,
        "matches_per_min": round(n / (total_wall_s / 60.0), 2) if total_wall_s > 0 else 0.0,
        "p50_s": round(statistics.median(walls), 4) if n else 0.0,
        "p90_s": round(walls[min(n - 1, int(0.90 * (n - 1)))], 4) if n else 0.0,
        "p95_s": round(walls[min(n - 1, int(0.95 * (n - 1)))], 4) if n else 0.0,
        "max_s": round(walls[-1], 4) if n else 0.0,
    }


def run_corpus(
    work_dir: Path,
    matches: list[dict[str, Any]],
    *,
    worker_counts: list[int],
) -> dict[str, Any]:
    bins = build_commands(work_dir)
    rng = random.Random(42)
    shuffled = list(matches)
    rng.shuffle(shuffled)
    paths = [m["path"] for m in shuffled]
    total_bytes = sum(m["dem_size_bytes"] for m in shuffled)
    warmup_paths = paths[: min(3, len(paths))]

    print(
        f"==> Pre-warming page cache for {len(paths)} corpus replays ({total_bytes / 1024**3:.2f} GiB)...",
        flush=True,
    )
    prewarm_page_cache(paths)

    sweeps: dict[str, Any] = {}

    # 1. Single-threaded sequential sweeps (all engines)
    seq_specs: list[tuple[str, list[str], bool]] = [
        (
            "gem-parse-1w",
            [
                bins["gem_py"],
                __file__,
                "--gem-worker",
                "--mode",
                "parse",
                "--label",
                "gem-parse-1w",
                *paths,
            ],
            False,
        ),
        ("gem-core-full-1w", [bins["gem_core"], "--mode", "full", *paths], False),
        ("gem-core-minimal-1w", [bins["gem_core"], "--mode", "minimal", *paths], False),
        ("source2-demo-1w", [bins["source2_demo"], *paths], False),
        ("manta-1w", [bins["manta"], *paths], False),
        (
            "clarity-warm-1w",
            [
                "java",
                "-Xmx8g",
                "-jar",
                bins["clarity_jar"],
                "--label",
                "clarity-warm-1w",
                "--warmup",
                str(len(warmup_paths)),
                *warmup_paths,
                *paths,
            ],
            True,
        ),
        (
            "odota-cli-warm-1w",
            [
                "java",
                "-Xmx8g",
                "-cp",
                bins["odota_cli_cp"],
                "OdotaCli",
                "--label",
                "odota-cli-warm-1w",
                "--warmup",
                str(len(warmup_paths)),
                *warmup_paths,
                *paths,
            ],
            True,
        ),
    ]

    print("==> Running 63-match single-worker sequential corpus sweeps...", flush=True)
    for name, cmd, _has_warmup in seq_specs:
        res = run_timed_subprocess(cmd, timeout_s=3600)
        recs = res["records"]
        if len(recs) != len(paths):
            raise RuntimeError(f"{name} emitted {len(recs)} records, expected {len(paths)}")
        # Sum of per-replay inner wall_s keeps timing boundaries uniform across all
        # sequential sweeps (excluding startup/imports/warmup); proc_wall_s is retained too.
        total_wall = sum(float(r["wall_s"]) for r in recs)
        summary = _summarize_per_replay(recs, total_bytes, total_wall)
        summary["proc_wall_s"] = round(res["proc_wall_s"], 4)
        summary["peak_rss_kib"] = res["peak_rss_kib"]
        summary["user_cpu_s"] = res["user_cpu_s"]
        summary["sys_cpu_s"] = res["sys_cpu_s"]
        summary["per_replay"] = recs
        sweeps[name] = summary
        print(
            f"  [corpus] {name:20s} total={summary['total_wall_s']:.2f}s  "
            f"{summary['mib_per_s']:.1f} MiB/s  {summary['matches_per_min']:.1f} m/min  "
            f"p50={summary['p50_s']:.3f}s p95={summary['p95_s']:.3f}s  "
            f"rss={(res['peak_rss_kib'] or 0) / 1024:.1f} MiB",
            flush=True,
        )

    # 2. Multi-worker gem.parse_many & parse_many_to_parquet
    print(f"==> Running gem multi-worker corpus sweeps ({worker_counts})...", flush=True)
    for w in worker_counts:
        if w <= 1:
            continue
        name = f"gem-parse-many-{w}w"
        res = run_timed_subprocess(
            [
                bins["gem_py"],
                __file__,
                "--gem-worker",
                "--mode",
                "parse_many",
                "--workers",
                str(w),
                "--label",
                name,
                *paths,
            ],
            timeout_s=3600,
        )
        rec = res["records"][0]
        wall_s = float(rec["wall_s"])
        sweeps[name] = {
            "count": len(paths),
            "workers": w,
            "total_bytes": total_bytes,
            "total_wall_s": round(wall_s, 4),
            "proc_wall_s": round(res["proc_wall_s"], 4),
            "mib_per_s": round((total_bytes / 1048576.0) / wall_s, 2),
            "matches_per_min": round(len(paths) / (wall_s / 60.0), 2),
            "peak_rss_kib": res["peak_rss_kib"],
            "user_cpu_s": res["user_cpu_s"],
            "sys_cpu_s": res["sys_cpu_s"],
        }
        print(
            f"  [batch ] {name:20s} total={wall_s:.2f}s  "
            f"{sweeps[name]['mib_per_s']:.1f} MiB/s  {sweeps[name]['matches_per_min']:.1f} m/min  "
            f"rss={(res['peak_rss_kib'] or 0) / 1024:.1f} MiB",
            flush=True,
        )

    # Parquet export across all configured worker counts (representative DS pipeline)
    for pq_workers in worker_counts:
        pq_name = f"gem-parquet-{pq_workers}w"
        res = run_timed_subprocess(
            [
                bins["gem_py"],
                __file__,
                "--gem-worker",
                "--mode",
                "parquet",
                "--workers",
                str(pq_workers),
                "--label",
                pq_name,
                *paths,
            ],
            timeout_s=3600,
        )
        rec = res["records"][0]
        wall_s = float(rec["wall_s"])
        tree_rss_kib = rec.get("tree_peak_rss_kib")
        single_rss_kib = res["peak_rss_kib"]
        # Use aggregate process-tree RSS when multiple worker processes ran, falling
        # back to max(tree, single-process HWM) so short single-process spikes are kept.
        effective_rss_kib = (
            max(v for v in (tree_rss_kib, single_rss_kib) if v is not None)
            if (tree_rss_kib is not None or single_rss_kib is not None)
            else None
        )
        sweeps[pq_name] = {
            "count": len(paths),
            "workers": pq_workers,
            "total_bytes": total_bytes,
            "total_wall_s": round(wall_s, 4),
            "proc_wall_s": round(res["proc_wall_s"], 4),
            "mib_per_s": round((total_bytes / 1048576.0) / wall_s, 2),
            "matches_per_min": round(len(paths) / (wall_s / 60.0), 2),
            "parquet_bytes": rec["parquet_bytes"],
            "peak_rss_kib": effective_rss_kib,
            "tree_peak_rss_kib": tree_rss_kib,
            "proc_max_rss_kib": single_rss_kib,
            "user_cpu_s": res["user_cpu_s"],
            "sys_cpu_s": res["sys_cpu_s"],
        }
        print(
            f"  [batch ] {pq_name:20s} total={wall_s:.2f}s  "
            f"{sweeps[pq_name]['mib_per_s']:.1f} MiB/s  {sweeps[pq_name]['matches_per_min']:.1f} m/min  "
            f"rss={(effective_rss_kib or 0) / 1024:.1f} MiB",
            flush=True,
        )

    # 3. Warm odota/parser HTTP server (1, 4, 8 workers)
    print(f"==> Running odota/parser warm HTTP corpus sweeps ({worker_counts})...", flush=True)
    for w in worker_counts:
        with OdotaHttpServer(Path(bins["odota_jar"]), heap="16g") as srv:
            for wp in warmup_paths:
                srv.parse_one(wp, decode_json=False)
            for decode_json, suffix in [(False, ""), (True, "+json")]:
                name = f"odota-http-{w}w{suffix}"
                t0 = time.monotonic()
                per_replay: list[dict[str, Any]] = []
                with ThreadPoolExecutor(max_workers=w) as pool:
                    futs = [pool.submit(srv.parse_one, p, decode_json=decode_json) for p in paths]
                    for fut in as_completed(futs):
                        r = fut.result()
                        per_replay.append(
                            {
                                "file": r["file"],
                                "wall_s": r["total_wall_s"] if decode_json else r["http_wall_s"],
                                "output_bytes": r["output_bytes"],
                            }
                        )
                total_wall = time.monotonic() - t0
                summary = _summarize_per_replay(per_replay, total_bytes, total_wall)
                summary["workers"] = w
                summary["server_peak_rss_kib"] = srv.peak_rss_kib()
                summary["per_replay"] = per_replay
                sweeps[name] = summary
                print(
                    f"  [http  ] {name:20s} total={summary['total_wall_s']:.2f}s  "
                    f"{summary['mib_per_s']:.1f} MiB/s  {summary['matches_per_min']:.1f} m/min  "
                    f"srv_rss={(summary['server_peak_rss_kib'] or 0) / 1024:.1f} MiB",
                    flush=True,
                )

    return {
        "order_match_ids": [m["match_id"] for m in shuffled],
        "count": len(shuffled),
        "total_bytes": total_bytes,
        "sweeps": sweeps,
    }


def render_summary(
    env_info: dict[str, Any],
    smoke: dict[str, Any] | None,
    micro: dict[str, Any] | None,
    corpus: dict[str, Any] | None,
) -> str:
    lines: list[str] = ["# Cross-Parser Benchmark Summary", ""]
    bm = env_info.get("build_manifest", {})
    lines.append(f"- **Timestamp (UTC):** `{env_info.get('timestamp_utc')}`")
    lines.append(
        f"- **Host:** `{env_info.get('hostname')}` ({env_info.get('cpu_count')} vCPUs, `{env_info.get('platform')}`)"
    )
    if bm:
        lines.append(
            f"- **Versions:** `gem` `{bm.get('gem_commit', '')[:8]}` · "
            f"`source2-demo` `{bm.get('source2_demo_version')}` · "
            f"`manta` `{bm.get('manta_commit', '')[:8]}` · "
            f"`clarity` `{bm.get('clarity_version')}` · "
            f"`odota/parser` `{bm.get('odota_parser_commit', '')[:8]}`"
        )
        lines.append(
            f"- **Toolchains:** `{bm.get('python_version')}` · `{bm.get('rustc_version')}` · "
            f"`{bm.get('go_version')}` · `{bm.get('java_version')}`"
        )
    lines.append("")

    if smoke:
        lines.append("## Smoke Correctness Check")
        lines.append(f"Match `{smoke['match']['match_id']}` combat-log counts:")
        for eng, cnt in smoke["combat_log_counts"].items():
            lines.append(f"- `{eng}`: `{cnt}`")
        lines.append("")

    if micro:
        lines.append("## Micro Benchmark (5 Replays, Medians of Repeated Runs)")
        lines.append("")
        micro_matches = micro["micro_matches"]
        obs = micro["observations"]
        engines_order = list(dict.fromkeys(o["engine"] for o in obs))
        header = (
            "| Engine | "
            + " | ".join(
                f"`{m['match_id']}` ({m['dem_size_bytes'] / 1048576:.0f} MiB)"
                for m in micro_matches
            )
            + " | Peak RSS (MiB) |"
        )
        sep = "|---|" + "---:|" * (len(micro_matches) + 1)
        lines.extend([header, sep])
        for eng in engines_order:
            cells: list[str] = []
            rss_vals: list[float] = []
            for m in micro_matches:
                rows = [o for o in obs if o["engine"] == eng and o["match_id"] == m["match_id"]]
                med = statistics.median(r["wall_s"] for r in rows)
                cells.append(f"{med:.3f} s")
                for r in rows:
                    if r.get("peak_rss_kib"):
                        rss_vals.append(r["peak_rss_kib"] / 1024.0)
            rss_str = f"{max(rss_vals):.1f}" if rss_vals else "—"
            lines.append(f"| `{eng}` | " + " | ".join(cells) + f" | {rss_str} |")
        lines.append("")

    if corpus:
        lines.append(
            f"## Corpus Sweep ({corpus['count']} Matches, {corpus['total_bytes'] / 1024**3:.2f} GiB Total)"
        )
        lines.append("")
        lines.append(
            "| Engine | Total Wall | Throughput | Matches/min | p50 | p95 | Max | Peak RSS (MiB) |"
        )
        lines.append("|---|---:|---:|---:|---:|---:|---:|---:|")
        for name, data in corpus["sweeps"].items():
            rss_kib = data.get("peak_rss_kib") or data.get("server_peak_rss_kib")
            rss_s = f"{rss_kib / 1024.0:.1f}" if rss_kib else "—"
            p50 = f"{data['p50_s']:.3f} s" if "p50_s" in data else "—"
            p95 = f"{data['p95_s']:.3f} s" if "p95_s" in data else "—"
            mx = f"{data['max_s']:.3f} s" if "max_s" in data else "—"
            lines.append(
                f"| `{name}` | {data['total_wall_s']:.2f} s | {data['mib_per_s']:.1f} MiB/s | "
                f"{data['matches_per_min']:.1f} | {p50} | {p95} | {mx} | {rss_s} |"
            )
        lines.append("")

    return "\n".join(lines) + "\n"


def upload_results(out_dir: Path, bucket: str, gem_sha: str) -> str:
    stamp = datetime.now(timezone.utc).strftime("%Y-%m-%d-%H%M")
    dest_uri = f"{bucket.rstrip('/')}/benchmarks/{stamp}-{gem_sha[:8]}/"
    print(f"==> Uploading results to {dest_uri}...", flush=True)
    for f in sorted(out_dir.iterdir()):
        if f.is_file():
            subprocess.run(["gcloud", "storage", "cp", str(f), f"{dest_uri}{f.name}"], check=True)
    print(f"Uploaded results to {dest_uri}", flush=True)
    return dest_uri


def _provenance_matches(
    out_dir: Path,
    env_info: dict[str, Any],
    manifest_bytes: bytes,
) -> bool:
    """Return True only when prior results in out_dir share the exact build and corpus."""
    prev_env_path = out_dir / "env.json"
    prev_manifest_path = out_dir / "staged_manifest.json"
    if not (prev_env_path.exists() and prev_manifest_path.exists()):
        return False
    try:
        prev_env = json.loads(prev_env_path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return False
    prev_build = prev_env.get("build_manifest")
    curr_build = env_info.get("build_manifest")
    if not prev_build or prev_build != curr_build:
        return False
    if prev_env.get("hostname") != env_info.get("hostname") or prev_env.get(
        "platform"
    ) != env_info.get("platform"):
        return False
    prev_hash = hashlib.sha256(prev_manifest_path.read_bytes()).hexdigest()
    curr_hash = hashlib.sha256(manifest_bytes).hexdigest()
    return prev_hash == curr_hash


def main() -> int:
    if len(sys.argv) > 1 and sys.argv[1] == "--gem-worker":
        return _gem_worker_main(sys.argv[2:])

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--work-dir", type=Path, default=Path("/mnt/bench/work"))
    parser.add_argument(
        "--manifest",
        type=Path,
        default=Path("/mnt/bench/replays/staged_manifest.json"),
    )
    parser.add_argument("--out-dir", type=Path, default=Path("/mnt/bench/results"))
    parser.add_argument("--smoke", action="store_true")
    parser.add_argument("--micro", action="store_true")
    parser.add_argument("--corpus", action="store_true")
    parser.add_argument("--repeats", type=int, default=3)
    parser.add_argument(
        "--workers", default="1,4,8", help="Comma-separated worker counts for batch sweeps"
    )
    parser.add_argument(
        "--upload-bucket", default="", help="Optional gs:// bucket to upload results"
    )
    args = parser.parse_args()

    if not (args.smoke or args.micro or args.corpus):
        parser.error("Specify at least one of --smoke, --micro, or --corpus")

    manifest_bytes = args.manifest.read_bytes()
    manifest = json.loads(manifest_bytes.decode("utf-8"))
    matches: list[dict[str, Any]] = manifest["matches"]
    if not matches:
        raise RuntimeError(f"No matches found in {args.manifest}")

    args.out_dir.mkdir(parents=True, exist_ok=True)
    env_info = collect_env_info(args.work_dir)
    reuse_prior = _provenance_matches(args.out_dir, env_info, manifest_bytes)

    smoke_path = args.out_dir / "smoke.json"
    micro_path = args.out_dir / "micro_runs.json"
    corpus_path = args.out_dir / "corpus_runs.json"

    if reuse_prior:
        smoke_res = (
            json.loads(smoke_path.read_text(encoding="utf-8")) if smoke_path.exists() else None
        )
        micro_res = (
            json.loads(micro_path.read_text(encoding="utf-8")) if micro_path.exists() else None
        )
        corpus_res = (
            json.loads(corpus_path.read_text(encoding="utf-8")) if corpus_path.exists() else None
        )
    else:
        for stale in (smoke_path, micro_path, corpus_path):
            if stale.exists():
                print(
                    f"Clearing stale {stale.name} (build or corpus provenance changed)",
                    flush=True,
                )
                stale.unlink()
        smoke_res = None
        micro_res = None
        corpus_res = None

    (args.out_dir / "env.json").write_text(json.dumps(env_info, indent=2) + "\n", encoding="utf-8")
    (args.out_dir / "staged_manifest.json").write_bytes(manifest_bytes)

    if args.smoke:
        smallest = min(matches, key=lambda m: m["dem_size_bytes"])
        smoke_res = run_smoke(args.work_dir, smallest)
        smoke_path.write_text(json.dumps(smoke_res, indent=2) + "\n", encoding="utf-8")

    if args.micro:
        micro_matches = select_micro_replays(matches, count=5)
        micro_ids = {m["match_id"] for m in micro_matches}
        warmup_pool = [m for m in matches if m["match_id"] not in micro_ids]
        warmup_matches = warmup_pool[:3] if len(warmup_pool) >= 3 else matches[:3]
        micro_res = run_micro(args.work_dir, micro_matches, warmup_matches, repeats=args.repeats)
        micro_path.write_text(json.dumps(micro_res, indent=2) + "\n", encoding="utf-8")

    if args.corpus:
        worker_counts = [int(w.strip()) for w in args.workers.split(",") if w.strip()]
        corpus_res = run_corpus(args.work_dir, matches, worker_counts=worker_counts)
        corpus_path.write_text(json.dumps(corpus_res, indent=2) + "\n", encoding="utf-8")

    summary_md = render_summary(env_info, smoke_res, micro_res, corpus_res)
    (args.out_dir / "summary.md").write_text(summary_md, encoding="utf-8")
    print("\n" + summary_md, flush=True)

    if args.upload_bucket:
        gem_sha = env_info.get("build_manifest", {}).get("gem_commit", "unknown")
        upload_results(args.out_dir, args.upload_bucket, gem_sha)

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
