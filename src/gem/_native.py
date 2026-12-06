"""Availability and version checks for the internal Rust extension."""

from __future__ import annotations

from typing import Protocol, cast


class _NativeModule(Protocol):
    def engine_version(self) -> str: ...


_NATIVE_MODULE: _NativeModule | None
try:
    import _gem_native

    _NATIVE_MODULE = cast(_NativeModule, _gem_native)
except ImportError:
    _NATIVE_MODULE = None

NATIVE_AVAILABLE: bool = _NATIVE_MODULE is not None


def is_native_available() -> bool:
    """Return whether the compiled Rust extension module is importable.

    Returns:
        ``True`` if ``_gem_native`` loaded cleanly, ``False`` otherwise.
    """
    return NATIVE_AVAILABLE


def native_engine_version() -> str | None:
    """Return the compiled Rust engine version, or ``None`` if unavailable.

    Returns:
        The version string reported by ``_gem_native``, or ``None`` when the
        extension cannot be imported.
    """
    if _NATIVE_MODULE is None:
        return None
    return _NATIVE_MODULE.engine_version()
