"""Scheduling, deadline, duplicate-stem, and roundtrip tests for batch Parquet export."""

from __future__ import annotations

import shutil
from collections.abc import Callable
from concurrent.futures import TimeoutError
from contextlib import contextmanager
from pathlib import Path

import pandas as pd
import pytest

import gem
from gem.replays import batch
from gem.results.models import ParsedMatch


class ControlledParquetPool:
    def __init__(
        self,
        max_workers: int,
        *,
        output_dir: Path,
        include: tuple[str, ...],
        index: bool,
        check_deadline: Callable[[], float | None],
    ) -> None:
        self.max_workers = max_workers
        self.output_dir = output_dir
        self.include = include
        self.index = index
        self.check_deadline = check_deadline
        self.active: list[Path] = []
        self.submitted: list[Path] = []
        self.closed = False
        self.aborted: bool | None = None
        self.on_submit: Callable[[Path], None] = lambda path: None
        self.on_wait: Callable[
            [ControlledParquetPool, float | None], list[batch._ParquetCompletion]
        ] = self._default_wait

    def _default_wait(
        self, pool: ControlledParquetPool, timeout: float | None
    ) -> list[batch._ParquetCompletion]:
        del pool, timeout
        path = self.active.pop(0)
        return [(path, [self.output_dir / path.stem / "match.parquet"])]

    def submit(self, path: Path) -> None:
        self.on_submit(path)
        assert len(self.active) < self.max_workers
        self.active.append(path)
        self.submitted.append(path)

    def wait_completed(self, timeout: float | None) -> list[batch._ParquetCompletion]:
        return self.on_wait(self, timeout)

    def close(self, *, abort: bool) -> None:
        self.closed = True
        self.aborted = abort
        self.active.clear()


@pytest.fixture
def scheduler(monkeypatch: pytest.MonkeyPatch) -> list[ControlledParquetPool]:
    pools: list[ControlledParquetPool] = []

    @contextmanager
    def create(
        workers: int,
        *,
        output_dir: Path,
        include: tuple[str, ...],
        tables: tuple[str, ...] | None = None,
        index: bool,
        check_deadline: Callable[[], float | None],
    ):
        del tables
        if workers <= 0:
            raise ValueError("max_workers must be greater than 0")
        pool = ControlledParquetPool(
            workers,
            output_dir=output_dir,
            include=include,
            index=index,
            check_deadline=check_deadline,
        )
        pools.append(pool)
        abort = False
        try:
            yield pool
        except BaseException:
            abort = True
            raise
        finally:
            pool.close(abort=abort)

    monkeypatch.setattr(batch, "_parquet_workers", create)
    return pools


def test_bounded_window_and_completion_order(
    tmp_path: Path, scheduler: list[ControlledParquetPool]
):
    paths = [Path(f"{i}.dem") for i in range(7)]
    completed_order: list[int] = []

    def wait(pool: ControlledParquetPool, timeout: float | None) -> list[batch._ParquetCompletion]:
        del timeout
        assert len(pool.active) <= 2
        assert pool.index is True
        # Complete the latest submission first to verify completion-order output.
        path = pool.active.pop()
        completed_order.append(int(path.stem))
        return [(path, [pool.output_dir / path.stem / "match.parquet"])]

    def attach_wait(path: Path) -> None:
        del path
        scheduler[0].on_wait = wait

    # Attach wait handler once the pool is created on first submit.
    original_factory = batch._parquet_workers

    @contextmanager
    def hooked(*args, **kwargs):
        with original_factory(*args, **kwargs) as pool:
            pool.on_submit = attach_wait
            pool.on_wait = wait
            yield pool

    with pytest.MonkeyPatch.context() as mp:
        mp.setattr(batch, "_parquet_workers", hooked)
        written = gem.parse_many_to_parquet(paths, tmp_path, workers=2, progress=False, index=True)

    assert completed_order[0] == 1
    assert sorted(completed_order) == list(range(7))
    assert written == [tmp_path / str(i) / "match.parquet" for i in completed_order]
    assert scheduler[0].closed
    assert scheduler[0].aborted is False


