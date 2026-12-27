"""Controller and worker boundaries for scripts/validate_state_corpus.py."""

from __future__ import annotations

import hashlib
import json
import signal
import subprocess
import sys
import tarfile
from pathlib import Path

import pytest

from scripts import _state_gce as gce, validate_state_corpus as cli


@pytest.fixture
def arguments(monkeypatch):
    args = ["validate_state_corpus", "--project", "test-project", "--bucket", "gs://gem-test"]
    monkeypatch.setattr(sys, "argv", args)
    monkeypatch.setattr(cli, "_revision", lambda _: "a" * 40)
    return args


@pytest.mark.parametrize("estimates", [False, True])
def test_planning_cannot_provision(arguments, monkeypatch, capsys, estimates):
    if estimates:
        arguments.append("--include-estimates")
    monkeypatch.setattr(subprocess, "run", lambda *a, **kw: pytest.fail("unexpected process"))
    assert cli.main() == 0
    plan = json.loads(capsys.readouterr().out)
    assert plan["include_estimates"] is estimates
    assert plan["hero_coverage"] is False
    assert plan["bex_mechanics"] is False
    assert plan["modes"] == ["six", "observed", "5hz", "15hz", "full" if estimates else "30hz"]


def test_modified_manifest_never_starts_vm(arguments, monkeypatch, tmp_path):
    arguments.extend(["--backend", "gce", "--output", str(tmp_path / "report")])

    def run(cmd, **kwargs):
        assert cmd[:3] == ["gcloud", "storage", "cat"]
        return subprocess.CompletedProcess(cmd, 0, b"{}")

    monkeypatch.setattr(subprocess, "run", run)
    assert cli.main() == 1


@pytest.fixture
def match():
    return {
        "match_id": 23,
        "dem": "23.dem",
        "patch": "7.42",
        "object": "fixtures/23.dem.bz2",
        "archive_size_bytes": 55,
        "archive_sha256": "a" * 64,
        "dem_size_bytes": 120,
        "dem_sha256": "b" * 64,
        "horn": 10,
        "cut_bytes": 80,
        "cut_tick": 2010,
        "end": 3010,
    }


@pytest.mark.parametrize(
    "key,value",
    [
        ("object", "../23.dem.bz2"),
        ("object", "fixtures/*.dem.bz2"),
        ("dem", "../23.dem"),
        ("cut_bytes", 120),
        ("cut_tick", 3010),
        ("dem_sha256", "f" * 63),
        ("archive_size_bytes", 0),
    ],
)
def test_invalid_manifest_row(match, key, value):
    with pytest.raises(ValueError):
        cli._validate_match(match | {key: value}, "sample")


def test_duplicate_manifest(monkeypatch, match):
    data = json.dumps(
        {"version": "sample", "schema_version": 1, "matches": [match, match]}
    ).encode()
    monkeypatch.setattr(
        subprocess, "run", lambda *a, **kw: subprocess.CompletedProcess([], 0, data)
    )
    with pytest.raises(ValueError, match="Duplicate"):
        cli._manifest(
            {
                "corpus": "sample",
                "manifest_sha256": hashlib.sha256(data).hexdigest(),
                "bucket": "gs://bucket",
                "project": "test-project",
            }
        )


@pytest.mark.parametrize("fail", ["job", "create", "interrupt", "term", "success"])
def test_owned_worker_retired_even_if_create_times_out(monkeypatch, fail):
    commands = []

    def fake(cmd, **kwargs):
        assert kwargs["timeout"] > 0 and kwargs["check"]
        action = tuple(cmd[2:4])
        commands.append(action)
        if action == ("instances", "create"):
            assert {
                "--scopes=storage-ro",
                "--boot-disk-auto-delete",
                "--instance-termination-action=DELETE",
                "--max-run-duration=3600s",
            } <= set(cmd)
            if fail == "create":
                raise subprocess.TimeoutExpired(cmd, 180)
            data = "101"
        elif action == ("instances", "list") and ("instances", "delete") not in commands:
            data = json.dumps(
                [{"id": "101", "name": "gem-state-test", "labels": {"gem-run": "test"}}]
            )
        else:
            data = "[]"
        return subprocess.CompletedProcess(cmd, 0, data)

    monkeypatch.setattr(subprocess, "run", fake)
    monkeypatch.setattr(gce.secrets, "token_hex", lambda _: "test")
    monkeypatch.setattr(gce.time, "sleep", lambda _: None)

    def run():
        with gce.provision("test-project", "us-central1-a", "c3-standard-8"):
            if fail == "job":
                raise RuntimeError("failed worker")
            if fail == "interrupt":
                raise KeyboardInterrupt
            if fail == "term":
                handler = signal.getsignal(signal.SIGTERM)
                assert callable(handler)
                handler(signal.SIGTERM, None)

    old = signal.getsignal(signal.SIGTERM)
    if fail == "success":
        run()
    else:
        with pytest.raises(
            {
                "job": RuntimeError,
                "create": subprocess.TimeoutExpired,
                "interrupt": KeyboardInterrupt,
                "term": SystemExit,
            }[fail]
        ):
            run()
    assert signal.getsignal(signal.SIGTERM) == old
    assert commands[-3:] == [("instances", "delete"), ("instances", "list"), ("disks", "list")]


