"""Bulk replay parsing — process many ``.dem`` files in parallel.

Public functions:

- :func:`parse_many` — parse a list/folder of replays, return
  ``list[ParseResult]``.
- :func:`parse_many_to_parquet` — parse-and-write each replay into its own
  subdirectory under ``output_dir``, one ``.parquet`` file per table.
  When multiple workers are used, each worker runs in a dedicated subprocess
  (parsing and exporting in parallel without sharing the Python GIL), while
  keeping at most one replay active per worker.
- :func:`read_parquet_table` — load one table across every replay written by
  :func:`parse_many_to_parquet`.
- :func:`parse_many_to_dataframe` — **deprecated**; holds every parsed match
  and every table in memory at once. Use :func:`parse_many_to_parquet` plus
  :func:`read_parquet_table` instead.

:func:`parse_many` uses worker threads (releasing the GIL during Rust replay
ingestion). :func:`parse_many_to_parquet` uses dedicated worker subprocesses
for multi-worker runs so both Python assembly and Parquet DataFrame export
scale across CPU cores without requiring a ``__main__`` guard. Batch functions
can display a Rich progress bar.
"""

from __future__ import annotations

import json
import os
import secrets
import socket
import subprocess
import sys
import threading
import warnings
from collections import deque
from collections.abc import Callable, Iterable, Sequence
from concurrent.futures import (
    ThreadPoolExecutor,
    TimeoutError,
    as_completed,
)
from contextlib import contextmanager, suppress
from dataclasses import dataclass
from multiprocessing.connection import Client, Connection, Listener, wait as wait_connections
from pathlib import Path
from time import monotonic
from typing import TYPE_CHECKING, Any, Protocol

if TYPE_CHECKING:
    from collections.abc import Iterator

    import pandas as pd

    from gem.results.models import ParsedMatch


_MAX_TASKS_PER_CHILD = 32
_WORKER_STARTUP_TIMEOUT_S = 30.0
_WORKER_SHUTDOWN_GRACE_S = 2.0
_SINGLE_THREAD_ENV_VARS = (
    "OMP_NUM_THREADS",
    "OPENBLAS_NUM_THREADS",
    "MKL_NUM_THREADS",
    "NUMEXPR_NUM_THREADS",
)


# ---------------------------------------------------------------------------
# Result container
# ---------------------------------------------------------------------------


@dataclass
class ParseResult:
    """Outcome of parsing a single replay.

    Args:
        path: Absolute path to the ``.dem`` file.
        match: Populated :class:`~gem.results.models.ParsedMatch`, or ``None`` on failure.
        error: Exception raised during parsing, or ``None`` on success.
    """

    path: Path
    match: ParsedMatch | None
    error: Exception | None

    @property
    def ok(self) -> bool:
        """Return ``True`` when parsing succeeded."""
        return self.error is None

    @property
    def complete(self) -> bool:
        """Return ``True`` when parsing succeeded and read the whole replay.

        A truncated or corrupt replay still parses (``ok`` is ``True``), but its
        match records why it stopped in ``parse_error``.
        """
        return self.match is not None and self.error is None and self.match.parse_error is None


# ---------------------------------------------------------------------------
# Internal helpers
# ---------------------------------------------------------------------------


def _collect_paths(
    source: str | Path | Sequence[str | Path],
    *,
    recursive: bool,
) -> list[Path]:
    """Resolve *source* to a flat list of ``.dem`` paths.

    Args:
        source: A single directory path, or an explicit list of replay paths.
        recursive: When *source* is a directory, whether to scan recursively.

    Returns:
        Sorted list of resolved ``.dem`` :class:`~pathlib.Path` objects.

    Raises:
        ValueError: If *source* is a directory that contains no ``.dem`` files.
    """
    if isinstance(source, (str, Path)):
        root = Path(source)
        if root.is_dir():
            pattern = "**/*.dem" if recursive else "*.dem"
            paths = sorted(root.glob(pattern))
            if not paths:
                raise ValueError(f"No .dem files found in {root}")
            return paths
        # Treat a single file path as a one-element list
        return [root]

    return [Path(p) for p in source]