@pytest.mark.parametrize("failure", ["parse", "worker_crash", "export", "submit", "interrupt"])
def test_failures_and_cleanup(tmp_path: Path, scheduler: list[ControlledParquetPool], failure: str):
    paths = [Path(f"{i}.dem") for i in range(5)]
    exported: list[int] = []
    marker = tmp_path / "partial.parquet"

    def wait(pool: ControlledParquetPool, timeout: float | None) -> list[batch._ParquetCompletion]:
        del timeout
        path = pool.active.pop(0)
        if failure == "worker_crash":
            raise RuntimeError("Parquet worker exited unexpectedly")
        if failure == "parse" and path.stem == "0":
            return [(path, None)]
        marker.write_text("partial")
        exported.append(int(path.stem))
        if failure == "export":
            raise OSError("disk failure")
        if failure == "interrupt":
            raise KeyboardInterrupt()
        if failure == "submit":

            def fail_submit(_path: Path) -> None:
                raise RuntimeError("submission")

            pool.on_submit = fail_submit
        return [(path, [pool.output_dir / path.stem / "match.parquet"])]

    original_factory = batch._parquet_workers

    @contextmanager
    def hooked(*args, **kwargs):
        with original_factory(*args, **kwargs) as pool:
            pool.on_wait = wait
            yield pool

    with pytest.MonkeyPatch.context() as mp:
        mp.setattr(batch, "_parquet_workers", hooked)
        if failure == "parse":
            written = gem.parse_many_to_parquet(paths, tmp_path, workers=2, progress=False)
            assert exported == [1, 2, 3, 4]
            assert len(written) == 4
            assert scheduler[0].aborted is False
        else:
            expected = {
                "worker_crash": RuntimeError,
                "export": OSError,
                "submit": RuntimeError,
                "interrupt": KeyboardInterrupt,
            }[failure]
            with pytest.raises(expected):
                gem.parse_many_to_parquet(paths, tmp_path, workers=2, progress=False)
            assert len(scheduler[0].submitted) == 2
            assert marker.exists() == (failure != "worker_crash")
            assert scheduler[0].aborted is True
    assert scheduler[0].closed
    assert not scheduler[0].active


@pytest.mark.parametrize("where", ["initial", "wait", "after_wait"])
def test_cooperative_deadline_multiprocess_pool(
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
    scheduler: list[ControlledParquetPool],
    where: str,
):
    clock = [0.0]
    budget = 0.5
    monkeypatch.setattr(batch, "monotonic", lambda: clock[0])
    paths = [Path(f"{i}.dem") for i in range(4)]

    def wait(pool: ControlledParquetPool, timeout: float | None) -> list[batch._ParquetCompletion]:
        assert timeout == budget
        clock[0] = budget + 0.1
        if where == "wait":
            return []
        path = pool.active.pop(0)
        return [(path, [pool.output_dir / path.stem / "match.parquet"])]

    original_factory = batch._parquet_workers

    @contextmanager
    def hooked(*args, **kwargs):
        with original_factory(*args, **kwargs) as pool:
            pool.on_wait = wait
            yield pool

    monkeypatch.setattr(batch, "_parquet_workers", hooked)
    with pytest.raises(TimeoutError, match="Batch Parquet export timed out"):
        gem.parse_many_to_parquet(
            paths,
            tmp_path,
            workers=2,
            progress=False,
            timeout=0 if where == "initial" else budget,
        )
    assert len(scheduler[0].submitted) == (0 if where == "initial" else 2)
    assert scheduler[0].closed
    assert scheduler[0].aborted is True


@pytest.mark.parametrize("where", ["before_write", "after_write"])
def test_cooperative_deadline_in_process_worker(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path, where: str
):
    clock = [0.0]
    budget = 0.5
    monkeypatch.setattr(batch, "monotonic", lambda: clock[0])
    marker = tmp_path / "written.parquet"

    def fake_parse(_path: Path) -> ParsedMatch:
        if where == "before_write":
            clock[0] = budget + 0.1
        return ParsedMatch(match_id=1)

    def fake_to_parquet(_match, _output, *, include, tables=None, index):
        del include, tables, index
        marker.write_text("complete")
        clock[0] = budget + 0.1
        return [marker]

    monkeypatch.setattr(gem, "parse", fake_parse)
    monkeypatch.setattr(gem, "to_parquet", fake_to_parquet)

    with pytest.raises(TimeoutError, match="Batch Parquet export timed out"):
        gem.parse_many_to_parquet(
            [Path("0.dem")], tmp_path, workers=1, progress=False, timeout=budget
        )
    assert marker.exists() == (where == "after_write")


