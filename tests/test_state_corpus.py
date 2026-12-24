"""Controller and worker boundaries for scripts/validate_state_corpus.py."""

from __future__ import annotations

import hashlib
import json
import signal
import subprocess
import sys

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

    def run():
        with gce.provision("test-project", "us-central1-a", "c3-standard-8"):
            if fail == "job":
                raise RuntimeError("failed worker")
            if fail == "interrupt":
                raise KeyboardInterrupt
            if fail == "term":
                signal.raise_signal(signal.SIGTERM)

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
