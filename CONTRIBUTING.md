# Contributing to gem-dota

Thank you for your interest in contributing! This document covers everything you need to get started.

## Table of Contents

- [Getting Started](#getting-started)
- [Development Setup](#development-setup)
- [How to Contribute](#how-to-contribute)
- [Coding Standards](#coding-standards)
- [Testing](#testing)
- [Submitting Changes](#submitting-changes)
- [Getting Help](#getting-help)

## Getting Started

### Prerequisites

- Python 3.10 or higher
- [`uv`](https://github.com/astral-sh/uv) for dependency management
- Git
- A stable Rust toolchain for building the native extension from the checkout

### Areas Where You Can Contribute

- **Bug fixes** — fix issues reported in the issue tracker
- **New features** — implement new parsing capabilities (new entity types, field decoders, output formats)
- **Documentation** — improve concept guides, tutorials, or API docs
- **Tests** — add coverage or improve existing tests
- **Performance** — profiling and optimisation of hot paths (bit reader, entity decode loop)
- **Ideas** — propose features or improvements in discussions

## Development Setup

1. **Fork and clone**
   ```bash
   git clone https://github.com/YOUR_USERNAME/gem-dota.git
   cd gem-dota
   ```

2. **Add upstream remote**
   ```bash
   git remote add upstream https://github.com/whanyu1212/gem-dota.git
   ```

3. **Install dependencies**
   ```bash
   uv sync
   ```

4. **Activate the virtual environment**
   ```bash
   source .venv/bin/activate
   ```

5. **Install pre-commit hooks**
   ```bash
   pre-commit install
   ```

6. **Create a branch**
   ```bash
   git checkout -b feature/your-feature-name
   # or
   git checkout -b fix/issue-description
   ```

### Docs toolchain (maintainers)

Documentation is an [Astro](https://astro.build/) site in `site/` (Node 22.12+).
The pages are Markdown in `site/src/content/docs/`. The API
reference is generated from source docstrings by `scripts/generate_api_reference.py`,
which `npm run dev` and `npm run build` run first. See `site/README.md`.

```bash
cd site
npm install
npm run dev           # local dev server
npm run build         # production build -> site/dist, with the search index
npm run check-urls && npm run check-links && npm test && npm run check
```

CI builds and checks the site on pull requests and deploys it from `main` via
`.github/workflows/docs.yml`. If you upgrade docs tooling, open a dedicated PR with
the updated `site/package.json` / lockfile and a passing build.

### Cutting a release (maintainers)

`scripts/release.sh <version> [--push]` automates a release. It refuses to run
unless the working tree is clean and `CHANGELOG.md` already has a `## [<version>]`
section, so add the changelog entry first. It then:

1. Rewrites the `version` field in `pyproject.toml`.
2. Runs the pre-flight checks (`ruff check`, `mypy src/gem/`, the non-integration test suite).
3. Builds the distribution artifacts (`uv build`).
4. Commits `chore(release): v<version>` and creates the `v<version>` git tag.

```bash
# Stage the release locally (commit + tag, no push)
bash scripts/release.sh 0.3.1

# Or cut and push in one step (pushes the branch and the tag)
bash scripts/release.sh 0.3.1 --push
```

For a release prepared by PR, merge it first and push only the matching
`v<version>` tag on the merged commit. CD checks that the tag matches
`pyproject.toml` and the commit is on `main` or `develop` before publishing.

After PyPI succeeds, the **Create GitHub Release** job publishes the matching
`## [<version>]` section of the tagged changelog with a link to PyPI.
Use repository-relative links in that section. Versions with a suffix such
as `rc1` are marked as prereleases. An older stable release leaves a newer
stable release marked Latest.

If only the GitHub step fails, rerun that job in Actions. Existing releases
and drafts are left untouched. If the tagged changelog entry is missing,
create the GitHub Release manually against the existing tag. Leave the
published tag in place and avoid repeating the PyPI upload.

CI builds and tests the five CPython `abi3` wheels and an sdist on pull requests.
The CD workflow runs the same build for a release tag or manual dispatch. The
`dist` artifact contains the validated wheel set and sdist.

To rehearse publishing, configure a TestPyPI Trusted Publisher for `gem-dota`
with this repository, `cd.yml`, and the `testpypi` GitHub environment. Restrict
that environment to `main`. From `main`, manually run CD with
`publish-testpypi` enabled when the package version is unused on TestPyPI. CD
uploads the artifacts and verifies a fresh wheel install from TestPyPI. A manual
run with the default input builds and tests the artifacts without publishing.

## How to Contribute

### Reporting Bugs

Before filing a bug report:
1. Check the [issue tracker](https://github.com/whanyu1212/gem-dota/issues) for existing reports
2. Try to reproduce with the latest version
3. If the bug involves a specific replay file, include the match ID and salt if possible (not the file itself)

A good bug report includes:
- Clear, descriptive title
- Steps to reproduce
- Expected vs actual behaviour
- Error messages and tracebacks
- Python version and OS

### Suggesting Enhancements

Open a GitHub issue with:
- What you want to be able to do
- Why it's useful
- A sketch of the API if relevant

### Pull Requests

- **Discuss first** for large changes — open an issue before writing code
- **One thing per PR** — don't mix a bug fix with a refactor
- **Keep commits clean** — use imperative mood, explain the why not the what

## Coding Standards

### Style

- Formatted and linted by `ruff` (runs automatically via pre-commit)
- Type-annotated: all public functions and methods must have full annotations
- Google-style docstrings on all public classes and functions (the docs site's API reference is generated from them)
- No direct translation from Go/Java reference parsers — write idiomatic Python

### Docstring format

```python
def read_varuint32(self) -> int:
    """Read a variable-length unsigned 32-bit integer.

    Uses the standard 7-bits-per-byte continuation scheme:
    the MSB of each byte signals whether more bytes follow.

    Returns:
        Decoded unsigned integer value.

    Raises:
        BufferReadError: If the buffer is exhausted before the varint terminates.
    """
```

### Running checks manually

```bash
# Lint + autofix
uv run ruff check --fix src/ tests/

# Format
uv run ruff format src/ tests/

# Type check (src only)
uv run mypy src/gem/
```

## Testing

### Running tests

```bash
# Fast developer/PR suite
uv run pytest

# Single file
uv run pytest tests/binary/test_reader.py

# Single test
uv run pytest tests/binary/test_reader.py::TestReadVarUint32::test_two_bytes

# With coverage report
uv run pytest --cov=gem --cov-report=html
```

### Test tiers

| Purpose | Command |
|---|---|
| Developer/PR fast suite | `uv run pytest` |
| Offline integration | `uv run pytest -m "integration and not network" -n 4 --dist loadgroup` |
| OpenDota parity checks the audit repeats | `uv run pytest -m corpus -n 4 --dist loadgroup` |
| All offline tests | `uv run pytest -m "not network"` |
| Live network smoke | `uv run pytest -m network` |
| Everything, including network | `uv run pytest -m ""` |

The default suite and PR CI exclude `slow`, `integration`, and `network`.
`slow` covers expensive full-replay tests; `integration` covers full-replay
integration checks; `corpus` covers OpenDota parity checks the parity audit
repeats; `network` identifies live external services. `-n 4 --dist loadgroup`
runs on 4 workers (pytest-xdist); `tests/conftest.py` puts every test that uses a
shared parsed replay on the same worker, so each replay is parsed once. Mocked network
tests remain in the fast suite, as do small committed truncated replay checks.
Offline commands do not download missing fixtures; missing assets are reported as
skips. Synchronize fixtures explicitly before required integration validation.

Run focused tests during iteration and fast tests plus lint/type checks for every
PR. Parser changes also need relevant offline integration; changes to
OpenDota-compatible output also need the `corpus` tier and the audit below. Broader parity matrices
and performance benchmarks belong to releases or changes that warrant them.
For historical state changes, see [on-demand GCP corpus validation](benchmarks/state-corpus.md)
to compare two commits across 113 replays.

For changes that affect OpenDota-compatible output, run the offline parity audit
before and after and compare the two:

```bash
uv run python scripts/audit_opendota_parity.py --json-out tmp/before.json
# ...make the change...
uv run python scripts/audit_opendota_parity.py \
    --json-out tmp/after.json --compare tmp/before.json --examples
```

It maps gem's output format onto OpenDota's and reports every shared field's match
rate on the local fixtures OpenDota parsed. `--compare` lists what improved or got
worse, and exits non-zero if any field got worse. OpenDota does not re-parse a match it has
already parsed, so a fixture's JSON keeps the rules it was parsed and served with: a
manifest entry's `opendota_json_predates` names the odota/parser or odota/core rule
changes it is older than, and the audit reports mismatches on the fields those touch
as stale.
The live draft smoke still supports `GEM_DRAFT_INTEGRATION_FULL=1` for its broader
five-replay sample.

Shared parsed matches are lazy session fixtures and must be treated as read-only.
Reuse them when parsing configuration is identical; tests that mutate results or
configure different extractors need isolated setup. OpenDota JSON is a separate
fixture so replay-only assertions do not require reference data.

### Writing tests

- Tests live in `tests/` mirroring the module they cover; low-level binary tests
  are grouped under `tests/binary/`
- Use synthetic binary fixtures (construct minimal valid byte sequences) rather than real replay files for unit tests
- Keep committed replay fixtures truncated. Full replay fixtures stay ignored/local
  under `tests/fixtures/opendota/`; synchronize the canonical replay with
  `uv run python scripts/sync_opendota_fixtures.py`. Use `--tier extended`,
  `--tier stress`, or `--match <id>` for broader and feature-specific coverage.
- Treat `tests/fixtures/opendota/manifest.json` as the source of truth for replay
  lifecycle, tiers, capabilities, integrity metadata, and replacements. Deprecate
  entries in the manifest instead of deleting their metadata.
- Keep map/reference images for examples, reports, and camp-zone tooling under `assets/maps/`, not `tests/fixtures/`.
- Real replay tests go in a `slow`/`integration` marked class
- Test both the happy path and error conditions

## Submitting Changes

### Before submitting

- [ ] Pre-commit hooks pass (`pre-commit run --all-files`)
- [ ] All tests pass (`uv run pytest`)
- [ ] New behaviour has test coverage
- [ ] Public API changes have updated docstrings
- [ ] Branch is up to date with `main`

### Pull request process

1. **Sync with upstream**
   ```bash
   git fetch upstream
   git rebase upstream/main
   ```

2. **Push to your fork**
   ```bash
   git push origin feature/your-feature-name
   ```

3. **Open the PR on GitHub**
   - Reference related issues (`Fixes #123`)
   - Describe what changed and why
   - Note any breaking changes

4. **Respond to review feedback** — make changes, push to the same branch, the PR updates automatically

5. Once approved, a maintainer will merge

## Getting Help

- [Issue tracker](https://github.com/whanyu1212/gem-dota/issues) — bugs and feature requests
- [Discussions](https://github.com/whanyu1212/gem-dota/discussions) — questions and ideas
- Docs: `cd docs && npm install && npm run docs:dev`

## License

By contributing, you agree your contributions will be licensed under the MIT License.
