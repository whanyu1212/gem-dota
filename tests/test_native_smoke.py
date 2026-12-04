"""Smoke tests for the optional internal Rust extension loader."""

from __future__ import annotations

import importlib.metadata
import os
import re
from pathlib import Path

import pytest

from gem._native import NATIVE_AVAILABLE, is_native_available, native_engine_version

REPO_ROOT = Path(__file__).resolve().parents[1]


def test_rust_workspace_version_matches_package() -> None:
    """Keep Cargo.toml's workspace version aligned with gem-dota."""
    cargo_text = (REPO_ROOT / "Cargo.toml").read_text(encoding="utf-8")
    match = re.search(
        r'^\[workspace\.package\]\n(?:[^\[]*\n)*?^version = "([^"]+)"',
        cargo_text,
        flags=re.MULTILINE,
    )
    assert match is not None, "Missing [workspace.package] version in Cargo.toml"
    assert match.group(1) == importlib.metadata.version("gem-dota")


def test_loader_reports_availability() -> None:
    """Verify availability flag matches the reported engine version."""
    assert is_native_available() is NATIVE_AVAILABLE
    if NATIVE_AVAILABLE:
        assert native_engine_version() == importlib.metadata.version("gem-dota")
    else:
        assert native_engine_version() is None


@pytest.mark.skipif(
    os.environ.get("GEM_REQUIRE_NATIVE") != "1",
    reason="GEM_REQUIRE_NATIVE=1 not set",
)
def test_native_extension_when_required() -> None:
    """Require the compiled extension when GEM_REQUIRE_NATIVE=1 is set."""
    import _gem_native

    expected_version = importlib.metadata.version("gem-dota")
    assert is_native_available() is True
    assert native_engine_version() == expected_version
    assert _gem_native.engine_version() == expected_version
