"""Publish the tagged changelog entry after PyPI succeeds.

Reference: https://cli.github.com/manual/gh_release_create
"""

from __future__ import annotations

import json
import os
import re
import subprocess
from pathlib import Path

_STABLE = re.compile(r"v([0-9]+)\.([0-9]+)\.([0-9]+)")


def release_notes(repo: str, tag: str, changelog: str) -> str:
    """Select one version and point relative links at the tagged source."""
    version = tag.removeprefix("v")
    sections = re.split(r"^## \[([^\]\n]+)\].*$", changelog, flags=re.MULTILINE)
    entries = dict(zip(sections[1::2], sections[2::2], strict=True))
    body = entries.get(version, "").split("\n[Unreleased]:")[0].strip()
    if not body:
        raise ValueError(f"Missing or empty CHANGELOG.md section for {tag}")
    root = f"https://github.com/{repo}/blob/{tag}/"
    body = re.sub(r"\]\((?![a-zA-Z][\w+.-]*:)(?=[\w.-])", f"]({root}", body)
    return f"{body}\n\n[Install from PyPI](https://pypi.org/project/gem-dota/{version}/)\n"


def _gh(*args: str) -> str:
    return subprocess.check_output(["gh", "api", *args], text=True).strip()


def _stable_version(tag: str) -> tuple[int, ...] | None:
    match = _STABLE.fullmatch(tag)
    return tuple(map(int, match.groups())) if match else None


def publish(repo: str, tag: str, sha: str) -> None:
    """Create a release once, preserving drafts, published edits and newer versions."""
    if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+[a-zA-Z0-9.-]*", tag):
        raise ValueError(f"Invalid release tag {tag!r}")

    pages = json.loads(_gh("--paginate", "--slurp", f"repos/{repo}/releases?per_page=100"))
    releases = {r["tag_name"]: r for page in pages for r in page}
    if tag in releases:
        print(f"GitHub Release for {tag} already exists. Leaving it unchanged.")
        return

    if _gh(f"repos/{repo}/commits/refs%2Ftags%2F{tag}", "--jq", ".sha") != sha:
        raise ValueError(f"Tag {tag} no longer points to the published commit {sha}")

    notes = release_notes(repo, tag, Path("CHANGELOG.md").read_text(encoding="utf-8"))
    args = ["gh", "release", "create", tag, "--repo", repo, "--verify-tag", "--title", tag]
    current = _stable_version(tag)
    if current is None:
        args.append("--prerelease")
    elif any(
        (_stable_version(name) or ()) > current
        for name, release in releases.items()
        if not release["draft"] and not release["prerelease"]
    ):
        args.append("--latest=false")
    subprocess.run([*args, "--notes-file", "-"], input=notes, text=True, check=True)


if __name__ == "__main__":
    publish(
        os.environ["GITHUB_REPOSITORY"], os.environ["GITHUB_REF_NAME"], os.environ["GITHUB_SHA"]
    )