@pytest.mark.parametrize("progress", [False, True])
def test_progress_and_parse_failure(
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
    scheduler: list[ControlledParquetPool],
    progress: bool,
):
    events: list[str] = []

    class Progress:
        def __init__(self, *args):
            pass

        def __enter__(self):
            events.append("enter")
            return self

        def __exit__(self, *args):
            events.append("exit")

        def add_task(self, description, *, total):
            del description
            assert total == 2
            return 7

        def advance(self, task_id):
            assert task_id == 7
            events.append("advance")

    def wait(pool: ControlledParquetPool, timeout: float | None) -> list[batch._ParquetCompletion]:
        del timeout
        path = pool.active.pop(0)
        return [(path, None)]

    original_factory = batch._parquet_workers

    @contextmanager
    def hooked(*args, **kwargs):
        with original_factory(*args, **kwargs) as pool:
            pool.on_wait = wait
            yield pool

    monkeypatch.setattr("rich.progress.Progress", Progress)
    monkeypatch.setattr(batch, "_parquet_workers", hooked)
    assert (
        gem.parse_many_to_parquet(["0.dem", "1.dem"], tmp_path, workers=8, progress=progress) == []
    )
    assert scheduler[0].max_workers == 2
    assert events == (["enter", "advance", "advance", "exit"] if progress else [])


def test_empty_input_keeps_executor_validation(tmp_path: Path):
    with pytest.raises(ValueError, match="max_workers must be greater than 0"):
        gem.parse_many_to_parquet([], tmp_path, progress=False)


@pytest.mark.parametrize(
    ("first", "second", "other"),
    [
        (Path("a/0.dem"), Path("b/0.dem"), Path("c/1.dem")),
        (Path("a/Match.dem"), Path("b/match.dem"), Path("c/other.dem")),
    ],
)
def test_duplicate_stems_never_run_concurrently(
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
    scheduler: list[ControlledParquetPool],
    first: Path,
    second: Path,
    other: Path,
):
    paths = [first, second, other]
    seen_active_snapshots: list[list[Path]] = []
    completed_paths: list[Path] = []

    def wait(pool: ControlledParquetPool, timeout: float | None) -> list[batch._ParquetCompletion]:
        del timeout
        stems = [p.stem.casefold() for p in pool.active]
        assert len(stems) == len(set(stems)), f"concurrent duplicate stems: {pool.active}"
        seen_active_snapshots.append(list(pool.active))
        path = pool.active.pop(0)
        completed_paths.append(path)
        return [(path, [pool.output_dir / path.stem / "one.parquet"])]

    original_factory = batch._parquet_workers

    @contextmanager
    def hooked(*args, **kwargs):
        with original_factory(*args, **kwargs) as pool:
            pool.on_wait = wait
            yield pool

    monkeypatch.setattr(batch, "_parquet_workers", hooked)
    written = gem.parse_many_to_parquet(paths, tmp_path, workers=2, progress=False)
    # Distinct stem runs concurrently with first while duplicate/case-variant waits.
    assert seen_active_snapshots[0] == [first, other]
    assert completed_paths.index(first) < completed_paths.index(second)
    assert len(written) == 3


@pytest.mark.parametrize("index", [False, True])
def test_subprocess_parquet_roundtrip(tmp_path: Path, index: bool):
    pytest.importorskip("pyarrow")
    replay = Path(__file__).parent / "fixtures/ti14_finals_g3_xg_vs_falcons_truncated.dem"
    source = tmp_path / "inputs"
    source.mkdir()
    (source / "nested").mkdir()
    for path in [source / "first.dem", source / "nested/second.dem"]:
        shutil.copyfile(replay, path)
    expected = gem.to_parquet(gem.parse(replay), tmp_path / "expected", index=index)
    written = gem.parse_many_to_parquet(
        source, tmp_path / "actual", workers=2, recursive=True, progress=False, index=index
    )
    assert {p.parent.name for p in written} == {"first", "second"}
    assert len(written) == 2 * len(expected)
    for p in written:
        pd.testing.assert_frame_equal(
            pd.read_parquet(p), pd.read_parquet(tmp_path / "expected" / p.name)
        )