_ParseOutcome = tuple[Path, "ParsedMatch | None", Exception | None]


def _parse_one(path: Path) -> _ParseOutcome:
    try:
        from gem import parse

        return path, parse(path), None
    except Exception as exc:  # noqa: BLE001
        # Release the worker's parse state before retaining the error.
        exc.__traceback__ = None
        exc.__context__ = None
        exc.__cause__ = None
        return path, None, exc


@contextmanager
def _parse_workers(workers: int) -> Iterator[ThreadPoolExecutor]:
    from gem.results._native_parse import _require_native_parser

    _require_native_parser()
    pool = ThreadPoolExecutor(max_workers=workers)
    try:
        yield pool
    finally:
        pool.shutdown(wait=True, cancel_futures=True)


_ParquetCompletion = tuple[Path, list[Path] | None]


class _ParquetPool(Protocol):
    def submit(self, path: Path) -> None: ...

    def wait_completed(self, timeout: float | None) -> list[_ParquetCompletion]: ...

    def close(self, *, abort: bool) -> None: ...


class _InProcessParquetPool:
    """Single-worker in-process runner avoiding subprocess startup overhead."""

    def __init__(
        self,
        *,
        output_dir: Path,
        include: tuple[str, ...],
        index: bool,
        check_deadline: Callable[[], float | None],
    ) -> None:
        self._output_dir = output_dir
        self._include = include
        self._index = index
        self._check_deadline = check_deadline
        self._pending: Path | None = None

    def submit(self, path: Path) -> None:
        self._pending = path

    def wait_completed(self, timeout: float | None) -> list[_ParquetCompletion]:
        del timeout
        path = self._pending
        if path is None:
            return []
        self._pending = None
        _, match, error = _parse_one(path)
        if error is not None or match is None:
            del match, error
            return [(path, None)]
        try:
            self._check_deadline()
            from gem import to_parquet

            written = to_parquet(
                match,
                self._output_dir / path.stem,
                include=self._include,
                index=self._index,
            )
            return [(path, written)]
        finally:
            del match

    def close(self, *, abort: bool) -> None:
        del abort
        self._pending = None


class _IPCConnection(Protocol):
    def send(self, obj: Any) -> None: ...

    def recv(self) -> Any: ...

    def close(self) -> None: ...


@dataclass(slots=True)
class _WorkerHandle:
    proc: subprocess.Popen[bytes]
    conn: _IPCConnection
    completed: int = 0
    current_task_id: int | None = None
    current_path: Path | None = None

    @property
    def busy(self) -> bool:
        return self.current_task_id is not None


def _worker_env() -> dict[str, str]:
    env = os.environ.copy()
    for name in _SINGLE_THREAD_ENV_VARS:
        env.setdefault(name, "1")
    return env


def _terminate_procs(procs: Sequence[subprocess.Popen[bytes]]) -> None:
    live = [proc for proc in procs if proc.poll() is None]
    for proc in live:
        with suppress(OSError):
            proc.terminate()
    if not live:
        return
    deadline = monotonic() + _WORKER_SHUTDOWN_GRACE_S
    try:
        for proc in live:
            remaining = max(0.0, deadline - monotonic())
            with suppress(subprocess.TimeoutExpired):
                proc.wait(timeout=remaining)
    finally:
        survivors = [proc for proc in live if proc.poll() is None]
        for proc in survivors:
            with suppress(OSError):
                proc.kill()
        for proc in survivors:
            with suppress(subprocess.TimeoutExpired):
                proc.wait(timeout=1.0)


def _write_bootstrap(proc: subprocess.Popen[bytes], payload: dict[str, Any]) -> None:
    assert proc.stdin is not None
    data = json.dumps(payload).encode("utf-8")
    try:
        proc.stdin.write(data)
        proc.stdin.close()
    except OSError as exc:
        with suppress(OSError):
            proc.stdin.close()
        _terminate_procs([proc])
        raise RuntimeError(
            f"Parquet worker failed during bootstrap (exit code {proc.returncode})"
        ) from exc


