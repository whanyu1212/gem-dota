#!/usr/bin/env bash
set -euo pipefail

usage() {
  echo "Usage: $0 <version> [--push]"
  echo "Example: $0 0.1.1 --push"
}

if [[ $# -lt 1 ]]; then
  usage
  exit 1
fi

VERSION="$1"
PUSH=false
if [[ "${2:-}" == "--push" ]]; then
  PUSH=true
fi

if ! [[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+([a-zA-Z0-9\.\-]+)?$ ]]; then
  echo "Error: version must look like 0.1.1 (optionally with suffix). Got: $VERSION"
  exit 1
fi

if ! git diff --quiet || ! git diff --cached --quiet; then
  echo "Error: working tree is not clean. Commit/stash changes first."
  exit 1
fi

if [[ ! -f "CHANGELOG.md" ]]; then
  echo "Error: CHANGELOG.md not found."
  exit 1
fi

if ! grep -q "^## \\[$VERSION\\]" CHANGELOG.md; then
  echo "Error: CHANGELOG.md is missing a section for v$VERSION."
  echo "Add a heading like: ## [$VERSION] - YYYY-MM-DD"
  exit 1
fi

VERSION="$VERSION" python - <<'PY'
from pathlib import Path
import os
import re

PRE_MAP = {"a": "alpha", "alpha": "alpha", "b": "beta", "beta": "beta", "rc": "rc", "dev": "dev"}
VERSION_RE = re.compile(
    r"^(\d+\.\d+\.\d+)(?:-(?P<semver>[0-9A-Za-z.-]+)|\.(?P<dot_pre>dev)(?P<dot_num>\d+)|(?P<pre>alpha|beta|a|b|rc|dev)(?P<num>\d+))?$"
)


def pep440_to_semver(version: str) -> str:
    match = VERSION_RE.fullmatch(version)
    if match is None:
        raise SystemExit(
            f"Unsupported version format for Cargo SemVer conversion: {version!r}"
        )
    base = match.group(1)
    if match.group("semver") is not None:
        return f"{base}-{match.group('semver')}"
    if match.group("dot_pre") is not None:
        return f"{base}-{PRE_MAP[match.group('dot_pre')]}.{match.group('dot_num')}"
    if match.group("pre") is not None:
        return f"{base}-{PRE_MAP[match.group('pre')]}.{match.group('num')}"
    return base


version = os.environ["VERSION"]
cargo_version = pep440_to_semver(version)

pyproject = Path("pyproject.toml")
text = pyproject.read_text(encoding="utf-8")
new_text, n = re.subn(
    r'^version = ".*"$',
    f'version = "{version}"',
    text,
    count=1,
    flags=re.MULTILINE,
)
if n != 1:
    raise SystemExit("Could not find exactly one version line in pyproject.toml")

cargo_toml = Path("Cargo.toml")
new_cargo_text: str | None = None
if cargo_toml.exists():
    cargo_text = cargo_toml.read_text(encoding="utf-8")
    new_cargo_text, cn = re.subn(
        r'(\[workspace\.package\]\n(?:[^\[]*\n)*?version = ")[^"]*(")',
        rf'\g<1>{cargo_version}\2',
        cargo_text,
        count=1,
    )
    if cn != 1:
        raise SystemExit("Could not find [workspace.package] version line in Cargo.toml")

pyproject.write_text(new_text, encoding="utf-8")
print(f"Updated pyproject.toml version -> {version}")
if new_cargo_text is not None:
    cargo_toml.write_text(new_cargo_text, encoding="utf-8")
    print(f"Updated Cargo.toml workspace version -> {cargo_version}")
PY

uv lock

if [[ -f "Cargo.toml" ]]; then
  if ! command -v cargo >/dev/null 2>&1; then
    echo "Error: Cargo.toml exists but cargo is not installed to update Cargo.lock."
    exit 1
  fi
  cargo update --workspace --offline
fi

echo "Running quick checks..."
uv run ruff check src tests examples scripts
uv run mypy src/gem/
uv run pytest tests/ -m "not integration" -q

echo "Building dist artifacts..."
uv build

RELEASE_FILES=(pyproject.toml CHANGELOG.md uv.lock)
if [[ -f "Cargo.toml" ]]; then
  RELEASE_FILES+=(Cargo.toml Cargo.lock)
fi
git add "${RELEASE_FILES[@]}"
git commit -m "chore(release): v$VERSION"
git tag "v$VERSION"

if [[ "$PUSH" == "true" ]]; then
  git push origin HEAD
  git push origin "v$VERSION"
  echo "Pushed branch and tag v$VERSION."
else
  echo "Release commit and tag created locally."
  echo "To publish via GitHub Actions CD, run:"
  echo "  git push origin HEAD"
  echo "  git push origin v$VERSION"
fi
