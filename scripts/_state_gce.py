"""Temporary read-only GCE worker for state checks.

Reference: benchmarks/cross_parser/provision_gce.sh. The state runner requires
a unique name, read-only storage and deletion even if the client disappears.
"""

from __future__ import annotations

import json
import secrets
import signal
import subprocess
import sys
import time
from collections.abc import Iterator
from contextlib import contextmanager
from dataclasses import dataclass
from pathlib import Path


@dataclass(frozen=True)
class Worker:
    """A run owns one VM and its auto-deleting boot disk."""

    project: str
    zone: str
    machine: str
    token: str

    @property
    def name(self) -> str:
        """Return the unique instance name for this invocation."""
        return f"gem-state-{self.token}"

    def _compute(self, *args: str, timeout: int = 60) -> str:
        return subprocess.run(
            ["gcloud", "compute", *args, f"--project={self.project}", "--quiet"],
            check=True,
            stdout=subprocess.PIPE,
            text=True,
            timeout=timeout,
        ).stdout.strip()

    def _create(self) -> str:
        return self._compute(
            "instances",
            "create",
            self.name,
            f"--zone={self.zone}",
            f"--machine-type={self.machine}",
            "--boot-disk-size=80GB",
            "--boot-disk-type=pd-ssd",
            "--boot-disk-auto-delete",
            "--image-family=ubuntu-2404-lts-amd64",
            "--image-project=ubuntu-os-cloud",
            "--scopes=storage-ro",
            "--max-run-duration=3600s",
            "--instance-termination-action=DELETE",
            f"--labels=gem-run={self.token}",
            "--format=value(id)",
            timeout=180,
        )

    def _list(self, resource: str) -> list[dict]:
        return json.loads(
            self._compute(
                resource,
                "list",
                f"--zones={self.zone}",
                f"--filter=name={self.name}",
                "--format=json(name,id,labels)",
            )
        )

    def _find_instance(self, instance_id: str | None) -> list[dict]:
        # A create interrupted after submission may still be pending in GCE.
        for attempt in range(7):
            if attempt:
                time.sleep(5)
            instances = self._list("instances")
            if instances or instance_id:
                return instances
        raise RuntimeError(
            f"Creation unconfirmed for {self.name} in {self.zone}. "
            "Check for a late VM and disk. The maximum VM lifetime is one hour."
        )

    def _cleanup(self, instance_id: str | None) -> None:
        instances = self._find_instance(instance_id)
        if instances:
            (vm,) = instances
            if (
                vm["name"] != self.name
                or vm.get("labels", {}).get("gem-run") != self.token
                or (instance_id and str(vm["id"]) != instance_id)
            ):
                raise RuntimeError(f"Refusing to delete an unrecognized instance {self.name}")
            self._compute("instances", "delete", self.name, f"--zone={self.zone}", timeout=210)
        if self._list("instances") or self._list("disks"):
            raise RuntimeError(f"Check remaining VM or disk {self.name} in {self.zone}")
        print(f"Confirmed removal of {self.name} and boot disk", file=sys.stderr)

    def _ssh(self, command: str, timeout: int) -> str:
        return self._compute(
            "ssh",
            self.name,
            f"--zone={self.zone}",
            "--ssh-flag=-oConnectTimeout=10",
            "--ssh-flag=-oServerAliveInterval=20",
            f"--command={command}",
            timeout=timeout,
        )

    def run(self, bundle: Path) -> list[dict]:
        """Copy the trusted source archive and fetch only the JSON results.

        Args:
            bundle: Controller-created archive with source trees and manifest.

        Returns:
            Per-replay comparisons, including any observed differences.
        """
        for attempt in range(8):
            try:
                self._ssh("true", 30)
                break
            except (subprocess.CalledProcessError, subprocess.TimeoutExpired):
                if attempt == 7:
                    raise
                time.sleep(4)
        self._compute(
            "scp", str(bundle), f"{self.name}:input.tar", f"--zone={self.zone}", timeout=180
        )
        # Only fixed commands cross the SSH shell boundary. All options travel
        # in plan.json, never interpolated into a remote command.
        data = self._ssh(
            "set -e; mkdir validation; cd validation; tar xf ../input.tar; tar xzf harness.tar.gz; "
            "timeout 3000 bash scripts/_state_setup.sh >&2; cat results.json",
            3060,
        )
        return json.loads(data)


def _terminate(signum: int, _frame: object) -> None:
    raise SystemExit(128 + signum)


@contextmanager
def provision(project: str, zone: str, machine: str) -> Iterator[Worker]:
    """Provision a bounded worker and verify cleanup on exit.

    Args:
        project: Explicit GCP project.
        zone: Compute Engine zone.
        machine: Supported machine type.

    Yields:
        The worker after successful creation.
    """
    worker = Worker(project, zone, machine, secrets.token_hex(10))
    print(f"Provisioning {worker.name} in {project}/{zone}", file=sys.stderr, flush=True)
    previous = signal.signal(signal.SIGTERM, _terminate)
    instance_id = None
    try:
        instance_id = worker._create()
        yield worker
    finally:
        original_interrupt = signal.signal(signal.SIGINT, signal.SIG_IGN)
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
        try:
            worker._cleanup(instance_id)
        finally:
            signal.signal(signal.SIGTERM, previous)
            signal.signal(signal.SIGINT, original_interrupt)