def _unblock_windows_listener(listener: Listener) -> None:
    if os.name != "nt":
        return
    with suppress(Exception):
        conn = Client(listener.address, family="AF_PIPE")
        conn.close()


class _SubprocessParquetPool:
    """Persistent subprocess worker pool for GIL-free parallel Parquet export."""

    def __init__(
        self,
        max_workers: int,
        *,
        output_dir: Path,
        include: tuple[str, ...],
        index: bool,
        check_deadline: Callable[[], float | None] = lambda: None,
        max_tasks_per_child: int = _MAX_TASKS_PER_CHILD,
    ) -> None:
        self._max_workers = max_workers
        self._output_dir = output_dir
        self._include = include
        self._index = index
        self._check_deadline = check_deadline
        self._max_tasks_per_child = max_tasks_per_child
        self._workers: list[_WorkerHandle] = []
        self._by_conn: dict[_IPCConnection, _WorkerHandle] = {}
        self._next_task_id = 0
        self._closed = False

    def _spawn_worker(self) -> _WorkerHandle:
        env = _worker_env()
        base_config: dict[str, Any] = {
            "output_dir": str(self._output_dir),
            "include": list(self._include),
            "index": self._index,
        }
        conn: _IPCConnection
        if os.name == "nt":
            authkey = secrets.token_bytes(32)
            listener = Listener(family="AF_PIPE", authkey=authkey)
            try:
                proc = subprocess.Popen(
                    [sys.executable, "-m", "gem.replays._worker"],
                    stdin=subprocess.PIPE,
                    env=env,
                )
            except BaseException:
                listener.close()
                raise
            try:
                _write_bootstrap(
                    proc,
                    {
                        **base_config,
                        "transport": "pipe",
                        "address": listener.address,
                        "authkey_hex": authkey.hex(),
                    },
                )
                conn = self._accept_windows(listener, proc, check_deadline=self._check_deadline)
            except BaseException:
                if proc.stdin is not None:
                    with suppress(OSError):
                        proc.stdin.close()
                listener.close()
                _terminate_procs([proc])
                raise
            listener.close()
        else:
            parent_sock, child_sock = socket.socketpair()
            child_fd = child_sock.fileno()
            try:
                proc = subprocess.Popen(
                    [sys.executable, "-m", "gem.replays._worker"],
                    stdin=subprocess.PIPE,
                    pass_fds=(child_fd,),
                    env=env,
                )
            except BaseException:
                parent_sock.close()
                child_sock.close()
                raise
            opened_conn: _IPCConnection | None = None
            try:
                child_sock.close()
                opened_conn = Connection(parent_sock.detach())
                _write_bootstrap(proc, {**base_config, "transport": "fd", "fd": child_fd})
            except BaseException:
                with suppress(OSError):
                    child_sock.close()
                if opened_conn is not None:
                    with suppress(OSError):
                        opened_conn.close()
                else:
                    with suppress(OSError):
                        parent_sock.close()
                if proc.stdin is not None:
                    with suppress(OSError):
                        proc.stdin.close()
                _terminate_procs([proc])
                raise
            conn = opened_conn

        handle = _WorkerHandle(proc=proc, conn=conn)
        self._workers.append(handle)
        self._by_conn[conn] = handle
        return handle

    @staticmethod
    def _accept_windows(
        listener: Listener,
        proc: subprocess.Popen[bytes],
        *,
        check_deadline: Callable[[], float | None] = lambda: None,
    ) -> _IPCConnection:
        accepted: list[_IPCConnection] = []
        errors: list[BaseException] = []
        cancelled = threading.Event()
        done = threading.Event()

        def _accept() -> None:
            try:
                conn: _IPCConnection = listener.accept()
            except BaseException as exc:  # noqa: BLE001
                errors.append(exc)
            else:
                if cancelled.is_set():
                    with suppress(OSError):
                        conn.close()
                else:
                    accepted.append(conn)
            finally:
                done.set()

        threading.Thread(target=_accept, daemon=True).start()
        deadline = monotonic() + _WORKER_STARTUP_TIMEOUT_S
        try:
            while not done.wait(0.05):
                check_deadline()
                if proc.poll() is not None or monotonic() >= deadline:
                    raise RuntimeError(
                        "Parquet worker failed to connect during startup "
                        f"(exit code {proc.returncode})"
                    )
        except BaseException:
            cancelled.set()
            _unblock_windows_listener(listener)
            for late_conn in accepted:
                with suppress(OSError):
                    late_conn.close()
            raise
        if errors:
            raise RuntimeError("Parquet worker IPC handshake failed") from errors[0]
        return accepted[0]

    def _retire_worker(self, worker: _WorkerHandle) -> None:
        self._workers.remove(worker)
        self._by_conn.pop(worker.conn, None)
        try:
            with suppress(OSError):
                worker.conn.send(None)
            with suppress(OSError):
                worker.conn.close()
            with suppress(subprocess.TimeoutExpired):
                worker.proc.wait(timeout=_WORKER_SHUTDOWN_GRACE_S)
        finally:
            with suppress(OSError):
                worker.conn.close()
            if worker.proc.poll() is None:
                _terminate_procs([worker.proc])

    def _acquire_idle_worker(self) -> _WorkerHandle:
        for worker in list(self._workers):
            if worker.busy:
                continue
            if self._max_tasks_per_child > 0 and worker.completed >= self._max_tasks_per_child:
                self._retire_worker(worker)
                continue
            return worker
        if len(self._workers) < self._max_workers:
            return self._spawn_worker()
        raise RuntimeError("No idle Parquet worker available")

    def submit(self, path: Path) -> None:
        worker = self._acquire_idle_worker()
        task_id = self._next_task_id
        self._next_task_id += 1
        try:
            worker.conn.send((task_id, str(path)))
        except (BrokenPipeError, OSError) as exc:
            rc = self._wait_exit_code(worker.proc)
            raise RuntimeError(
                f"Parquet worker exited unexpectedly (exit code {rc}) while submitting {path}"
            ) from exc
        worker.current_task_id = task_id
        worker.current_path = path

    @staticmethod
    def _wait_exit_code(proc: subprocess.Popen[bytes]) -> int | None:
        if proc.poll() is not None:
            return proc.returncode
        try:
            return proc.wait(timeout=0.5)
        except subprocess.TimeoutExpired:
            return proc.poll()

    def wait_completed(self, timeout: float | None) -> list[_ParquetCompletion]:
        busy_conns: list[Any] = [worker.conn for worker in self._workers if worker.busy]
        if not busy_conns:
            return []
        ready = wait_connections(busy_conns, timeout=timeout)
        if not ready:
            return []

        completed: list[_ParquetCompletion] = []
        for conn in ready:
            worker = self._by_conn[conn]  # type: ignore[index]
            expected_id = worker.current_task_id
            path = worker.current_path
            assert path is not None
            try:
                kind, recv_id, payload = worker.conn.recv()
            except (EOFError, OSError) as exc:
                worker.current_task_id = None
                worker.current_path = None
                rc = self._wait_exit_code(worker.proc)
                raise RuntimeError(
                    f"Parquet worker exited unexpectedly (exit code {rc}) while processing {path}"
                ) from exc

            worker.current_task_id = None
            worker.current_path = None
            worker.completed += 1
            if recv_id != expected_id:
                raise RuntimeError(
                    f"Parquet worker protocol mismatch: expected task {expected_id}, got {recv_id}"
                )
            if kind == "ok":
                completed.append((path, [Path(p) for p in payload]))
            elif kind == "parse_error":
                completed.append((path, None))
            elif kind == "export_error":
                raise payload
            else:
                raise RuntimeError(f"Unknown Parquet worker message type: {kind!r}")
        return completed

    def close(self, *, abort: bool) -> None:
        if self._closed:
            return
        self._closed = True
        workers = list(self._workers)
        self._workers.clear()
        self._by_conn.clear()
        if not workers:
            return

        procs = [worker.proc for worker in workers]
        try:
            if not abort:
                for worker in workers:
                    with suppress(OSError):
                        worker.conn.send(None)
            for worker in workers:
                with suppress(OSError):
                    worker.conn.close()

            if abort:
                _terminate_procs(procs)
                return

            deadline = monotonic() + _WORKER_SHUTDOWN_GRACE_S
            for proc in procs:
                remaining = max(0.0, deadline - monotonic())
                with suppress(subprocess.TimeoutExpired):
                    proc.wait(timeout=remaining)
        finally:
            for worker in workers:
                with suppress(OSError):
                    worker.conn.close()
            if any(proc.poll() is None for proc in procs):
                _terminate_procs(procs)


