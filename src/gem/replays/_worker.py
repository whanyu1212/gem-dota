"""Subprocess worker entry point for parallel Parquet batch export.

Spawned by :func:`gem.replays.batch.parse_many_to_parquet` via
``python -m gem.replays._worker`` so worker processes never re-import the
caller's ``__main__`` module (safe from ``<stdin>``, notebooks, and scripts
without a ``__main__`` guard) and never ``fork()`` a multithreaded parent.
"""

from __future__ import annotations

import json
import os
import sys
from multiprocessing.connection import Client, Connection
from pathlib import Path
from typing import Any, Protocol


class _IPCConnection(Protocol):
    def send(self, obj: Any) -> None: ...

    def recv(self) -> Any: ...

    def close(self) -> None: ...


_SINGLE_THREAD_ENV_VARS = (
    "OMP_NUM_THREADS",
    "OPENBLAS_NUM_THREADS",
    "MKL_NUM_THREADS",
    "NUMEXPR_NUM_THREADS",
)


def _configure_single_thread_libs() -> None:
    """Prevent BLAS/OpenMP/PyArrow thread oversubscription across worker processes."""
    for name in _SINGLE_THREAD_ENV_VARS:
        os.environ.setdefault(name, "1")


def _configure_pyarrow() -> Any:
    """Cap PyArrow worker threads to 1 when pyarrow is installed and return the module."""
    try:
        import pyarrow as pa
    except ImportError:
        return None
    pa.set_cpu_count(1)
    pa.set_io_thread_count(1)
    return pa


def _open_connection(config: dict[str, Any]) -> _IPCConnection:
    transport = config["transport"]
    if transport == "fd":
        return Connection(int(config["fd"]))
    if transport == "pipe":
        return Client(
            config["address"],
            family="AF_PIPE",
            authkey=bytes.fromhex(config["authkey_hex"]),
        )
    raise ValueError(f"Unknown worker IPC transport: {transport!r}")


def _send_export_error(conn: _IPCConnection, task_id: int, exc: Exception) -> None:
    exc.__traceback__ = None
    exc.__context__ = None
    exc.__cause__ = None
    try:
        conn.send(("export_error", task_id, exc))
    except (BrokenPipeError, ConnectionResetError, EOFError):
        return
    except Exception:  # noqa: BLE001
        try:
            conn.send(("export_error", task_id, RuntimeError(f"{type(exc).__name__}: {exc}")))
        except (BrokenPipeError, ConnectionResetError, EOFError):
            return


def _run_worker(config: dict[str, Any]) -> None:
    _configure_single_thread_libs()
    conn = _open_connection(config)
    try:
        pa = _configure_pyarrow()
        from gem import parse, to_parquet

        out_root = Path(config["output_dir"])
        include = tuple(config["include"])
        raw_tables = config.get("tables")
        tables = tuple(raw_tables) if raw_tables is not None else None
        index = bool(config["index"])

        while True:
            try:
                task = conn.recv()
            except (EOFError, BrokenPipeError, ConnectionResetError, OSError):
                break
            if task is None:
                break

            task_id, raw_path = task
            path = Path(raw_path)
            try:
                match = parse(path)
            except Exception as exc:  # noqa: BLE001
                exc.__traceback__ = None
                exc.__context__ = None
                exc.__cause__ = None
                del exc
                try:
                    conn.send(("parse_error", task_id, None))
                except (BrokenPipeError, ConnectionResetError, EOFError, OSError):
                    break
                continue

            try:
                written = to_parquet(
                    match,
                    out_root / path.stem,
                    include=include,
                    tables=tables,
                    index=index,
                )
            except Exception as exc:  # noqa: BLE001
                del match
                _send_export_error(conn, task_id, exc)
                break

            del match
            if pa is not None:
                pa.default_memory_pool().release_unused()
            try:
                conn.send(("ok", task_id, [str(p) for p in written]))
            except (BrokenPipeError, ConnectionResetError, EOFError, OSError):
                break
    finally:
        conn.close()


def main() -> int:
    """Read bootstrap JSON from stdin and serve Parquet export jobs until shutdown."""
    try:
        raw_config = sys.stdin.read()
        sys.stdin.close()
        if not raw_config.strip():
            return 1
        config = json.loads(raw_config)
        _run_worker(config)
        return 0
    except KeyboardInterrupt:
        return 130


if __name__ == "__main__":
    raise SystemExit(main())
