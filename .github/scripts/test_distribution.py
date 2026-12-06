"""Run pytest after loading gem and its extension from the installed distribution."""

import sys
from pathlib import Path

import pytest

import gem
from _gem_native import _gem_native


def pytest_collection_finish() -> None:
    """Keep spawned workers from importing the checkout after script collection."""
    source = str(Path(__file__).resolve().parents[2] / "src")
    sys.path[:] = [path for path in sys.path if path != source]


if __name__ == "__main__":
    # Some repository test helpers add the source tree to sys.path during collection.
    # Load and verify the installed package before those helpers are imported.
    prefix = Path(sys.prefix).resolve()
    for module in (gem, _gem_native):
        origin = module.__file__
        if origin is None or not Path(origin).resolve().is_relative_to(prefix):
            raise SystemExit(f"{module.__name__} loaded from {origin}, outside {prefix}")
    raise SystemExit(pytest.main(sys.argv[1:], plugins=[sys.modules[__name__]]))