@contextmanager
def _parquet_workers(
    workers: int,
    *,
    output_dir: Path,
    include: tuple[str, ...],
    index: bool,
    check_deadline: Callable[[], float | None],
) -> Iterator[_ParquetPool]:
    from gem.results._native_parse import _require_native_parser

    _require_native_parser()
    if workers <= 0:
        raise ValueError("max_workers must be greater than 0")
    pool: _ParquetPool = (
        _InProcessParquetPool(
            output_dir=output_dir,
            include=include,
            index=index,
            check_deadline=check_deadline,
        )
        if workers == 1
        else _SubprocessParquetPool(
            workers,
            output_dir=output_dir,
            include=include,
            index=index,
            check_deadline=check_deadline,
        )
    )
    abort = False
    try:
        yield pool
    except BaseException:
        abort = True
        raise
    finally:
        pool.close(abort=abort)


# ---------------------------------------------------------------------------
# Public API
# ---------------------------------------------------------------------------


def parse_many(
    source: str | Path | Sequence[str | Path],
    *,
    workers: int | None = None,
    recursive: bool = False,
    progress: bool = True,
    timeout: float | None = None,
) -> list[ParseResult]:
    """Parse multiple replays in parallel and return a result per replay.

    Uses threads, including when called from stdin or a script without a
    ``__main__`` guard.

    Args:
        source: Either a directory path (all ``.dem`` files inside) or an
            explicit list of replay paths.
        workers: Number of workers. Defaults to ``os.cpu_count()``,
            capped at the number of replays.
        recursive: When *source* is a directory, scan subdirectories too.
        progress: Show a Rich progress bar while parsing.
        timeout: Batch wait timeout in seconds. Running parses finish before
            shutdown. ``None`` means no limit.

    Returns:
        List of :class:`ParseResult` in completion order.  Failed replays have
        ``result.ok == False`` and carry the exception in ``result.error``.
    """
    paths = _collect_paths(source, recursive=recursive)
    n_workers = min(workers or os.cpu_count() or 1, len(paths))

    results: list[ParseResult] = []

    from rich.progress import (
        BarColumn,
        MofNCompleteColumn,
        Progress,
        TextColumn,
        TimeElapsedColumn,
    )

    rich_progress: Progress | None = (
        Progress(
            TextColumn("[progress.description]{task.description}"),
            BarColumn(),
            MofNCompleteColumn(),
            TimeElapsedColumn(),
        )
        if progress
        else None
    )

    def _execute() -> None:
        with _parse_workers(n_workers) as pool:
            futures = [pool.submit(_parse_one, path) for path in paths]
            for future in as_completed(futures, timeout=timeout):
                path, match, error = future.result()
                results.append(ParseResult(path=path, match=match, error=error))
                if rich_progress is not None:
                    rich_progress.advance(task_id)

    if rich_progress is not None:
        with rich_progress:
            task_id = rich_progress.add_task(
                f"[cyan]Parsing {len(paths)} replay(s)…[/cyan]", total=len(paths)
            )
            _execute()
    else:
        _execute()

    return results


