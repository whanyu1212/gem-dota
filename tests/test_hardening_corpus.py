"""Unit tests for the GCS hardening corpus helpers, collector, and runner."""

from __future__ import annotations

import bz2
import hashlib
import io
import json
import subprocess
import sys
import urllib.error
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import pytest

import gem
from gem.results.models import ParsedMatch, ParsedPlayer
from gem.state.game_clock import GameClock, GamePause
from scripts import collect_hardening_corpus as collector, run_hardening_corpus as runner

_SCRIPTS_DIR = str(Path(__file__).resolve().parent.parent / "scripts")
if _SCRIPTS_DIR not in sys.path:
    sys.path.insert(0, _SCRIPTS_DIR)

import _hardening_gcs as gcs_mod  # noqa: E402


def test_windows_peak_rss(monkeypatch) -> None:
    process = SimpleNamespace(memory_info=lambda: SimpleNamespace(rss=512, peak_wset=2**21))
    monkeypatch.setitem(sys.modules, "resource", None)
    monkeypatch.setitem(sys.modules, "psutil", SimpleNamespace(Process=lambda: process))

    assert runner._current_peak_rss_mb() == 2.0


class FakeGcsClient(gcs_mod.GcsClient):
    """In-memory GCS fake keyed by full ``gs://`` URI."""

    def __init__(self, initial: dict[str, bytes] | None = None) -> None:
        super().__init__()
        self.objects: dict[str, bytes] = dict(initial or {})
        self.bucket_info: dict[str, Any] = {
            "location": "US-CENTRAL1",
            "storage_class": "STANDARD",
        }

    def check_access(self, bucket_uri: str) -> dict[str, Any]:
        gcs_mod.normalize_bucket_uri(bucket_uri)
        return dict(self.bucket_info)

    def exists(self, uri: str) -> bool:
        return uri in self.objects

    def download(self, uri: str, dest: Path) -> Path:
        if uri not in self.objects:
            raise gcs_mod.GcsError(f"missing object: {uri}")
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(self.objects[uri])
        return dest

    def upload(self, src: Path, uri: str) -> None:
        self.objects[uri] = src.read_bytes()

    def read_json(self, uri: str) -> Any:
        if uri not in self.objects:
            raise gcs_mod.GcsError(f"missing object: {uri}")
        return json.loads(self.objects[uri].decode("utf-8"))

    def write_json(self, uri: str, payload: Any) -> None:
        text = json.dumps(payload, indent=2, sort_keys=True) + "\n"
        self.objects[uri] = text.encode("utf-8")


class FakeOpenDotaClient(collector.OpenDotaClient):
    """In-memory OpenDota API fake."""

    def __init__(self, matches: dict[int, dict[str, Any]]) -> None:
        super().__init__(request_delay=0.0)
        self._matches = matches

    def fetch_match(self, match_id: int) -> dict[str, Any]:
        if match_id not in self._matches:
            raise collector.OpenDotaApiError(f"match {match_id} not found")
        return self._matches[match_id]


def _make_entry(
    match_id: int = 1001,
    *,
    source: str = "league-20208",
    tags: tuple[str, ...] = ("cm", "patch-61", "pro"),
    patch: int | None = 61,
    hero_ids: tuple[int, ...] = (1, 2, 3, 4, 5, 6, 7, 8, 9, 10),
    archive_bytes: bytes | None = None,
    dem_bytes: bytes | None = None,
    opendota_bytes: bytes | None = None,
    opendota_parsed: bool = True,
    item_keys: tuple[str, ...] = (),
) -> gcs_mod.CorpusEntry:
    raw_dem = dem_bytes if dem_bytes is not None else b"dem-payload"
    raw_archive = archive_bytes if archive_bytes is not None else bz2.compress(raw_dem)
    return gcs_mod.CorpusEntry(
        match_id=match_id,
        source=source,
        tags=tags,
        patch=patch,
        lobby_type=1 if "pro" in tags else 7,
        game_mode=23 if "turbo" in tags else (2 if "cm" in tags else 22),
        duration=2100,
        has_abandon="abandon" in tags,
        hero_ids=hero_ids,
        archive_object=f"matches/{match_id}.dem.bz2",
        opendota_object=f"matches/{match_id}.opendota.json",
        archive_size_bytes=len(raw_archive),
        archive_sha256=hashlib.sha256(raw_archive).hexdigest(),
        dem_size_bytes=len(raw_dem),
        dem_sha256=hashlib.sha256(raw_dem).hexdigest(),
        opendota_size_bytes=len(opendota_bytes) if opendota_bytes is not None else None,
        opendota_sha256=(
            hashlib.sha256(opendota_bytes).hexdigest() if opendota_bytes is not None else None
        ),
        opendota_parsed=opendota_parsed,
        fetched_at="2026-11-25T00:00:00Z",
        item_keys=item_keys,
    )


def _sample_parsed_match(match_id: int = 1001) -> ParsedMatch:
    players = [
        ParsedPlayer(
            player_id=slot,
            team=2 if slot < 5 else 3,
            hero_name=f"npc_dota_hero_hero_{slot}",
            kills=slot,
            deaths=1,
            assists=2,
            last_hits=50,
            denies=5,
            net_worth=10000,
            hero_damage=5000,
            tower_damage=500,
            hero_healing=0,
            game_times_min=[0, 60],
            gold_t_min=[0, 500],
            xp_t_min=[0, 400],
            lh_t_min=[0, 5],
            dn_t_min=[0, 1],
        )
        for slot in range(10)
    ]
    return ParsedMatch(
        match_id=match_id,
        game_start_tick=900,
        game_end_tick=2700,
        radiant_win=True,
        radiant_score=10,
        dire_score=5,
        players=players,
        game_clock=GameClock(game_start_tick=900, pauses=()),
    )


def _sample_opendota_payload(
    match_id: int = 1001,
    *,
    lobby_type: int = 1,
    game_mode: int = 2,
    duration: int = 2100,
    patch: int = 61,
    leaver_status: int = 0,
    replay_url: str | None = "http://replay.example/1001.dem.bz2",
) -> dict[str, Any]:
    players = [
        {
            "player_slot": i if i < 5 else 128 + (i - 5),
            "hero_id": i + 1,
            "kills": i,
            "deaths": 1,
            "assists": 2,
            "leaver_status": leaver_status if i == 0 else 0,
            "gold_t": [0, 500],
            "xp_t": [0, 400],
            "lh_t": [0, 5],
            "dn_t": [0, 1],
            "times": [0, 60],
        }
        for i in range(10)
    ]
    payload: dict[str, Any] = {
        "match_id": match_id,
        "duration": duration,
        "lobby_type": lobby_type,
        "game_mode": game_mode,
        "patch": patch,
        "radiant_score": 10,
        "dire_score": 5,
        "radiant_gold_adv": [0, 100],
        "players": players,
    }
    if replay_url is not None:
        payload["replay_url"] = replay_url
    return payload