@pytest.mark.parametrize("identifier,token", [("102", "test"), ("101", "another")])
def test_never_delete_a_replacement_instance(monkeypatch, identifier, token):
    worker = gce.Worker("test-project", "us-central1-a", "c3-standard-8", "test")
    monkeypatch.setattr(
        gce.Worker,
        "_list",
        lambda *a: [{"id": identifier, "name": worker.name, "labels": {"gem-run": token}}],
    )
    monkeypatch.setattr(gce.Worker, "_compute", lambda *a, **kw: pytest.fail("unsafe delete"))
    with pytest.raises(RuntimeError, match="unrecognized"):
        worker._cleanup("101")


def test_vm_startup_retry_never_repeats_the_job(tmp_path, monkeypatch):
    worker = gce.Worker("test-project", "us-central1-a", "c3-standard-8", "test")
    commands = []

    def run(cmd, **kwargs):
        commands.append(cmd)
        if len(commands) == 1:
            raise subprocess.CalledProcessError(255, cmd)
        return subprocess.CompletedProcess(cmd, 0, "[]")

    monkeypatch.setattr(subprocess, "run", run)
    monkeypatch.setattr(gce.time, "sleep", lambda _: None)
    assert worker.run(tmp_path / "source.tar") == []
    assert [cmd[2] for cmd in commands] == ["ssh", "ssh", "scp", "ssh"]
    assert commands[0] == commands[1]
    assert "--command=true" in commands[0]
    assert any("scripts/_state_setup.sh" in arg for arg in commands[-1])


def test_leftover_disk_fails_validation(monkeypatch):
    worker = gce.Worker("test-project", "us-central1-a", "c3-standard-8", "test")
    monkeypatch.setattr(
        gce.Worker,
        "_list",
        lambda _, resource: [{"name": worker.name}] if resource == "disks" else [],
    )
    with pytest.raises(RuntimeError, match="disk"):
        worker._cleanup("101")


def test_opt_in_job_returns_differences_and_keeps_raw_results(
    monkeypatch, arguments, match, tmp_path
):
    from contextlib import contextmanager

    manifest = json.dumps({"version": "sample", "schema_version": 1, "matches": [match]}).encode()
    folder = tmp_path / "output"
    arguments.extend(
        [
            "--backend",
            "gce",
            "--corpus",
            "sample",
            "--manifest-sha256",
            hashlib.sha256(manifest).hexdigest(),
            "--output",
            str(folder),
        ]
    )

    def run(cmd, **kwargs):
        if cmd[:3] == ["gcloud", "storage", "cat"]:
            return subprocess.CompletedProcess(cmd, 0, manifest)
        assert cmd[:4] == ["git", "archive", "--format=tar.gz", "-o"]
        assert cmd[5:7] == ["a" * 40, "--"]
        assert "." not in cmd and "tests/fixtures" not in cmd
        Path(cmd[4]).write_bytes(b"source")
        return subprocess.CompletedProcess(cmd, 0)

    monkeypatch.setattr(subprocess, "run", run)

    class Fake:
        def run(self, bundle):
            with tarfile.open(bundle) as archive:
                assert set(archive.getnames()) == {
                    "baseline.tar.gz",
                    "candidate.tar.gz",
                    "harness.tar.gz",
                    "plan.json",
                    "tests/fixtures/opendota/manifest.json",
                }
                assert (
                    archive.extractfile("tests/fixtures/opendota/manifest.json").read() == manifest
                )
            return [{"mode": "six"}]

    @contextmanager
    def provision(*_):
        yield Fake()

    monkeypatch.setattr(cli, "provision", provision)
    monkeypatch.setattr(cli, "write_report", lambda *a: False)
    assert cli.main() == 1
    assert json.loads((folder / "results.json").read_text()) == [{"mode": "six"}]
    assert json.loads((folder / "plan.json").read_text())["corpus"] == "sample"
    monkeypatch.setattr(
        cli, "provision", lambda *a: pytest.fail("existing output must be preserved")
    )
    assert cli.main() == 1