def parse_many_to_dataframe(
    source: str | Path | Sequence[str | Path],
    *,
    workers: int | None = None,
    recursive: bool = False,
    progress: bool = True,
    timeout: float | None = None,
) -> dict[str, pd.DataFrame]:
    """Parse multiple replays and concatenate results into per-table DataFrames.

    .. deprecated:: 0.10.0
        Every parsed match and every table is held in memory until the batch
        finishes, and failed replays are dropped without a report. Use
        :func:`parse_many_to_parquet` and :func:`read_parquet_table` instead.

    Each DataFrame gets a ``match_path`` column added so rows can be traced
    back to their source replay.

    Args:
        source: Directory path or explicit list of replay paths.
        workers: Number of workers (default: ``os.cpu_count()``).
        recursive: Scan subdirectories when *source* is a directory.
        progress: Show a Rich progress bar while parsing.
        timeout: Batch wait timeout in seconds (see :func:`parse_many`).

    Returns:
        ``dict[str, DataFrame]`` with the same keys as
        :func:`~gem.parse_to_dataframe`, containing rows from all successful
        replays concatenated together.
    """
    warnings.warn(
        "parse_many_to_dataframe is deprecated and will be removed in a future release; "
        "use parse_many_to_parquet(...) and read_parquet_table(...) instead.",
        DeprecationWarning,
        stacklevel=2,
    )
    import pandas as pd

    from gem.results.dataframes import build_dataframes

    results = parse_many(
        source,
        workers=workers,
        recursive=recursive,
        progress=progress,
        timeout=timeout,
    )

    per_table: dict[str, list[pd.DataFrame]] = {}
    for result in results:
        if not result.ok or result.match is None:
            continue
        dfs = build_dataframes(result.match)
        for key, df in dfs.items():
            df = df.copy()
            df.insert(0, "match_path", str(result.path))
            per_table.setdefault(key, []).append(df)

    return {key: pd.concat(frames, ignore_index=True) for key, frames in per_table.items()}


