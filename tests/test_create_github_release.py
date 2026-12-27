"""Check release notes and GitHub CLI calls without contacting GitHub."""

import json
import subprocess
from pathlib import Path
from unittest.mock import Mock

import pytest

from scripts import create_github_release as release

REPO = "org/project"
SHA = "a" * 40
TAG = "v1.10.0"
CHANGELOG = """## [Unreleased]

Future

## [1.10.0] - 2026-12-27

### Added

[Example](examples/run.py) and [docs](https://example.com/guide)

## [1.9.0]

Previous
"""


@pytest.fixture
def github(monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> tuple[Mock, Mock]:
    monkeypatch.chdir(tmp_path)
    Path("CHANGELOG.md").write_text(CHANGELOG, encoding="utf-8")
    query = Mock()
    create = Mock()
    monkeypatch.setattr(subprocess, "check_output", query)
    monkeypatch.setattr(subprocess, "run", create)
    return query, create


def test_publish_tagged_section(github: tuple[Mock, Mock]) -> None:
    query, create = github
    query.side_effect = ["[[]]", SHA + "\n"]
    release.publish(REPO, TAG, SHA)
    query.assert_any_call(
        ["gh", "api", "--paginate", "--slurp", "repos/org/project/releases?per_page=100"],
        text=True,
    )
    query.assert_called_with(
        ["gh", "api", "repos/org/project/commits/refs%2Ftags%2Fv1.10.0", "--jq", ".sha"],
        text=True,
    )
    create.assert_called_once_with(
        [
            "gh",
            "release",
            "create",
            TAG,
            "--repo",
            REPO,
            "--verify-tag",
            "--title",
            TAG,
            "--notes-file",
            "-",
        ],
        input=(
            "### Added\n\n[Example](https://github.com/org/project/blob/v1.10.0/examples/run.py) "
            "and [docs](https://example.com/guide)\n\n"
            "[Install from PyPI](https://pypi.org/project/gem-dota/1.10.0/)\n"
        ),
        text=True,
        check=True,
    )


@pytest.mark.parametrize("draft", [False, True])
def test_retry_preserves_existing_release(github: tuple[Mock, Mock], draft: bool) -> None:
    query, create = github
    query.return_value = json.dumps([[], [{"tag_name": TAG, "draft": draft}]])
    release.publish(REPO, TAG, SHA)
    create.assert_not_called()


@pytest.mark.parametrize(
    ("tag", "flag"),
    [(TAG, None), ("v1.8.0", "--latest=false"), ("v2.0.0rc1", "--prerelease")],
)
def test_latest_stable(github: tuple[Mock, Mock], tag: str, flag: str | None) -> None:
    query, create = github
    Path("CHANGELOG.md").write_text(f"## [{tag[1:]}]\n\nNotes\n", encoding="utf-8")
    history = [
        {"tag_name": "v1.9.0", "draft": False, "prerelease": False},
        {"tag_name": "v2.0.0", "draft": True, "prerelease": False},
        {"tag_name": "v3.0.0", "draft": False, "prerelease": True},
    ]
    query.side_effect = [json.dumps([history]), SHA]
    release.publish(REPO, tag, SHA)
    flags = set(create.call_args.args[0]) & {"--prerelease", "--latest=false", "--latest"}
    assert flags == ({flag} if flag else set())


@pytest.mark.parametrize("changelog", ["## [1.10.01]\nWrong", "## [1.10.0]\n\n## [1.9.0]\nOld"])
def test_missing_notes(changelog: str) -> None:
    with pytest.raises(ValueError, match="Missing or empty"):
        release.release_notes(REPO, TAG, changelog)


def test_root_file_links_and_fragments() -> None:
    notes = release.release_notes(
        REPO, TAG, "## [1.10.0]\n\n[Setup](README.md#install) [Changes](#changed)\n"
    )
    assert "[Setup](https://github.com/org/project/blob/v1.10.0/README.md#install)" in notes
    assert "[Changes](#changed)" in notes


def test_invalid_or_moved_tag(github: tuple[Mock, Mock]) -> None:
    query, create = github
    with pytest.raises(ValueError, match="Invalid release tag"):
        release.publish(REPO, "v1.0.0/bad", SHA)
    query.assert_not_called()
    query.side_effect = ["[[]]", "b" * 40]
    with pytest.raises(ValueError, match="no longer points"):
        release.publish(REPO, TAG, SHA)
    create.assert_not_called()


def test_failed_lookup_does_not_create(github: tuple[Mock, Mock]) -> None:
    query, create = github
    query.side_effect = subprocess.CalledProcessError(1, ["gh", "api"])
    with pytest.raises(subprocess.CalledProcessError):
        release.publish(REPO, TAG, SHA)
    create.assert_not_called()