@pytest.mark.parametrize(
    "flag,value",
    [
        ("--project", "--not-a-project"),
        ("--zone", "us-central1-a;echo"),
        ("--bucket", "gs://gem-test/private"),
        ("--corpus", "../version"),
        ("--manifest-sha256", "a" * 64),
        ("--corpus", "unpinned"),
    ],
)
def test_invalid_plan_rejected_before_cloud_access(arguments, monkeypatch, flag, value):
    arguments.append(f"{flag}={value}")
    monkeypatch.setattr(subprocess, "run", lambda *a, **kw: pytest.fail("unexpected process"))
    assert cli.main() == 1


@pytest.mark.parametrize("appears", [True, False])
def test_uncertain_create_rechecks_before_claiming_removal(monkeypatch, capsys, appears):
    worker = gce.Worker("test-project", "us-central1-a", "c3-standard-8", "test")
    commands = []
    deleted = False
    polls = 0

    def compute(self, *args, **kwargs):
        nonlocal deleted, polls
        commands.append(args[:2])
        if args[:2] == ("instances", "list"):
            polls += 1
            if appears and polls > 1 and not deleted:
                return json.dumps([{"name": worker.name, "labels": {"gem-run": worker.token}}])
        if args[:2] == ("instances", "delete"):
            deleted = True
        return "[]"

    monkeypatch.setattr(gce.Worker, "_compute", compute)
    monkeypatch.setattr(gce.time, "sleep", lambda _: None)
    if appears:
        worker._cleanup(None)
        assert deleted and polls >= 3
        assert commands[-1] == ("disks", "list")
    else:
        with pytest.raises(RuntimeError, match="unconfirmed"):
            worker._cleanup(None)
        assert not deleted and 1 < polls < 20
        assert "Confirmed removal" not in capsys.readouterr().err


def test_hero_coverage_is_explicit(arguments, capsys):
    arguments.append("--hero-coverage")
    assert cli.main() == 0
    assert json.loads(capsys.readouterr().out)["hero_coverage"] is True
    assert "scripts/_state_heroes.py" in cli._RUNNER


def test_bex_mechanics_uses_frozen_replays_and_hero_coverage(arguments, capsys):
    arguments.append("--bex-mechanics")
    assert cli.main() == 0
    plan = json.loads(capsys.readouterr().out)
    assert plan["bex_mechanics"] and plan["hero_coverage"]
    assert "scripts/_state_bex.py" in cli._RUNNER
    arguments.extend(["--corpus", "other", "--manifest-sha256", "b" * 64])
    assert cli.main() == 1
    assert "requires the frozen" in capsys.readouterr().err


@pytest.mark.parametrize(
    "version,digest",
    [
        ("hy-682-v1", "21d09d49d4644c655dc411de7817725138c2789deadddcfd296064927b059852"),
        ("hy-728-v1", "8e12e20b87e18a98ee332e2dc4fe1a342ac899351e6f21c4826e68f5eb1669d7"),
    ],
)
def test_frozen_versions_pin_their_own_digest(arguments, capsys, version, digest):
    arguments.extend(["--corpus", version, "--bex-mechanics"])
    assert cli.main() == 0
    plan = json.loads(capsys.readouterr().out)
    assert plan["manifest_sha256"] == digest
    assert plan["hero_coverage"] and plan["bex_mechanics"]
    assert "scripts/_state_bex_cases.py" in cli._RUNNER
    arguments.extend(["--manifest-sha256", "b" * 64])
    assert cli.main() == 1
    assert "Cannot override" in capsys.readouterr().err


def test_only_supplement_can_reuse_base_version_paths(match):
    inherited = match | {"object": "corpus/versions/hy-682-v1/matches/23.dem.bz2"}
    cli._validate_match(inherited, "hy-728-v1")
    with pytest.raises(ValueError, match="archive object"):
        cli._validate_match(inherited, "other")
    with pytest.raises(ValueError, match="archive object"):
        cli._validate_match(
            match | {"object": "corpus/versions/other/matches/23.dem.bz2"}, "hy-728-v1"
        )


@pytest.mark.parametrize("size", [126, 127, 128])
def test_supplement_requires_all_127_replays(monkeypatch, match, size):
    rows = [
        match
        | {
            "match_id": mid,
            "dem": f"{mid}.dem",
            "dem_sha256": f"{mid:064x}",
            "object": f"corpus/versions/hy-728-v1/matches/{mid}.dem.bz2",
        }
        for mid in range(1, size + 1)
    ]
    data = json.dumps({"version": "hy-728-v1", "schema_version": 1, "matches": rows}).encode()
    monkeypatch.setattr(
        subprocess, "run", lambda *a, **kw: subprocess.CompletedProcess([], 0, data)
    )
    plan = {
        "corpus": "hy-728-v1",
        "manifest_sha256": hashlib.sha256(data).hexdigest(),
        "bucket": "gs://bucket",
        "project": "test-project",
    }
    if size == 127:
        assert cli._manifest(plan) == data
    else:
        with pytest.raises(ValueError, match="corpus size"):
            cli._manifest(plan)