def parse_many_to_parquet(
    source: str | Path | Sequence[str | Path],
    output_dir: str | Path,
    *,
    workers: int | None = None,
    recursive: bool = False,
    progress: bool = True,
    timeout: float | None = None,
    include: Iterable[str] = (),
    index: bool = False,
) -> list[Path]:
    """Parse multiple replays and write each to its own parquet subdirectory.

    When more than one worker is used, each worker runs in a dedicated
    subprocess (``python -m gem.replays._worker``) that parses the replay and
    exports its Parquet tables locally, avoiding Python GIL contention during
    match assembly and DataFrame construction without requiring a ``__main__``
    guard. Single-worker runs execute in-process with no spawn overhead.

    At most one replay per worker is active at a time, so aggregate memory
    scales with the worker count rather than batch size. Duplicate replay stems
    are scheduled serially so two workers never write into the same output
    subdirectory concurrently. Input and returned path metadata still grow with
    batch size. The output layout is::

        output_dir/
          <replay_stem>/
            players.parquet
            combat_log.parquet
            ...

    Args:
        source: Directory path or explicit list of replay paths.
        output_dir: Root directory to write parquet subdirectories into.
        workers: Number of workers (default: ``os.cpu_count()``).
        recursive: Scan subdirectories when *source* is a directory.
        progress: Show a Rich progress bar while parsing.
        timeout: Batch deadline in seconds, including parsing and writing after
            path collection. On timeout or interruption, active worker
            subprocesses are terminated after closing IPC channels; in-process
            single-worker calls finish the current synchronous step first.
            ``None`` means no limit.
        include: Optional table groups to add (see :func:`gem.parse_to_dataframe`).
        index: Whether to include the DataFrame index in parquet output.

    Returns:
        List of all parquet file paths written, grouped in completion-driven
        replay order. Replays already ready together have no defined internal order.

    Raises:
        TimeoutError: If the batch deadline expires.
        Exception: Executor, worker-crash, or export failures propagate;
            ordinary parse failures are skipped. Previously written and
            partially written files remain after failure or timeout.
    """
    from rich.progress import (
        BarColumn,
        MofNCompleteColumn,
        Progress,
        TextColumn,
        TimeElapsedColumn,
    )

    from gem.results.dataframes import _resolve_include

    # Resolve once: a one-shot iterable would otherwise be exhausted by the
    # first export, and an unknown group should fail before any parsing.
    include = tuple(sorted(_resolve_include(include)))

    paths = _collect_paths(source, recursive=recursive)
    deadline = None if timeout is None else monotonic() + timeout
    if workers is not None and workers <= 0:
        raise ValueError("max_workers must be greater than 0")
    n_workers = min(workers if workers is not None else (os.cpu_count() or 1), len(paths))
    out_root = Path(output_dir)
    written: list[Path] = []
    rich_progress = (
        Progress(
            TextColumn("[progress.description]{task.description}"),
            BarColumn(),
            MofNCompleteColumn(),
            TimeElapsedColumn(),
        )
        if progress
        else None
    )

    def remaining() -> float | None:
        if deadline is None:
            return None
        seconds = deadline - monotonic()
        if seconds <= 0:
            raise TimeoutError("Batch Parquet export timed out")
        return seconds

    def execute() -> None:
        ready_paths: deque[Path] = deque(paths)
        deferred_by_stem: dict[str, deque[Path]] = {}
        active_stems: set[str] = set()
        in_flight = 0

        def _stem_key(path: Path) -> str:
            # Case-fold so stems differing only by case serialize on
            # case-insensitive volumes (macOS, Windows, SMB/exFAT mounts).
            return path.stem.casefold()

        def dispatch_available(pool: _ParquetPool) -> None:
            nonlocal in_flight
            while in_flight < n_workers and ready_paths:
                path = ready_paths.popleft()
                key = _stem_key(path)
                if key in active_stems:
                    deferred_by_stem.setdefault(key, deque()).append(path)
                    continue
                remaining()
                pool.submit(path)
                active_stems.add(key)
                in_flight += 1

        with _parquet_workers(
            n_workers,
            output_dir=out_root,
            include=include,
            index=index,
            check_deadline=remaining,
        ) as pool:
            dispatch_available(pool)
            while in_flight > 0:
                completed = pool.wait_completed(timeout=remaining())
                remaining()
                for path, written_paths in completed:
                    in_flight -= 1
                    key = _stem_key(path)
                    active_stems.remove(key)
                    queued = deferred_by_stem.get(key)
                    if queued:
                        ready_paths.appendleft(queued.popleft())
                        if not queued:
                            del deferred_by_stem[key]
                    if rich_progress is not None:
                        rich_progress.advance(task_id)
                    if written_paths is not None:
                        written.extend(written_paths)
                dispatch_available(pool)

    if rich_progress is not None:
        with rich_progress:
            task_id = rich_progress.add_task(
                f"[cyan]Parsing {len(paths)} replay(s)…[/cyan]", total=len(paths)
            )
            execute()
    else:
        execute()
    return written