def test_worker_module_handles_parse_error_and_unpicklable_export_error(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
):
    import socket
    from multiprocessing.connection import Connection

    from gem.replays import _worker

    with pytest.raises(ValueError, match="Unknown worker IPC transport"):
        _worker._open_connection({"transport": "bogus"})

    class _UnpicklableError(Exception):
        def __reduce__(self):
            raise TypeError("cannot pickle")

    def fake_parse(path: Path) -> ParsedMatch:
        if path.name == "bad.dem":
            raise ValueError("corrupt")
        return ParsedMatch(match_id=7)

    def fake_to_parquet(match, output_dir, *, include, tables=None, index):
        del match, include, tables, index
        if Path(output_dir).name == "boom":
            raise _UnpicklableError("disk broke")
        return [Path(output_dir) / "match.parquet"]

    monkeypatch.setattr(gem, "parse", fake_parse)
    monkeypatch.setattr(gem, "to_parquet", fake_to_parquet)

    parent_sock, child_sock = socket.socketpair()
    parent_conn = Connection(parent_sock.detach())
    child_fd = child_sock.detach()
    try:
        parent_conn.send((0, str(tmp_path / "bad.dem")))
        parent_conn.send((1, str(tmp_path / "ok.dem")))
        parent_conn.send((2, str(tmp_path / "boom.dem")))

        _worker._run_worker(
            {
                "transport": "fd",
                "fd": child_fd,
                "output_dir": str(tmp_path / "out"),
                "include": [],
                "index": False,
            }
        )

        assert parent_conn.recv() == ("parse_error", 0, None)
        assert parent_conn.recv() == ("ok", 1, [str(tmp_path / "out" / "ok" / "match.parquet")])
        kind, task_id, exc = parent_conn.recv()
        assert (kind, task_id) == ("export_error", 2)
        assert isinstance(exc, RuntimeError)
        assert "_UnpicklableError: disk broke" in str(exc)
    finally:
        parent_conn.close()


def test_windows_accept_handshake_paths():
    import threading
    from types import SimpleNamespace

    from gem.replays.batch import _SubprocessParquetPool

    sentinel = object()
    ok_listener = SimpleNamespace(accept=lambda: sentinel)
    alive_proc = SimpleNamespace(poll=lambda: None, returncode=None)
    assert _SubprocessParquetPool._accept_windows(ok_listener, alive_proc) is sentinel

    gate = threading.Event()
    late_closed = threading.Event()
    late_conn = SimpleNamespace(close=late_closed.set)

    def _delayed_accept():
        gate.wait(5.0)
        return late_conn

    blocking_listener = SimpleNamespace(accept=_delayed_accept)
    dead_proc = SimpleNamespace(poll=lambda: 1, returncode=1)
    try:
        with pytest.raises(RuntimeError, match="failed to connect during startup"):
            _SubprocessParquetPool._accept_windows(blocking_listener, dead_proc)
    finally:
        gate.set()
    assert late_closed.wait(2.0)

    deadline_gate = threading.Event()
    deadline_closed = threading.Event()
    deadline_conn = SimpleNamespace(close=deadline_closed.set)

    def _deadline_accept():
        deadline_gate.wait(5.0)
        return deadline_conn

    deadline_listener = SimpleNamespace(accept=_deadline_accept)
    try:
        with pytest.raises(TimeoutError, match="Batch Parquet export timed out"):
            _SubprocessParquetPool._accept_windows(
                deadline_listener,
                alive_proc,
                check_deadline=lambda: (_ for _ in ()).throw(
                    TimeoutError("Batch Parquet export timed out")
                ),
            )
    finally:
        deadline_gate.set()
    assert deadline_closed.wait(2.0)

    failing_listener = SimpleNamespace(accept=lambda: (_ for _ in ()).throw(OSError("pipe err")))
    with pytest.raises(RuntimeError, match="IPC handshake failed"):
        _SubprocessParquetPool._accept_windows(failing_listener, alive_proc)


def test_wait_completed_accepts_non_connection_pipe_object(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
):
    from types import SimpleNamespace

    from gem.replays.batch import _SubprocessParquetPool, _WorkerHandle

    class _FakePipeConnection:
        def __init__(self) -> None:
            self.closed = False

        def send(self, obj) -> None:
            del obj

        def recv(self):
            return ("ok", 0, [str(tmp_path / "0" / "match.parquet")])

        def close(self) -> None:
            self.closed = True

    fake_conn = _FakePipeConnection()
    fake_proc = SimpleNamespace(poll=lambda: 0, returncode=0)
    pool = _SubprocessParquetPool(2, output_dir=tmp_path, include=(), index=False)
    handle = _WorkerHandle(
        proc=fake_proc,  # type: ignore[arg-type]
        conn=fake_conn,
        current_task_id=0,
        current_path=Path("0.dem"),
    )
    pool._workers.append(handle)
    pool._by_conn[fake_conn] = handle
    monkeypatch.setattr(batch, "wait_connections", lambda conns, timeout=None: list(conns))

    completed = pool.wait_completed(timeout=1.0)
    assert completed == [(Path("0.dem"), [tmp_path / "0" / "match.parquet"])]
    assert not handle.busy


