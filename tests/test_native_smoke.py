"""Smoke tests for the optional internal Rust extension loader."""

from __future__ import annotations

import importlib.metadata
import os
import re
from pathlib import Path

import pytest

from gem._native import NATIVE_AVAILABLE, is_native_available, native_engine_version

REPO_ROOT = Path(__file__).resolve().parents[1]
_PRE_MAP = {
    "a": "alpha",
    "alpha": "alpha",
    "b": "beta",
    "beta": "beta",
    "rc": "rc",
    "dev": "dev",
}
_VERSION_RE = re.compile(
    r"^(\d+\.\d+\.\d+)(?:-(?P<semver>[0-9A-Za-z.-]+)|\.(?P<dot_pre>dev)(?P<dot_num>\d+)|(?P<pre>alpha|beta|a|b|rc|dev)(?P<num>\d+))?$"
)


def _pep440_to_semver(version: str) -> str:
    match = _VERSION_RE.fullmatch(version)
    if match is None:
        raise ValueError(f"Unsupported version format: {version!r}")
    base = match.group(1)
    if match.group("semver") is not None:
        return f"{base}-{match.group('semver')}"
    if match.group("dot_pre") is not None:
        return f"{base}-{_PRE_MAP[match.group('dot_pre')]}.{match.group('dot_num')}"
    if match.group("pre") is not None:
        return f"{base}-{_PRE_MAP[match.group('pre')]}.{match.group('num')}"
    return base


@pytest.mark.parametrize(
    ("python_version", "expected_semver"),
    [
        ("0.15.0", "0.15.0"),
        ("0.16.0a1", "0.16.0-alpha.1"),
        ("0.16.0b2", "0.16.0-beta.2"),
        ("0.16.0rc1", "0.16.0-rc.1"),
        ("0.16.0.dev0", "0.16.0-dev.0"),
        ("0.16.0-rc.1", "0.16.0-rc.1"),
    ],
)
def test_pep440_to_semver(python_version: str, expected_semver: str) -> None:
    """Normalize PEP 440 prereleases to Cargo SemVer."""
    assert _pep440_to_semver(python_version) == expected_semver


def test_pep440_to_semver_rejects_unsupported_suffix() -> None:
    """Reject post-release suffixes that have no Cargo SemVer equivalent."""
    with pytest.raises(ValueError, match="Unsupported version format"):
        _pep440_to_semver("0.16.0.post1")


def test_rust_workspace_version_matches_package() -> None:
    """Keep Cargo.toml's workspace version aligned with gem-dota."""
    cargo_text = (REPO_ROOT / "Cargo.toml").read_text(encoding="utf-8")
    match = re.search(
        r'^\[workspace\.package\]\n(?:[^\[]*\n)*?^version = "([^"]+)"',
        cargo_text,
        flags=re.MULTILINE,
    )
    assert match is not None, "Missing [workspace.package] version in Cargo.toml"
    assert match.group(1) == _pep440_to_semver(importlib.metadata.version("gem-dota"))


def test_loader_reports_availability() -> None:
    """Verify availability flag matches the reported engine version."""
    assert is_native_available() is NATIVE_AVAILABLE
    if NATIVE_AVAILABLE:
        expected = _pep440_to_semver(importlib.metadata.version("gem-dota"))
        assert native_engine_version() == expected
    else:
        assert native_engine_version() is None


@pytest.mark.skipif(
    os.environ.get("GEM_REQUIRE_NATIVE") != "1",
    reason="GEM_REQUIRE_NATIVE=1 not set",
)
def test_native_extension_when_required() -> None:
    """Require the compiled extension when GEM_REQUIRE_NATIVE=1 is set."""
    import _gem_native

    expected_version = _pep440_to_semver(importlib.metadata.version("gem-dota"))
    assert is_native_available() is True
    assert native_engine_version() == expected_version
    assert _gem_native.engine_version() == expected_version