def read_parquet_table(output_dir: str | Path, table: str) -> pd.DataFrame:
    """Load one table across every replay written by :func:`parse_many_to_parquet`.

    Reads ``<output_dir>/*/<table>.parquet`` and concatenates the files, so
    memory scales with the one requested table rather than with every table of
    every match.

    Args:
        output_dir: Root directory previously passed to
            :func:`parse_many_to_parquet`.
        table: Table name, e.g. ``"combat_log"`` or ``"player_summary"``.

    Returns:
        Concatenated DataFrame with a leading ``replay`` column holding each
        file's per-replay directory name (``match_id`` can be ``0`` when a
        replay carries no match ID, so it is not a unique key on its own).

    Raises:
        FileNotFoundError: If no ``<table>.parquet`` file exists under
            ``output_dir``.
        ImportError: If no parquet engine (``pyarrow``/``fastparquet``) is installed.
    """
    import pandas as pd

    files = sorted(Path(output_dir).glob(f"*/{table}.parquet"))
    if not files:
        raise FileNotFoundError(f"No '{table}.parquet' files found under {output_dir}")

    frames = []
    for file_path in files:
        try:
            df = pd.read_parquet(file_path)
        except ImportError as exc:
            raise ImportError(
                "Parquet import requires an optional engine. Install 'pyarrow' or 'fastparquet'."
            ) from exc
        df.insert(0, "replay", file_path.parent.name)
        frames.append(df)
    return pd.concat(frames, ignore_index=True)