def test_interrupt_during_spawn_retire_and_close_cleans_up_workers(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
):
    from gem.replays.batch import _SubprocessParquetPool, _WorkerHandle

    class _FakeStdin:
        def __init__(self) -> None:
            self.closed = False

        def close(self) -> None:
            self.closed = True

    class _FakeProc:
        def __init__(self, *, interrupt_on_wait: bool = False) -> None:
            self.stdin = _FakeStdin()
            self.terminated = False
            self.killed = False
            self.returncode: int | None = None
            self._interrupt_on_wait = interrupt_on_wait

        def poll(self) -> int | None:
            return self.returncode

        def terminate(self) -> None:
            self.terminated = True

        def kill(self) -> None:
            self.killed = True
            self.returncode = -9

        def wait(self, timeout: float | None = None) -> int:
            del timeout
            if self._interrupt_on_wait:
                self._interrupt_on_wait = False
                raise KeyboardInterrupt("interrupted while waiting")
            if self.terminated and self.returncode is None:
                self.returncode = -15
            return self.returncode if self.returncode is not None else 0

    class _FakeConn:
        def __init__(self, *, interrupt_on_send: bool = False) -> None:
            self.closed = False
            self._interrupt_on_send = interrupt_on_send

        def send(self, obj) -> None:
            del obj
            if self._interrupt_on_send:
                raise KeyboardInterrupt("interrupted while sending")

        def recv(self):
            raise EOFError

        def close(self) -> None:
            self.closed = True

    # 1. KeyboardInterrupt during POSIX _spawn_worker bootstrap terminates proc and closes stdin.
    spawned = _FakeProc()
    monkeypatch.setattr(batch.os, "name", "posix")
    monkeypatch.setattr(batch.subprocess, "Popen", lambda *a, **kw: spawned)
    monkeypatch.setattr(
        batch,
        "_write_bootstrap",
        lambda *_a, **_kw: (_ for _ in ()).throw(KeyboardInterrupt("bootstrap interrupt")),
    )
    pool = _SubprocessParquetPool(2, output_dir=tmp_path, include=(), index=False)
    with pytest.raises(KeyboardInterrupt, match="bootstrap interrupt"):
        pool._spawn_worker()
    assert spawned.stdin.closed
    assert spawned.terminated
    assert not pool._workers

    # 2. KeyboardInterrupt during _retire_worker closes conn and terminates worker.
    retire_proc = _FakeProc()
    retire_conn = _FakeConn(interrupt_on_send=True)
    retire_handle = _WorkerHandle(proc=retire_proc, conn=retire_conn)  # type: ignore[arg-type]
    pool._workers.append(retire_handle)
    pool._by_conn[retire_conn] = retire_handle
    with pytest.raises(KeyboardInterrupt, match="interrupted while sending"):
        pool._retire_worker(retire_handle)
    assert retire_conn.closed
    assert retire_proc.terminated

    # 3. KeyboardInterrupt during graceful close(abort=False) terminates remaining workers.
    close_proc = _FakeProc(interrupt_on_wait=True)
    close_conn = _FakeConn()
    close_handle = _WorkerHandle(proc=close_proc, conn=close_conn)  # type: ignore[arg-type]
    pool2 = _SubprocessParquetPool(2, output_dir=tmp_path, include=(), index=False)
    pool2._workers.append(close_handle)
    pool2._by_conn[close_conn] = close_handle
    with pytest.raises(KeyboardInterrupt, match="interrupted while waiting"):
        pool2.close(abort=False)
    assert close_conn.closed
    assert close_proc.terminated


def test_worker_exits_cleanly_on_broken_pipe(monkeypatch: pytest.MonkeyPatch, tmp_path: Path):
    from gem.replays import _worker

    class _AbortedConn:
        def __init__(self) -> None:
            self.closed = False
            self._reads = 0

        def recv(self):
            self._reads += 1
            if self._reads == 1:
                return (0, str(tmp_path / "ok.dem"))
            raise EOFError

        def send(self, obj) -> None:
            del obj
            raise BrokenPipeError("parent closed pipe")

        def close(self) -> None:
            self.closed = True

    conn = _AbortedConn()
    monkeypatch.setattr(_worker, "_open_connection", lambda _cfg: conn)
    monkeypatch.setattr(gem, "parse", lambda _p: ParsedMatch(match_id=1))
    monkeypatch.setattr(
        gem,
        "to_parquet",
        lambda _m, out, *, include, index: [Path(out) / "match.parquet"],
    )

    _worker._run_worker(
        {
            "transport": "fd",
            "fd": 0,
            "output_dir": str(tmp_path / "out"),
            "include": [],
            "index": False,
        }
    )
    assert conn.closed
