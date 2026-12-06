"""Bulk replay parsing — process many ``.dem`` files in parallel.

Public functions:

- :func:`parse_many` — parse a list/folder of replays, return
  ``list[ParseResult]``.
- :func:`parse_many_to_parquet` — parse-and-write each replay into its own
  subdirectory under ``output_dir``, one ``.parquet`` file per table.
  Outstanding replays are bounded by the worker count and exported serially.
- :func:`read_parquet_table` — load one table across every replay written by
  :func:`parse_many_to_parquet`.
- :func:`parse_many_to_dataframe` — **deprecated**; holds every parsed match
  and every table in memory at once. Use :func:`parse_many_to_parquet` plus
  :func:`read_parquet_table` instead.

The Python backend uses worker processes. The optional Rust backend uses threads
and releases the GIL during replay ingestion. Both can display a Rich progress bar.
"""

from __future__ import annotations

import os
import warnings
from collections.abc import Iterable, Sequence
from concurrent.futures import (
    FIRST_COMPLETED,
    Future,
    ProcessPoolExecutor,
    ThreadPoolExecutor,
    TimeoutError,
    as_completed,
    wait,
)
from concurrent.futures.process import BrokenProcessPool
from contextlib import contextmanager
from dataclasses import dataclass
from functools import partial
from pathlib import Path
from time import monotonic
from typing import TYPE_CHECKING, Literal

if TYPE_CHECKING:
    from collections.abc import Callable, Iterator
    from concurrent.futures import Executor

    import pandas as pd

    from gem.results.models import ParsedMatch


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


def _parse_one(path: Path, *, backend: Literal["python", "rust"] = "python") -> _ParseOutcome:
    try:
        from gem import parse

        match = parse(path, backend="rust") if backend == "rust" else parse(path)
        return path, match, None
    except Exception as exc:  # noqa: BLE001
        # Process results are pickled without tracebacks. Match that behavior
        # for threads so retained error results release the worker's parse state.
        exc.__traceback__ = None
        exc.__context__ = None
        exc.__cause__ = None
        return path, None, exc


@contextmanager
def _parse_workers(
    workers: int, backend: Literal["python", "rust"]
) -> Iterator[tuple[Executor, Callable[[Path], _ParseOutcome]]]:
    pool: Executor
    worker: Callable[[Path], _ParseOutcome]
    if backend == "rust":
        from gem.results._native_parse import _require_native_parser

        _require_native_parser()
        pool = ThreadPoolExecutor(max_workers=workers)
        worker = partial(_parse_one, backend="rust")
    elif backend == "python":
        pool = ProcessPoolExecutor(max_workers=workers)
        worker = _parse_one
    else:
        raise ValueError(f"unknown replay backend: {backend!r}")

    try:
        yield pool, worker
    except BrokenProcessPool as exc:
        if backend != "python":
            raise
        raise BrokenProcessPool(
            "A replay parsing process exited unexpectedly. With spawn, run from a file "
            "and guard the batch call with if __name__ == '__main__', "
            "or use backend='rust' with the native extension."
        ) from exc
    finally:
        pool.shutdown(wait=True, cancel_futures=True)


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
    backend: Literal["python", "rust"] = "python",
) -> list[ParseResult]:
    """Parse multiple replays in parallel and return a result per replay.

    Args:
        source: Either a directory path (all ``.dem`` files inside) or an
            explicit list of replay paths.
        workers: Number of workers. Defaults to ``os.cpu_count()``,
            capped at the number of replays.
        recursive: When *source* is a directory, scan subdirectories too.
        progress: Show a Rich progress bar while parsing.
        timeout: Batch wait timeout in seconds. Running parses finish before
            shutdown. ``None`` means no limit.
        backend: ``"python"`` uses processes. ``"rust"`` uses threads and requires
            the native extension. Rust workers also work from stdin and scripts
            without a ``__main__`` guard.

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
        with _parse_workers(n_workers, backend) as (pool, worker):
            futures = [pool.submit(worker, path) for path in paths]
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
    backend: Literal["python", "rust"] = "python",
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
        backend: Replay engine (see :func:`parse_many`).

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
        backend=backend,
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
    backend: Literal["python", "rust"] = "python",
) -> list[Path]:
    """Parse multiple replays and write each to its own parquet subdirectory.

    At most one replay per worker is outstanding, including completed matches
    waiting for the parent to export them. Full-match memory scales with this
    limit and the largest in-flight matches, plus one export's DataFrame
    collection and any Python process/IPC buffers. Input and returned path metadata still
    grow with batch size. The output layout is::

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
        timeout: Cooperative batch deadline in seconds, including parsing and
            writing after path collection. Running parses and synchronous writes
            are not interrupted, so shutdown can exceed the deadline. ``None``
            means no limit.
        include: Optional table groups to add (see :func:`gem.parse_to_dataframe`).
        index: Whether to include the DataFrame index in parquet output.
        backend: Replay engine (see :func:`parse_many`).

    Returns:
        List of all parquet file paths written, grouped in completion-driven
        replay order. Replays already ready together have no defined internal order.

    Raises:
        TimeoutError: If the batch deadline expires.
        Exception: Executor or export failures propagate; ordinary parse failures
            are skipped. Previously written and partially written files remain
            after failure or timeout.
    """
    from rich.progress import (
        BarColumn,
        MofNCompleteColumn,
        Progress,
        TextColumn,
        TimeElapsedColumn,
    )

    from gem import to_parquet
    from gem.results.dataframes import _resolve_include

    # Resolve once: a one-shot iterable would otherwise be exhausted by the
    # first export, and an unknown group should fail before any parsing.
    include = tuple(sorted(_resolve_include(include)))

    paths = _collect_paths(source, recursive=recursive)
    deadline = None if timeout is None else monotonic() + timeout
    n_workers = min(workers or os.cpu_count() or 1, len(paths))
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
        pending: set[Future[_ParseOutcome]] = set()
        done: set[Future[_ParseOutcome]] = set()
        sources = iter(paths)

        def submit_next() -> None:
            path = next(sources, None)
            if path is not None:
                remaining()
                pending.add(pool.submit(worker, path))

        try:
            with _parse_workers(n_workers, backend) as (pool, worker):
                for _ in range(n_workers):
                    submit_next()
                while pending:
                    done = wait(pending, timeout=remaining(), return_when=FIRST_COMPLETED)[0]
                    remaining()
                    while done:
                        future = done.pop()
                        pending.remove(future)
                        try:
                            path, match, error = future.result()
                            try:
                                if rich_progress is not None:
                                    rich_progress.advance(task_id)
                                if error is None and match is not None:
                                    remaining()
                                    written.extend(
                                        to_parquet(
                                            match,
                                            out_root / path.stem,
                                            include=include,
                                            index=index,
                                        )
                                    )
                                remaining()
                            finally:
                                del match, error
                        finally:
                            del future
                        # Refill only after exporting and releasing the completed result.
                        submit_next()
        finally:
            done.clear()
            pending.clear()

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