class TestGcsHelpers:
    @pytest.mark.parametrize(
        ("raw", "expected", "expected_root"),
        [
            ("my-bucket", "gs://my-bucket", "gs://my-bucket"),
            ("gs://my-bucket/", "gs://my-bucket", "gs://my-bucket"),
            ("gs://my-bucket/prefix/sub/", "gs://my-bucket/prefix/sub", "gs://my-bucket"),
        ],
    )
    def test_normalize_valid_uris(self, raw: str, expected: str, expected_root: str) -> None:
        assert gcs_mod.normalize_bucket_uri(raw) == expected
        assert gcs_mod.bucket_root_uri(raw) == expected_root

    @pytest.mark.parametrize(
        "raw", ["", "   ", "s3://bucket", "https://bucket", "gs://a b", "gs://"]
    )
    def test_reject_invalid_uris(self, raw: str) -> None:
        with pytest.raises(ValueError):
            gcs_mod.normalize_bucket_uri(raw)

    def test_resolve_bucket_uses_env_fallback(self, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.setenv(gcs_mod.CORPUS_BUCKET_ENV, "gem-test-bucket/")
        assert gcs_mod.resolve_bucket(None) == "gs://gem-test-bucket"
        assert gcs_mod.resolve_bucket("gs://override") == "gs://override"

    def test_resolve_bucket_raises_when_unset(self, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.delenv(gcs_mod.CORPUS_BUCKET_ENV, raising=False)
        with pytest.raises(ValueError, match="GEM_CORPUS_BUCKET"):
            gcs_mod.resolve_bucket(None)

    def test_gcs_client_ignores_stderr_warnings_on_json(
        self, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        def fake_run(cmd: list[str], **kwargs: Any) -> subprocess.CompletedProcess[str]:
            return subprocess.CompletedProcess(
                cmd,
                returncode=0,
                stdout='{"location": "US-CENTRAL1"}',
                stderr="FutureWarning: Python 3.11 warning\n",
            )

        monkeypatch.setattr(subprocess, "run", fake_run)
        client = gcs_mod.GcsClient()
        assert client.check_access("gs://my-bucket/sub") == {"location": "US-CENTRAL1"}

    def test_gcs_client_sets_safe_transfer_env(self, monkeypatch: pytest.MonkeyPatch) -> None:
        captured_env: dict[str, str] = {}

        def fake_run(cmd: list[str], **kwargs: Any) -> subprocess.CompletedProcess[str]:
            captured_env.update(kwargs.get("env") or {})
            return subprocess.CompletedProcess(cmd, 0, stdout="{}", stderr="")

        monkeypatch.delenv("CLOUDSDK_STORAGE_PARALLEL_COMPOSITE_UPLOAD_ENABLED", raising=False)
        monkeypatch.delenv("CLOUDSDK_STORAGE_SLICED_OBJECT_DOWNLOAD_THRESHOLD", raising=False)
        monkeypatch.setattr(subprocess, "run", fake_run)
        gcs_mod.GcsClient().check_access("gs://my-bucket")
        assert captured_env["CLOUDSDK_STORAGE_PARALLEL_COMPOSITE_UPLOAD_ENABLED"] == "False"
        assert captured_env["CLOUDSDK_STORAGE_SLICED_OBJECT_DOWNLOAD_THRESHOLD"] == "0"

    def test_parallel_composite_uploads_and_timeout_validation(
        self, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        captured_env: dict[str, str] = {}
        captured_timeouts: list[Any] = []

        def fake_run(cmd: list[str], **kwargs: Any) -> subprocess.CompletedProcess[str]:
            captured_env.update(kwargs.get("env") or {})
            captured_timeouts.append(kwargs.get("timeout"))
            return subprocess.CompletedProcess(cmd, 0, stdout="{}", stderr="")

        assert gcs_mod.GcsClient().timeout == gcs_mod.DEFAULT_GCS_TIMEOUT
        with pytest.raises(ValueError, match="timeout"):
            gcs_mod.GcsClient(timeout=0)

        monkeypatch.setenv("CLOUDSDK_STORAGE_PARALLEL_COMPOSITE_UPLOAD_ENABLED", "False")
        monkeypatch.setattr(subprocess, "run", fake_run)
        gcs_mod.GcsClient(timeout=1200, parallel_composite_uploads=True).check_access(
            "gs://my-bucket"
        )
        assert captured_env["CLOUDSDK_STORAGE_PARALLEL_COMPOSITE_UPLOAD_ENABLED"] == "True"
        assert captured_timeouts == [1200]

    def test_gcs_client_exists_distinguishes_missing_from_error(
        self, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        responses = iter(
            [
                subprocess.CompletedProcess([], 0, stdout="gs://b/a\n", stderr=""),
                subprocess.CompletedProcess([], 1, stdout="", stderr="ERROR: matched no objects."),
                subprocess.CompletedProcess(
                    [], 1, stdout="", stderr="ERROR: 403 permission denied"
                ),
            ]
        )
        monkeypatch.setattr(subprocess, "run", lambda *args, **kwargs: next(responses))
        client = gcs_mod.GcsClient()

        assert client.exists("gs://b/a") is True
        assert client.exists("gs://b/missing") is False
        with pytest.raises(gcs_mod.GcsError, match="403 permission denied"):
            client.exists("gs://b/forbidden")

    def test_gcs_client_download_cleans_up_temp_on_failure(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        def fake_run(cmd: list[str], **kwargs: Any) -> subprocess.CompletedProcess[str]:
            return subprocess.CompletedProcess(cmd, 1, stdout="", stderr="network reset")

        monkeypatch.setattr(subprocess, "run", fake_run)
        dest = tmp_path / "out.dem.bz2"
        with pytest.raises(gcs_mod.GcsError, match="network reset"):
            gcs_mod.GcsClient().download("gs://b/out.dem.bz2", dest)
        assert not dest.exists()
        assert list(tmp_path.iterdir()) == []


class TestCorpusIndex:
    def test_roundtrip_upsert_and_filters(self) -> None:
        pro = _make_entry(200, tags=("cm", "patch-61", "pro"), patch=61, hero_ids=(1, 2))
        ranked = _make_entry(100, tags=("ap", "patch-61", "ranked"), patch=61, hero_ids=(2, 3))
        turbo = _make_entry(
            300,
            tags=("patch-61", "smoke-only", "turbo"),
            patch=61,
            hero_ids=(4,),
            opendota_parsed=True,
        )

        index = gcs_mod.CorpusIndex().upsert(pro).upsert(ranked).upsert(turbo)
        reloaded = gcs_mod.CorpusIndex.from_dict(index.to_dict())

        assert [e.match_id for e in reloaded.matches] == [100, 200, 300]
        assert reloaded.covered_hero_ids() == {1, 2, 3, 4}
        assert pro.parity_eligible is True
        assert turbo.parity_eligible is False

        assert [e.match_id for e in reloaded.filter_entries(tags=["ranked"])] == [100]
        assert [e.match_id for e in reloaded.filter_entries(exclude_tags=["smoke-only"])] == [
            100,
            200,
        ]
        assert [e.match_id for e in reloaded.filter_entries(limit=2)] == [100, 200]

    def test_rejects_bad_schema_version(self) -> None:
        with pytest.raises(gcs_mod.CorpusIndexError, match="schema_version"):
            gcs_mod.CorpusIndex.from_dict({"schema_version": 99, "matches": []})

    def test_item_keys_roundtrip_and_counts(self) -> None:
        first = _make_entry(101, item_keys=("skypiercer", "balmhook", "skypiercer"))
        second = _make_entry(102, item_keys=("skypiercer", "helm_of_the_hivemind"))
        index = gcs_mod.CorpusIndex().upsert(first).upsert(second)
        assert index.item_key_counts() == {
            "balmhook": 1,
            "skypiercer": 2,
            "helm_of_the_hivemind": 1,
        }
        payload = index.to_dict()
        # Simulate a legacy index entry without item_keys.
        legacy_dict = dict(payload["matches"][1])
        legacy_dict.pop("item_keys")
        legacy_dict["match_id"] = 103
        payload["matches"].append(legacy_dict)

        reloaded = gcs_mod.CorpusIndex.from_dict(payload)
        assert reloaded.by_match_id[101].item_keys == ("balmhook", "skypiercer")
        assert reloaded.by_match_id[103].item_keys == ()
        assert reloaded.covered_item_keys() == {"balmhook", "skypiercer", "helm_of_the_hivemind"}
        assert reloaded.item_key_counts() == {
            "balmhook": 1,
            "skypiercer": 2,
            "helm_of_the_hivemind": 1,
        }

        bad_payload = index.to_dict()
        bad_payload["matches"][0]["item_keys"] = ["ok", ""]
        with pytest.raises(gcs_mod.CorpusIndexError, match="item_keys"):
            gcs_mod.CorpusIndex.from_dict(bad_payload)


class TestCollector:
    @pytest.mark.parametrize(
        ("lobby_type", "game_mode", "duration", "leaver_status", "expected_subset"),
        [
            (1, 2, 1200, 0, {"pro", "cm", "short", "patch-61"}),
            (7, 22, 4000, 2, {"ranked", "ap", "long", "abandon", "patch-61"}),
            (0, 23, 1600, 0, {"unranked", "turbo", "smoke-only", "patch-61"}),
        ],
    )
    def test_derive_match_tags(
        self,
        lobby_type: int,
        game_mode: int,
        duration: int,
        leaver_status: int,
        expected_subset: set[str],
    ) -> None:
        payload = _sample_opendota_payload(
            lobby_type=lobby_type,
            game_mode=game_mode,
            duration=duration,
            leaver_status=leaver_status,
        )
        tags = set(collector.derive_match_tags(payload))
        assert expected_subset.issubset(tags)

    def test_greedy_selection_maximizes_heroes_and_extremes(self) -> None:
        pool = [
            collector.CandidateMatch(
                1, "s", (), duration=1000, lobby_type=7, game_mode=22, hero_ids=(1, 2)
            ),
            collector.CandidateMatch(
                2, "s", (), duration=4500, lobby_type=7, game_mode=22, hero_ids=(1, 3)
            ),
            collector.CandidateMatch(
                3,
                "s",
                (),
                duration=2200,
                lobby_type=7,
                game_mode=22,
                hero_ids=(4, 5),
                has_abandon=True,
            ),
            collector.CandidateMatch(
                4, "s", (), duration=2100, lobby_type=7, game_mode=22, hero_ids=(1, 2)
            ),
            collector.CandidateMatch(
                5, "s", (), duration=2000, lobby_type=7, game_mode=22, hero_ids=(6, 7, 8)
            ),
        ]
        chosen = collector.select_diverse_candidates(
            pool,
            limit=4,
            existing_match_ids={999},
            covered_heroes={1},
        )
        # Picks shortest (1), longest (2), abandon (3), then highest unseen hero count (5 over 4).
        assert [c.match_id for c in chosen] == [1, 2, 3, 5]

    def test_collect_match_verifies_and_uploads(self) -> None:
        dem_bytes = b"PBDEMS2\x00test-replay-bytes"
        archive_bytes = bz2.compress(dem_bytes)
        gcs = FakeGcsClient()
        opendota = FakeOpenDotaClient(
            {1001: _sample_opendota_payload(1001, lobby_type=7, game_mode=22)}
        )
        candidate = collector.CandidateMatch(
            1001, "ranked-ap", ("ranked", "ap"), 2100, 7, 22, (1, 2, 3)
        )

        outcome = collector.collect_match(
            candidate,
            bucket_uri="gs://my-bucket",
            gcs=gcs,
            opendota=opendota,
            existing_index=gcs_mod.CorpusIndex(),
            archive_downloader=lambda _url: archive_bytes,
        )

        assert outcome.status == "uploaded"
        assert outcome.entry is not None
        assert outcome.entry.archive_sha256 == hashlib.sha256(archive_bytes).hexdigest()
        assert outcome.entry.dem_sha256 == hashlib.sha256(dem_bytes).hexdigest()
        assert "gs://my-bucket/corpus/matches/1001.dem.bz2" in gcs.objects
        uploaded_od = gcs.objects["gs://my-bucket/corpus/matches/1001.opendota.json"]
        assert outcome.entry.opendota_size_bytes == len(uploaded_od)
        assert outcome.entry.opendota_sha256 == hashlib.sha256(uploaded_od).hexdigest()

    def test_collect_match_handles_corrupt_archive_without_crashing(self) -> None:
        gcs = FakeGcsClient()
        opendota = FakeOpenDotaClient({1002: _sample_opendota_payload(1002)})
        candidate = collector.CandidateMatch(1002, "manual", (), None, None, None, ())

        outcome = collector.collect_match(
            candidate,
            bucket_uri="gs://my-bucket",
            gcs=gcs,
            opendota=opendota,
            existing_index=gcs_mod.CorpusIndex(),
            archive_downloader=lambda _url: b"not-a-valid-archive",
        )

        assert outcome.status == "failed"
        assert "decompression failed" in outcome.detail
        assert gcs.objects == {}

    def test_api_key_never_leaks_in_http_error(self, monkeypatch: pytest.MonkeyPatch) -> None:
        def fail_urlopen(req: Any, **kwargs: Any) -> Any:
            raise urllib.error.HTTPError(
                req.full_url,
                404,
                "Not Found",
                hdrs=None,
                fp=io.BytesIO(b""),  # type: ignore[arg-type]
            )

        monkeypatch.setattr(collector.urllib.request, "urlopen", fail_urlopen)
        client = collector.OpenDotaClient(
            api_key="super-secret-token", request_delay=0.0, max_retries=0
        )
        with pytest.raises(collector.OpenDotaApiError) as exc_info:
            client.fetch_match(12345)
        assert "super-secret-token" not in str(exc_info.value)

    def test_mirror_manifest_checks_decompressed_sha(self, tmp_path: Path) -> None:
        dem_bytes = b"verified-dem-content"
        archive_bytes = bz2.compress(dem_bytes)
        manifest_path = tmp_path / "manifest.json"
        manifest_path.write_text(
            json.dumps(
                {
                    "schema_version": 2,
                    "matches": [
                        {
                            "match_id": 5001,
                            "name": "active-one",
                            "dem": "5001.dem",
                            "status": "active",
                            "tier": "canonical",
                            "capabilities": ["short-match"],
                            "replay_url": "http://replay.example/5001.dem.bz2",
                            "artifact_url": None,
                            "dem_size_bytes": len(dem_bytes),
                            "dem_sha256": hashlib.sha256(dem_bytes).hexdigest(),
                            "replaced_by": None,
                        }
                    ],
                }
            ),
            encoding="utf-8",
        )
        gcs = FakeGcsClient()
        outcomes = collector.mirror_manifest_fixtures(
            bucket_uri="gs://my-bucket",
            gcs=gcs,
            manifest_path=manifest_path,
            archive_downloader=lambda _url: archive_bytes,
        )
        assert len(outcomes) == 1
        assert outcomes[0].status == "uploaded"
        assert gcs.objects["gs://my-bucket/fixtures/5001.dem.bz2"] == archive_bytes

        # Second call skips because object already exists in GCS.
        second = collector.mirror_manifest_fixtures(
            bucket_uri="gs://my-bucket",
            gcs=gcs,
            manifest_path=manifest_path,
            archive_downloader=lambda _url: b"should-not-be-called",
        )
        assert second[0].status == "skipped"

    def test_discover_parsed_public_matches_classifies_modes(
        self, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        client = collector.OpenDotaClient(request_delay=0.0)
        responses = iter(
            [
                [{"match_id": 500}, {"match_id": 499}, {"match_id": 498}],
                {
                    "rows": [
                        {
                            "match_id": 500,
                            "duration": 2100,
                            "lobby_type": 7,
                            "game_mode": 22,
                            "radiant_team": [1, 2],
                            "dire_team": [3, 4],
                        },
                        {
                            "match_id": 499,
                            "duration": 1400,
                            "lobby_type": 0,
                            "game_mode": 23,
                            "radiant_team": [5],
                            "dire_team": [6],
                        },
                        {
                            "match_id": 498,
                            "duration": 1500,
                            "lobby_type": 4,
                            "game_mode": 1,
                            "radiant_team": [7],
                            "dire_team": [8],
                        },
                    ]
                },
            ]
        )
        monkeypatch.setattr(client, "get_json", lambda _url: next(responses))
        found = client.discover_parsed_public_matches(pages=1)
        assert [(c.match_id, c.source, c.tags, c.hero_ids) for c in found] == [
            (500, "ranked-ap", ("ranked", "ap"), (1, 2, 3, 4)),
            (499, "turbo", ("turbo", "smoke-only"), (5, 6)),
        ]

    def test_collector_main_check_bucket_and_dry_run(
        self, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
    ) -> None:
        fake_gcs = FakeGcsClient()
        monkeypatch.setattr(collector, "GcsClient", lambda *_args, **_kwargs: fake_gcs)

        assert collector.main(["--bucket", "gs://my-bucket", "--check-bucket"]) == 0
        assert "GCS OK: gs://my-bucket" in capsys.readouterr().out

        fake_od = FakeOpenDotaClient({})
        monkeypatch.setattr(
            fake_od,
            "discover_league_matches",
            lambda _league_id: [
                collector.CandidateMatch(10, "league-20208", ("pro", "cm"), 1800, 1, 2, (1, 2, 3))
            ],
        )
        monkeypatch.setattr(collector, "OpenDotaClient", lambda **_kwargs: fake_od)

        assert (
            collector.main(
                [
                    "--bucket",
                    "gs://my-bucket",
                    "--league",
                    "20208",
                    "--league-limit",
                    "5",
                    "--dry-run",
                ]
            )
            == 0
        )
        out = capsys.readouterr().out
        assert "Selected 1 match(es)" in out
        assert "Hero coverage: 0 existing -> 3 (+3 new)" in out

    def test_normalize_item_keys(self) -> None:
        assert collector.normalize_item_keys(
            ["item_Skypiercer", " helm_of_the_hivemind ", "skypiercer"]
        ) == ("skypiercer", "helm_of_the_hivemind")
        for bad in ("", "not_a_real_dota_item_xyz", "skypiercer'; DROP TABLE matches;--"):
            with pytest.raises(ValueError, match="Unknown item key"):
                collector.normalize_item_keys([bad])

    def test_payload_item_keys_all_sources(self) -> None:
        payload = _sample_opendota_payload(1010)
        payload["players"][0].update(
            {
                "item_0": 1948,  # skypiercer
                "backpack_0": 1946,  # starforge
                "item_neutral": 1911,  # helm_of_the_hivemind
                "item_neutral2": 1882,  # vile_phial
                "purchase_log": [{"key": "item_bloodslinger", "time": 200}],
                "purchase": {"ristuls_devotion": 1, "blink": 0},
                "item_uses": {"horn_of_battle_greater": 1, "tpscroll": 0},
                "neutral_item_history": [
                    {
                        "item_neutral": "item_balmhook",
                        "item_neutral_enhancement": "enhancement_alert",
                    }
                ],
            }
        )
        assert collector.payload_item_keys(payload) == (
            "balmhook",
            "bloodslinger",
            "enhancement_alert",
            "helm_of_the_hivemind",
            "horn_of_battle_greater",
            "ristuls_devotion",
            "skypiercer",
            "starforge",
            "vile_phial",
        )

    def test_discover_item_matches_sql_and_rows(self, monkeypatch: pytest.MonkeyPatch) -> None:
        client = collector.OpenDotaClient(request_delay=0.0)
        captured_sql: list[str] = []

        def fake_explorer(sql: str) -> list[dict[str, Any]]:
            captured_sql.append(sql)
            return [
                {
                    "match_id": 9111100243,
                    "duration": 3200,
                    "game_mode": 2,
                    "lobby_type": 1,
                    "hero_ids": [1, 2, 3],
                    "has_abandon": False,
                    "matched_items": ["skypiercer", "helm_of_the_hivemind"],
                }
            ]

        monkeypatch.setattr(client, "explorer_query", fake_explorer)
        found = client.discover_item_matches(["helm_of_the_hivemind", "item_skypiercer"], days=10)
        assert len(captured_sql) == 1
        sql = captured_sql[0]
        assert "pm.purchase::jsonb ? k" in sql
        assert "pm.item_uses::jsonb ? k" in sql
        assert "pm.neutral_item_history" in sql
        assert "WHEN 1911 THEN 'helm_of_the_hivemind'" in sql
        assert "WHEN 1948 THEN 'skypiercer'" in sql
        assert "DISTINCT pm.hero_id" in sql
        assert "INTERVAL '10 days'" in sql
        assert "ROW_NUMBER() OVER (PARTITION BY item" in sql
        assert len(found) == 1
        assert found[0].source == "item-search"
        assert found[0].item_keys == ("helm_of_the_hivemind", "skypiercer")

        assert client.discover_item_matches([]) == []
        with pytest.raises(ValueError, match="days"):
            client.discover_item_matches(["skypiercer"], days=0)
        with pytest.raises(ValueError, match="limit"):
            client.discover_item_matches(["skypiercer"], limit=0)

    def test_greedy_selection_targets_missing_items(self) -> None:
        pool = [
            collector.CandidateMatch(
                10,
                "item-search",
                ("pro", "cm"),
                2000,
                1,
                2,
                (1, 2, 3),
                item_keys=("bloodslinger",),
            ),
            collector.CandidateMatch(
                20,
                "item-search",
                ("pro", "cm"),
                2100,
                1,
                2,
                (4,),
                item_keys=("helm_of_the_hivemind", "skypiercer"),
            ),
            collector.CandidateMatch(
                30,
                "item-search",
                ("pro", "cm"),
                1900,
                1,
                2,
                (5, 6),
                item_keys=("helm_of_the_hivemind",),
            ),
        ]
        # bloodslinger already meets min_item_matches=1; helm_of_the_hivemind and skypiercer need 1.
        chosen = collector.select_diverse_candidates(
            pool,
            limit=1,
            include_extremes=False,
            target_items={"bloodslinger", "helm_of_the_hivemind", "skypiercer"},
            existing_item_counts={"bloodslinger": 3},
            min_item_matches=1,
        )
        assert [c.match_id for c in chosen] == [20]

        # When both cover the same 1 needed item, tie breaks on unseen heroes (5,6 > 4).
        chosen_tie = collector.select_diverse_candidates(
            [pool[1], pool[2]],
            limit=1,
            include_extremes=False,
            target_items={"helm_of_the_hivemind"},
            existing_item_counts={},
            min_item_matches=1,
        )
        assert [c.match_id for c in chosen_tie] == [30]

        # Stops once all target items meet min_item_matches even when limit is larger.
        chosen_stop = collector.select_diverse_candidates(
            pool,
            limit=10,
            include_extremes=False,
            target_items={"helm_of_the_hivemind", "skypiercer"},
            existing_item_counts={},
            min_item_matches=1,
        )
        assert [c.match_id for c in chosen_stop] == [20]

        # Returns empty when all target items are already satisfied.
        assert (
            collector.select_diverse_candidates(
                pool,
                limit=5,
                include_extremes=False,
                target_items={"helm_of_the_hivemind"},
                existing_item_counts={"helm_of_the_hivemind": 1},
                min_item_matches=1,
            )
            == []
        )

        with pytest.raises(ValueError, match="min_item_matches"):
            collector.select_diverse_candidates(pool, limit=1, min_item_matches=0)

    def test_collect_match_records_item_keys(self) -> None:
        dem_bytes = b"PBDEMS2\x00test-replay-bytes"
        archive_bytes = bz2.compress(dem_bytes)
        payload = _sample_opendota_payload(1005)
        payload["players"][0]["item_neutral"] = 1911  # helm_of_the_hivemind
        gcs = FakeGcsClient()
        opendota = FakeOpenDotaClient({1005: payload})
        candidate = collector.CandidateMatch(1005, "item-search", ("pro", "cm"), 2100, 1, 2, (1,))

        outcome = collector.collect_match(
            candidate,
            bucket_uri="gs://my-bucket",
            gcs=gcs,
            opendota=opendota,
            existing_index=gcs_mod.CorpusIndex(),
            archive_downloader=lambda _url: archive_bytes,
        )
        assert outcome.status == "uploaded"
        assert outcome.entry is not None
        assert outcome.entry.item_keys == ("helm_of_the_hivemind",)

    def test_backfill_index_items_uses_cache_and_gcs(self, tmp_path: Path) -> None:
        cached_od = _sample_opendota_payload(1001)
        cached_od["players"][0]["item_0"] = 1948  # skypiercer
        remote_od = _sample_opendota_payload(1002)
        remote_od["players"][0]["item_neutral"] = 1911  # helm_of_the_hivemind

        local_od_path = tmp_path / "corpus" / "matches" / "1001.opendota.json"
        local_od_path.parent.mkdir(parents=True)
        local_od_path.write_text(json.dumps(cached_od), encoding="utf-8")

        e1 = _make_entry(1001)
        e2 = _make_entry(1002)
        e3 = _make_entry(1003, item_keys=("balmhook",))
        initial_index = gcs_mod.CorpusIndex(matches=(e1, e2, e3))
        gcs = FakeGcsClient(
            {
                "gs://my-bucket/corpus/matches/1002.opendota.json": json.dumps(remote_od).encode(
                    "utf-8"
                ),
            }
        )

        # Dry run computes updates without writing corpus/index.json.
        dry_index, dry_count = collector.backfill_index_items(
            index=initial_index,
            bucket_uri="gs://my-bucket",
            gcs=gcs,
            cache_dir=tmp_path,
            dry_run=True,
        )
        assert dry_count == 2
        assert "gs://my-bucket/corpus/index.json" not in gcs.objects
        assert dry_index.by_match_id[1001].item_keys == ("skypiercer",)
        assert dry_index.by_match_id[1002].item_keys == ("helm_of_the_hivemind",)
        assert dry_index.by_match_id[1003].item_keys == ("balmhook",)

        # Live backfill writes corpus/index.json without touching .dem.bz2 objects.
        updated_index, count = collector.backfill_index_items(
            index=initial_index,
            bucket_uri="gs://my-bucket",
            gcs=gcs,
            cache_dir=tmp_path,
        )
        assert count == 2
        assert "gs://my-bucket/corpus/index.json" in gcs.objects
        reloaded = gcs_mod.CorpusIndex.from_dict(gcs.read_json("gs://my-bucket/corpus/index.json"))
        assert reloaded == updated_index

        # Stale/unparsed or corrupt local cache must fall back to GCS OpenDota JSON.
        stale_od = _sample_opendota_payload(1004)
        stale_od.pop("radiant_gold_adv")
        fresh_od = _sample_opendota_payload(1004)
        fresh_od["players"][0]["purchase"] = {"caduceus": 1}
        stale_path = tmp_path / "corpus" / "matches" / "1004.opendota.json"
        stale_path.write_text(json.dumps(stale_od), encoding="utf-8")
        corrupt_path = tmp_path / "corpus" / "matches" / "1005.opendota.json"
        corrupt_path.write_text("{corrupt", encoding="utf-8")
        fresh_1005 = _sample_opendota_payload(1005)
        fresh_1005["players"][0]["purchase"] = {"starforge": 1}

        e4 = _make_entry(1004, opendota_parsed=True)
        e5 = _make_entry(
            1005,
            opendota_bytes=json.dumps(fresh_1005).encode("utf-8"),
            opendota_parsed=True,
        )
        fallback_gcs = FakeGcsClient(
            {
                "gs://my-bucket/corpus/matches/1004.opendota.json": json.dumps(fresh_od).encode(
                    "utf-8"
                ),
                "gs://my-bucket/corpus/matches/1005.opendota.json": json.dumps(fresh_1005).encode(
                    "utf-8"
                ),
            }
        )
        fallback_index, fallback_count = collector.backfill_index_items(
            index=gcs_mod.CorpusIndex(matches=(e4, e5)),
            bucket_uri="gs://my-bucket",
            gcs=fallback_gcs,
            cache_dir=tmp_path,
        )
        assert fallback_count == 2
        assert fallback_index.by_match_id[1004].item_keys == ("caduceus",)
        assert fallback_index.by_match_id[1005].item_keys == ("starforge",)

    def test_collector_main_item_dry_run(
        self, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
    ) -> None:
        existing_entry = _make_entry(1001, item_keys=("skypiercer",))
        fake_gcs = FakeGcsClient(
            {
                "gs://my-bucket/corpus/index.json": json.dumps(
                    gcs_mod.CorpusIndex(matches=(existing_entry,)).to_dict()
                ).encode("utf-8")
            }
        )
        monkeypatch.setattr(collector, "GcsClient", lambda *_args, **_kwargs: fake_gcs)

        seen_queries: list[tuple[str, ...]] = []
        fake_od = FakeOpenDotaClient({})

        def fake_discover(keys: Any, days: int = 14) -> list[collector.CandidateMatch]:
            seen_queries.append(tuple(keys))
            return [
                collector.CandidateMatch(
                    2002,
                    "item-search",
                    ("pro", "cm"),
                    2400,
                    1,
                    2,
                    (11, 12),
                    item_keys=("helm_of_the_hivemind", "skypiercer"),
                )
            ]

        monkeypatch.setattr(fake_od, "discover_item_matches", fake_discover)
        monkeypatch.setattr(collector, "OpenDotaClient", lambda **_kwargs: fake_od)

        rc = collector.main(
            [
                "--bucket",
                "gs://my-bucket",
                "--item",
                "helm_of_the_hivemind",
                "--item",
                "skypiercer",
                "--dry-run",
            ]
        )
        assert rc == 0
        # Only queries for items still below min_item_matches (skypiercer already has 1).
        assert seen_queries == [("helm_of_the_hivemind",)]
        out = capsys.readouterr().out
        assert "Selected 1 match(es) (item-search=1)" in out
        assert "Target item coverage: helm_of_the_hivemind 0->1, skypiercer 1->2" in out
        assert "items=helm_of_the_hivemind,skypiercer" in out

        # When all requested items already meet min_item_matches, Explorer is skipped.
        seen_queries.clear()
        rc_satisfied = collector.main(
            [
                "--bucket",
                "gs://my-bucket",
                "--item",
                "skypiercer",
                "--min-item-matches",
                "1",
                "--dry-run",
            ]
        )
        assert rc_satisfied == 0
        assert seen_queries == []
        assert "Selected 0 match(es)" in capsys.readouterr().out

    def test_collector_main_backfill_and_arg_validation(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        od_payload = _sample_opendota_payload(1001)
        od_payload["players"][0]["item_neutral"] = 1911  # helm_of_the_hivemind
        initial_index = gcs_mod.CorpusIndex(matches=(_make_entry(1001),))
        index_bytes = json.dumps(initial_index.to_dict()).encode("utf-8")

        fake_gcs = FakeGcsClient(
            {
                "gs://my-bucket/corpus/index.json": index_bytes,
                "gs://my-bucket/corpus/matches/1001.opendota.json": json.dumps(od_payload).encode(
                    "utf-8"
                ),
            }
        )
        monkeypatch.setattr(collector, "GcsClient", lambda *_args, **_kwargs: fake_gcs)

        # Invalid --item must fail before --backfill-items mutates corpus/index.json.
        assert (
            collector.main(
                [
                    "--bucket",
                    "gs://my-bucket",
                    "--backfill-items",
                    "--item",
                    "not_a_real_item",
                ]
            )
            == 1
        )
        assert fake_gcs.objects["gs://my-bucket/corpus/index.json"] == index_bytes

        # Standalone --backfill-items writes updated index.json without touching .dem.bz2.
        assert (
            collector.main(
                [
                    "--bucket",
                    "gs://my-bucket",
                    "--backfill-items",
                    "--cache-dir",
                    str(tmp_path),
                ]
            )
            == 0
        )
        reloaded = gcs_mod.CorpusIndex.from_dict(
            fake_gcs.read_json("gs://my-bucket/corpus/index.json")
        )
        assert reloaded.by_match_id[1001].item_keys == ("helm_of_the_hivemind",)

    def test_download_raw_archive_enforces_wall_clock_cap(
        self, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        class _FakeSocket:
            def __init__(self) -> None:
                self.timeouts: list[float] = []

            def settimeout(self, value: float) -> None:
                self.timeouts.append(value)

        class _FakeResponse:
            def __init__(self, chunks: list[bytes]) -> None:
                self._chunks = iter(chunks)
                self.read_called = False
                self._sock = _FakeSocket()
                self.fp = type("_FP", (), {"raw": type("_Raw", (), {"_sock": self._sock})()})()

            def read1(self, _n: int = -1) -> bytes:
                return next(self._chunks, b"")

            def read(self, _n: int = -1) -> bytes:
                self.read_called = True
                return next(self._chunks, b"")

            def __enter__(self) -> _FakeResponse:
                return self

            def __exit__(self, *_args: object) -> None:
                return None

        # Normal multi-chunk download uses read1, clamps socket timeout, and succeeds.
        ticks = iter([0.0, 1.0, 2.0, 7.0, 8.0, 9.0])
        resp_ok = _FakeResponse([b"abc", b"def"])
        monkeypatch.setattr(collector.time, "monotonic", lambda: next(ticks))
        monkeypatch.setattr(collector.urllib.request, "urlopen", lambda *_a, **_kw: resp_ok)
        assert (
            collector.download_raw_archive(
                "http://replay.example/1.dem.bz2", timeout=30, max_seconds=10, chunk_size=3
            )
            == b"abcdef"
        )
        assert resp_ok.read_called is False
        assert resp_ok._sock.timeouts == [9.0, 3.0, 1.0]

        # EOF arriving after deadline still returns the already-complete download.
        now = [0.0]

        class _TickingEofResponse(_FakeResponse):
            def read1(self, n: int = -1) -> bytes:
                chunk = super().read1(n)
                now[0] = 2.0 if chunk else 11.0
                return chunk

        monkeypatch.setattr(collector.time, "monotonic", lambda: now[0])
        monkeypatch.setattr(
            collector.urllib.request, "urlopen", lambda *_a, **_kw: _TickingEofResponse([b"full"])
        )
        assert (
            collector.download_raw_archive(
                "http://replay.example/1.dem.bz2", timeout=30, max_seconds=10, chunk_size=4
            )
            == b"full"
        )

        # Exceeding max_seconds after a non-empty chunk raises TimeoutError mid-stream.
        slow_ticks = iter([0.0, 1.0, 12.0])
        monkeypatch.setattr(collector.time, "monotonic", lambda: next(slow_ticks))
        monkeypatch.setattr(
            collector.urllib.request,
            "urlopen",
            lambda *_a, **_kw: _FakeResponse([b"abc", b"def"]),
        )
        with pytest.raises(TimeoutError, match="wall-clock limit"):
            collector.download_raw_archive(
                "http://replay.example/1.dem.bz2", timeout=30, max_seconds=10, chunk_size=3
            )

        # max_seconds=None disables the wall-clock cap.
        monkeypatch.setattr(
            collector.time,
            "monotonic",
            lambda: (_ for _ in ()).throw(AssertionError("monotonic should not be called")),
        )
        monkeypatch.setattr(
            collector.urllib.request, "urlopen", lambda *_a, **_kw: _FakeResponse([b"ok"])
        )
        assert (
            collector.download_raw_archive(
                "http://replay.example/1.dem.bz2", timeout=30, max_seconds=None
            )
            == b"ok"
        )

        with pytest.raises(ValueError, match="timeout"):
            collector.download_raw_archive("http://replay.example/1.dem.bz2", timeout=0)
        with pytest.raises(ValueError, match="max_seconds"):
            collector.download_raw_archive("http://replay.example/1.dem.bz2", max_seconds=0)
        with pytest.raises(ValueError, match="chunk_size"):
            collector.download_raw_archive("http://replay.example/1.dem.bz2", chunk_size=0)

    def test_collector_main_forwards_timeout_and_upload_flags(
        self, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
    ) -> None:
        gcs_calls: list[dict[str, Any]] = []
        fake_gcs = FakeGcsClient()

        def fake_gcs_factory(**kwargs: Any) -> FakeGcsClient:
            gcs_calls.append(kwargs)
            return fake_gcs

        monkeypatch.setattr(collector, "GcsClient", fake_gcs_factory)
        assert collector.main(["--bucket", "gs://my-bucket", "--gcs-timeout", "0"]) == 1
        assert collector.main(["--bucket", "gs://my-bucket", "--download-timeout", "-1"]) == 1
        assert gcs_calls == []

        dem_bytes = b"PBDEMS2\x00test-replay-bytes"
        archive_bytes = bz2.compress(dem_bytes)
        fake_od = FakeOpenDotaClient(
            {
                1009: _sample_opendota_payload(1009),
                1010: _sample_opendota_payload(1010),
            }
        )
        monkeypatch.setattr(collector, "OpenDotaClient", lambda **_kwargs: fake_od)

        downloader_caps: list[int | None] = []
        orig_collect = collector.collect_match

        def spy_collect(candidate: Any, **kwargs: Any) -> collector.CollectionOutcome:
            dl = kwargs.get("archive_downloader")
            downloader_caps.append(getattr(dl, "keywords", {}).get("max_seconds"))
            kwargs["archive_downloader"] = lambda _url: archive_bytes
            return orig_collect(candidate, **kwargs)

        monkeypatch.setattr(collector, "collect_match", spy_collect)
        rc = collector.main(
            [
                "--bucket",
                "gs://my-bucket",
                "--match",
                "1009",
                "--gcs-timeout",
                "1200",
                "--parallel-uploads",
                "--download-timeout",
                "60",
            ]
        )
        assert rc == 0
        assert gcs_calls == [{"timeout": 1200, "parallel_composite_uploads": True}]
        assert downloader_caps == [60]
        assert "[1/1] Collecting 1009..." in capsys.readouterr().out

        rc_uncapped = collector.main(
            [
                "--bucket",
                "gs://my-bucket",
                "--match",
                "1010",
                "--download-timeout",
                "0",
            ]
        )
        assert rc_uncapped == 0
        assert downloader_caps == [60, None]


class TestRunner:
    def test_invariants_pass_on_clean_match_and_catch_violations(self) -> None:
        entry = _make_entry(1001)
        clean = _sample_parsed_match(1001)
        assert runner.check_match_invariants(clean, entry) == []

        broken = _sample_parsed_match(9999)
        broken.players[0].kills = -3
        broken.players[1].game_times_min = [60, 0]
        broken.game_clock = GameClock(game_start_tick=900, pauses=(GamePause(950, 900),))
        issues = runner.check_match_invariants(broken, entry)
        assert any("match_id mismatch" in issue for issue in issues)
        assert any("negative kills" in issue for issue in issues)
        assert any("non-monotonic game_times_min" in issue for issue in issues)

    def test_sync_corpus_entry_uses_cache_and_repairs_corruption(self, tmp_path: Path) -> None:
        dem_bytes = b"sample-dem"
        archive_bytes = bz2.compress(dem_bytes)
        stale_od = b'{"match_id": 1001}'
        fresh_od = b'{"match_id": 1001, "radiant_gold_adv": [0, 100]}'
        entry = _make_entry(
            1001,
            archive_bytes=archive_bytes,
            dem_bytes=dem_bytes,
            opendota_bytes=stale_od,
            opendota_parsed=False,
        )
        gcs = FakeGcsClient(
            {
                "gs://b/corpus/matches/1001.dem.bz2": archive_bytes,
                "gs://b/corpus/matches/1001.opendota.json": stale_od,
            }
        )
        corpus_dir = tmp_path / "corpus"

        archive_path, od_path = runner.sync_corpus_entry(
            entry, corpus_dir=corpus_dir, bucket_uri="gs://b", gcs=gcs
        )
        assert archive_path.read_bytes() == archive_bytes
        assert od_path.read_bytes() == stale_od

        # Corrupt local archive cache and verify sync re-downloads cleanly.
        archive_path.write_bytes(b"corrupted")
        runner.sync_corpus_entry(entry, corpus_dir=corpus_dir, bucket_uri="gs://b", gcs=gcs)
        assert archive_path.read_bytes() == archive_bytes

        # Re-collecting with --force updates GCS JSON + index metadata -> cache refreshes.
        gcs.objects["gs://b/corpus/matches/1001.opendota.json"] = fresh_od
        refreshed_entry = _make_entry(
            1001,
            archive_bytes=archive_bytes,
            dem_bytes=dem_bytes,
            opendota_bytes=fresh_od,
            opendota_parsed=True,
        )
        runner.sync_corpus_entry(
            refreshed_entry, corpus_dir=corpus_dir, bucket_uri="gs://b", gcs=gcs
        )
        assert od_path.read_bytes() == fresh_od

        # Legacy entry (no opendota_sha256) still refreshes when cached JSON is unparsed.
        od_path.write_bytes(stale_od)
        legacy_entry = _make_entry(
            1001,
            archive_bytes=archive_bytes,
            dem_bytes=dem_bytes,
            opendota_bytes=None,
            opendota_parsed=True,
        )
        runner.sync_corpus_entry(legacy_entry, corpus_dir=corpus_dir, bucket_uri="gs://b", gcs=gcs)
        assert od_path.read_bytes() == fresh_od

    def test_evaluate_match_runs_api_checks_and_parity(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        dem_bytes = b"fake-dem-bytes"
        archive_bytes = bz2.compress(dem_bytes)
        entry = _make_entry(1001, archive_bytes=archive_bytes, dem_bytes=dem_bytes)

        archive_path = tmp_path / "1001.dem.bz2"
        archive_path.write_bytes(archive_bytes)
        od_path = tmp_path / "1001.opendota.json"
        od_path.write_text(json.dumps(_sample_opendota_payload(1001)), encoding="utf-8")

        monkeypatch.setattr(gem, "parse", lambda _path: _sample_parsed_match(1001))

        outcome = runner.evaluate_match(entry, archive_path, od_path, run_api_checks=True)
        assert outcome.ok is True, (outcome.stage_errors, outcome.invariants)
        assert outcome.parity_audited is True
        assert outcome.parity_results["match.radiant_score"].matched == 1
        assert outcome.parity_results["player.kills"].matched == 10

    def test_evaluate_match_skips_parity_for_smoke_only_turbo(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        dem_bytes = b"fake-turbo-dem"
        archive_bytes = bz2.compress(dem_bytes)
        entry = _make_entry(
            2002,
            tags=("patch-61", "smoke-only", "turbo"),
            archive_bytes=archive_bytes,
            dem_bytes=dem_bytes,
        )
        archive_path = tmp_path / "2002.dem.bz2"
        archive_path.write_bytes(archive_bytes)
        od_path = tmp_path / "2002.opendota.json"
        od_path.write_text(
            json.dumps(_sample_opendota_payload(2002, game_mode=23)), encoding="utf-8"
        )

        monkeypatch.setattr(gem, "parse", lambda _path: _sample_parsed_match(2002))

        outcome = runner.evaluate_match(entry, archive_path, od_path, run_api_checks=False)
        assert outcome.ok is True
        assert outcome.parity_audited is False
        assert outcome.parity_results == {}

    def test_evaluate_match_forwards_manifest_known_bugs(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        dem_bytes = b"fake-meepo-dem"
        archive_bytes = bz2.compress(dem_bytes)
        entry = _make_entry(9098298585, archive_bytes=archive_bytes, dem_bytes=dem_bytes)
        archive_path = tmp_path / "9098298585.dem.bz2"
        archive_path.write_bytes(archive_bytes)

        od_payload = _sample_opendota_payload(9098298585)
        od_payload["players"][0]["hero_id"] = 49  # npc_dota_hero_dragon_knight
        od_payload["players"][5]["hero_id"] = 82  # npc_dota_hero_meepo
        od_payload["players"][0]["kills_log"] = [{"key": "npc_dota_hero_meepo", "time": 1733}]
        od_payload["players"][0]["killed"] = {"npc_dota_hero_meepo": 1}
        od_payload["players"][5]["killed_by"] = {"npc_dota_hero_dragon_knight": 1}
        od_path = tmp_path / "9098298585.opendota.json"
        od_path.write_text(json.dumps(od_payload), encoding="utf-8")

        parsed = _sample_parsed_match(9098298585)
        parsed.players[0].hero_name = "npc_dota_hero_dragon_knight"
        parsed.players[5].hero_name = "npc_dota_hero_meepo"
        monkeypatch.setattr(gem, "parse", lambda _path: parsed)

        manifest_dir = tmp_path / "manifest_dir"
        manifest_dir.mkdir()
        (manifest_dir / "manifest.json").write_text(
            json.dumps(
                {
                    "schema_version": 2,
                    "matches": [
                        {
                            "match_id": 9098298585,
                            "opendota_known_bugs": [
                                {
                                    "bug": "meepo-aegis-reincarnation",
                                    "killer": "npc_dota_hero_dragon_knight",
                                    "victim": "npc_dota_hero_meepo",
                                    "time": 1733,
                                }
                            ],
                        }
                    ],
                }
            ),
            encoding="utf-8",
        )

        outcome = runner.evaluate_match(
            entry,
            archive_path,
            od_path,
            run_api_checks=False,
            manifest_dir=manifest_dir,
        )
        assert outcome.ok is True
        assert outcome.parity_results["player.kills_log"].matched == 1
        assert outcome.parity_results["player.kills_log"].total == 1
        assert "9098298585" in outcome.parity_results["player.kills_log"].known_bug

    def test_main_local_offline_run_and_regression_exit_code(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        dem_bytes = b"offline-dem"
        archive_bytes = bz2.compress(dem_bytes)
        entry = _make_entry(1001, archive_bytes=archive_bytes, dem_bytes=dem_bytes)
        corpus_dir = tmp_path / "corpus"
        (corpus_dir / "matches").mkdir(parents=True)
        (corpus_dir / "matches" / "1001.dem.bz2").write_bytes(archive_bytes)
        (corpus_dir / "matches" / "1001.opendota.json").write_text(
            json.dumps(_sample_opendota_payload(1001)), encoding="utf-8"
        )
        (corpus_dir / "index.json").write_text(
            json.dumps(gcs_mod.CorpusIndex(matches=(entry,)).to_dict()),
            encoding="utf-8",
        )

        monkeypatch.setattr(gem, "parse", lambda _path: _sample_parsed_match(1001))

        out_dir = tmp_path / "out"
        rc = runner.main(
            [
                "--local-corpus-dir",
                str(corpus_dir),
                "--workers",
                "1",
                "--out-dir",
                str(out_dir),
            ]
        )
        assert rc == 0
        summary = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
        assert summary["matches_passed"] == 1
        assert (out_dir / "parity.json").exists()
        assert (out_dir / "report.txt").exists()

        # Simulate a baseline with a higher match count -> --compare must return 1.
        baseline_path = tmp_path / "baseline.json"
        parity = json.loads((out_dir / "parity.json").read_text(encoding="utf-8"))
        parity["match.radiant_score"]["matched"] = 2
        baseline_path.write_text(json.dumps(parity), encoding="utf-8")

        rc_regressed = runner.main(
            [
                "--local-corpus-dir",
                str(corpus_dir),
                "--workers",
                "1",
                "--skip-api-checks",
                "--compare",
                str(baseline_path),
            ]
        )
        assert rc_regressed == 1

    def test_batch_check_exception_still_persists_run_artifacts(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        dem_bytes = b"offline-dem"
        archive_bytes = bz2.compress(dem_bytes)
        od_bytes = json.dumps(_sample_opendota_payload(1001)).encode("utf-8")
        entry = _make_entry(
            1001,
            archive_bytes=archive_bytes,
            dem_bytes=dem_bytes,
            opendota_bytes=od_bytes,
        )
        corpus_dir = tmp_path / "corpus"
        (corpus_dir / "matches").mkdir(parents=True)
        (corpus_dir / "matches" / "1001.dem.bz2").write_bytes(archive_bytes)
        (corpus_dir / "matches" / "1001.opendota.json").write_bytes(od_bytes)
        (corpus_dir / "index.json").write_text(
            json.dumps(gcs_mod.CorpusIndex(matches=(entry,)).to_dict()),
            encoding="utf-8",
        )

        monkeypatch.setattr(gem, "parse", lambda _path: _sample_parsed_match(1001))
        monkeypatch.setattr(
            gem,
            "parse_many_to_parquet",
            lambda *_args, **_kwargs: (_ for _ in ()).throw(FileNotFoundError("no parquet")),
        )

        out_dir = tmp_path / "out-batch-fail"
        rc = runner.main(
            [
                "--local-corpus-dir",
                str(corpus_dir),
                "--workers",
                "1",
                "--skip-api-checks",
                "--batch-check",
                "1",
                "--out-dir",
                str(out_dir),
            ]
        )
        assert rc == 1
        summary = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
        assert summary["matches_passed"] == 1
        assert summary["batch_check_ok"] is False
        assert "FileNotFoundError" in summary["batch_check_note"]
        assert (out_dir / "parity.json").exists()
        assert (out_dir / "report.txt").exists()

    def test_report_includes_distinct_items(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        outcome = runner.MatchRunOutcome(
            1001, "item-search", ("pro", "cm"), True, 1.0, 2.0, 50.0, False
        )
        no_items_report = runner.format_hardening_report([outcome], {}, entries=[_make_entry(1001)])
        assert "distinct items" not in no_items_report

        with_items_report = runner.format_hardening_report(
            [outcome],
            {},
            entries=[_make_entry(1001, item_keys=("helm_of_the_hivemind", "skypiercer"))],
        )
        assert "10 distinct hero IDs | 2 distinct items |" in with_items_report

        dem_bytes = b"offline-dem"
        archive_bytes = bz2.compress(dem_bytes)
        entry = _make_entry(
            1001,
            archive_bytes=archive_bytes,
            dem_bytes=dem_bytes,
            item_keys=("helm_of_the_hivemind", "skypiercer"),
        )
        corpus_dir = tmp_path / "corpus"
        (corpus_dir / "matches").mkdir(parents=True)
        (corpus_dir / "matches" / "1001.dem.bz2").write_bytes(archive_bytes)
        (corpus_dir / "matches" / "1001.opendota.json").write_text(
            json.dumps(_sample_opendota_payload(1001)), encoding="utf-8"
        )
        (corpus_dir / "index.json").write_text(
            json.dumps(gcs_mod.CorpusIndex(matches=(entry,)).to_dict()),
            encoding="utf-8",
        )
        monkeypatch.setattr(gem, "parse", lambda _path: _sample_parsed_match(1001))

        out_dir = tmp_path / "out-items"
        rc = runner.main(
            [
                "--local-corpus-dir",
                str(corpus_dir),
                "--workers",
                "1",
                "--skip-api-checks",
                "--out-dir",
                str(out_dir),
            ]
        )
        assert rc == 0
        summary = json.loads((out_dir / "summary.json").read_text(encoding="utf-8"))
        assert summary["distinct_items"] == 2
        assert "2 distinct items" in (out_dir / "report.txt").read_text(encoding="utf-8")

    def test_evaluate_synced_progress_and_timeout_validation(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
    ) -> None:
        from concurrent.futures import ThreadPoolExecutor

        dem_bytes = b"offline-dem"
        archive_bytes = bz2.compress(dem_bytes)
        entries = [
            _make_entry(2002, archive_bytes=archive_bytes, dem_bytes=dem_bytes),
            _make_entry(1001, archive_bytes=archive_bytes, dem_bytes=dem_bytes),
        ]
        corpus_dir = tmp_path / "corpus"
        (corpus_dir / "matches").mkdir(parents=True)
        synced = []
        for entry in entries:
            arch = corpus_dir / "matches" / f"{entry.match_id}.dem.bz2"
            od = corpus_dir / "matches" / f"{entry.match_id}.opendota.json"
            arch.write_bytes(archive_bytes)
            od.write_text(json.dumps(_sample_opendota_payload(entry.match_id)), encoding="utf-8")
            synced.append((entry, arch, od))
        (corpus_dir / "index.json").write_text(
            json.dumps(gcs_mod.CorpusIndex(matches=(entries[1],)).to_dict()),
            encoding="utf-8",
        )

        monkeypatch.setattr(
            gem,
            "parse",
            lambda path: _sample_parsed_match(int(Path(path).stem)),
        )
        outcomes = runner._evaluate_synced(
            synced,
            workers=1,
            run_api_checks=False,
            include_smoke_parity=False,
            keep_dem_dir=None,
        )
        assert [o.match_id for o in outcomes] == [1001, 2002]
        out = capsys.readouterr().out
        assert "[1/2] 2002 OK" in out
        assert "[2/2] 1001 OK" in out

        # Exercise the workers > 1 as_completed branch deterministically via ThreadPoolExecutor.
        monkeypatch.setattr(runner, "ProcessPoolExecutor", ThreadPoolExecutor)
        outcomes_parallel = runner._evaluate_synced(
            synced,
            workers=2,
            run_api_checks=False,
            include_smoke_parity=False,
            keep_dem_dir=None,
        )
        assert [o.match_id for o in outcomes_parallel] == [1001, 2002]
        parallel_out = capsys.readouterr().out
        assert "[1/2]" in parallel_out
        assert "[2/2]" in parallel_out

        assert runner.main(["--local-corpus-dir", str(corpus_dir), "--gcs-timeout", "0"]) == 1

        # Verify --gcs-timeout is forwarded to GcsClient when loading a gs:// baseline.
        baseline_payload = {"match.radiant_score": {"matched": 1, "total": 1, "known_bug": {}}}
        fake_gcs = FakeGcsClient(
            {"gs://my-bucket/runs/prev/parity.json": json.dumps(baseline_payload).encode("utf-8")}
        )
        runner_gcs_calls: list[dict[str, Any]] = []

        def spy_runner_gcs(**kwargs: Any) -> FakeGcsClient:
            runner_gcs_calls.append(kwargs)
            return fake_gcs

        monkeypatch.setattr(runner, "GcsClient", spy_runner_gcs)
        rc = runner.main(
            [
                "--local-corpus-dir",
                str(corpus_dir),
                "--workers",
                "1",
                "--skip-api-checks",
                "--compare",
                "gs://my-bucket/runs/prev/parity.json",
                "--gcs-timeout",
                "1200",
            ]
        )
        assert rc == 0
        assert runner_gcs_calls == [{"timeout": 1200}]
