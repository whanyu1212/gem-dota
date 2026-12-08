"""Expose the Rust extension under its existing import name."""

from . import _gem_native
from ._gem_native import *  # noqa: F403
from ._gem_native import (
    engine_version as engine_version,
    parse_assembled_match as parse_assembled_match,
    parse_core as parse_core,
    parse_match as parse_match,
)

__doc__ = _gem_native.__doc__
__all__ = _gem_native.__all__
