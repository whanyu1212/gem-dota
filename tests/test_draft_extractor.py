"""Unit tests for src/gem/extractors/draft.py.

Covers helper functions, DraftExtractor resolution logic, idempotency,
finalize behaviour, and DraftEvent construction.  No integration markers
needed — all tests use fake objects and bundled data only.
"""

from __future__ import annotations

import pytest

from gem.errors import TruncatedReplayError
from gem.extractors.draft import (
    _HERO_ID_TO_NPC,
    DraftEvent,
    DraftExtractor,
    _class_to_npc,
    _class_to_npc_names,
)
from tests._entities import set_fields

# ---------------------------------------------------------------------------
# Shared fake helpers
# ---------------------------------------------------------------------------


class FakeClass:
    def __init__(self, name: str) -> None:
        self.name = name
        self.class_id = 1
        self.serializer = None


def _make_entity(class_name: str, state: dict | None = None):
    from gem.state.entities import Entity

    e = Entity(index=0, serial=0, cls=FakeClass(class_name))
    if state:
        set_fields(e, state)
    return e


# ---------------------------------------------------------------------------
# _class_to_npc_names
# ---------------------------------------------------------------------------


class TestClassToNpcNames:
    def test_simple_single_word(self):
        # CDOTA_Unit_Hero_Axe: ending="Axe"
        # name1 = "npc_dota_hero_" + "axe" = "npc_dota_hero_axe"
        # name2 = "npc_dota_hero" + re.sub([A-Z] → _\1, "Axe").lower()
        #       = "npc_dota_hero" + "_axe" = "npc_dota_hero_axe"
        n1, n2 = _class_to_npc_names("CDOTA_Unit_Hero_Axe")
        assert n1 == "npc_dota_hero_axe"
        assert n2 == "npc_dota_hero_axe"

    def test_underscore_separated(self):
        # Anti_Mage: name1 = "npc_dota_hero_anti_mage" (simple lowercase)
        # name2: camelCase fold on "Anti_Mage" → "_Anti__Mage" lower → "_anti__mage"
        #        "npc_dota_hero_anti__mage"
        n1, n2 = _class_to_npc_names("CDOTA_Unit_Hero_Anti_Mage")
        assert n1 == "npc_dota_hero_anti_mage"
        assert n2 == "npc_dota_hero_anti__mage"

    def test_camelcase_hero(self):
        # AntiMage: name1 = "npc_dota_hero_antimage" (simple lowercase)
        # name2: camelCase fold on "AntiMage" → "_Anti_Mage" lower → "_anti_mage"
        #        "npc_dota_hero_anti_mage"
        n1, n2 = _class_to_npc_names("CDOTA_Unit_Hero_AntiMage")
        assert n1 == "npc_dota_hero_antimage"
        assert n2 == "npc_dota_hero_anti_mage"

    def test_returns_two_strings(self):
        result = _class_to_npc_names("CDOTA_Unit_Hero_Sven")
        assert len(result) == 2
        assert all(isinstance(s, str) for s in result)

    def test_both_start_with_npc_prefix(self):
        n1, n2 = _class_to_npc_names("CDOTA_Unit_Hero_Lina")
        assert n1.startswith("npc_dota_hero_")
        assert n2.startswith("npc_dota_hero")


# ---------------------------------------------------------------------------
# _class_to_npc
# ---------------------------------------------------------------------------


class TestClassToNpc:
    def test_known_hero_axe(self):
        # Axe is in HEROES; simple lowercase form should match
        result = _class_to_npc("CDOTA_Unit_Hero_Axe")
        assert result == "npc_dota_hero_axe"

    def test_known_hero_antimage_underscore(self):
        # CDOTA_Unit_Hero_Anti_Mage — n1="npc_dota_hero_anti_mage" (not in HEROES),
        # n2="npc_dota_hero_anti__mage" (not in HEROES) → fallback to n1
        result = _class_to_npc("CDOTA_Unit_Hero_Anti_Mage")
        assert result == "npc_dota_hero_anti_mage"

    def test_known_hero_antimage_camelcase(self):
        # CDOTA_Unit_Hero_AntiMage — simple lowercase = "antimage" which IS in HEROES
        result = _class_to_npc("CDOTA_Unit_Hero_AntiMage")
        assert result == "npc_dota_hero_antimage"

    def test_unknown_hero_fallback_to_name1(self):
        # Verify the fallback is the simple lowercased form
        result = _class_to_npc("CDOTA_Unit_Hero_Nonexistent")
        assert result == "npc_dota_hero_nonexistent"

    def test_known_hero_pudge(self):
        result = _class_to_npc("CDOTA_Unit_Hero_Pudge")
        assert result == "npc_dota_hero_pudge"

    def test_known_hero_shadow_demon(self):
        # Shadow_Demon uses underscore form
        result = _class_to_npc("CDOTA_Unit_Hero_Shadow_Demon")
        assert result == "npc_dota_hero_shadow_demon"


# ---------------------------------------------------------------------------
# _HERO_ID_TO_NPC
# ---------------------------------------------------------------------------


class TestHeroIdToNpc:
    def test_non_empty(self):
        assert len(_HERO_ID_TO_NPC) > 100

    def test_all_values_are_npc_strings(self):
        for npc in _HERO_ID_TO_NPC.values():
            assert npc.startswith("npc_dota_hero_"), f"Bad NPC name: {npc!r}"

    def test_all_keys_are_ints(self):
        for k in _HERO_ID_TO_NPC:
            assert isinstance(k, int), f"Non-int key: {k!r}"

    def test_axe_id_2(self):
        assert _HERO_ID_TO_NPC[2] == "npc_dota_hero_axe"

    def test_pudge_id_14(self):
        assert _HERO_ID_TO_NPC[14] == "npc_dota_hero_pudge"

    def test_antimage_id_1(self):
        assert _HERO_ID_TO_NPC[1] == "npc_dota_hero_antimage"

    def test_riki_id_32(self):
        assert _HERO_ID_TO_NPC[32] == "npc_dota_hero_riki"


# ---------------------------------------------------------------------------
# DraftEvent dataclass
# ---------------------------------------------------------------------------


class TestDraftEvent:
    def test_construction_pick(self):
        ev = DraftEvent(
            tick=100, slot_index=0, hero_id=2, hero_name="npc_dota_hero_axe", is_pick=True
        )
        assert ev.tick == 100
        assert ev.slot_index == 0
        assert ev.hero_id == 2
        assert ev.hero_name == "npc_dota_hero_axe"
        assert ev.is_pick is True

    def test_construction_ban(self):
        ev = DraftEvent(
            tick=200, slot_index=3, hero_id=14, hero_name="npc_dota_hero_pudge", is_pick=False
        )
        assert ev.is_pick is False
        assert ev.slot_index == 3

    def test_hero_name_mutable(self):
        ev = DraftEvent(tick=0, slot_index=0, hero_id=0, hero_name="", is_pick=False)
        ev.hero_name = "npc_dota_hero_axe"
        assert ev.hero_name == "npc_dota_hero_axe"

    def test_empty_hero_name_allowed(self):
        ev = DraftEvent(tick=0, slot_index=0, hero_id=9999, hero_name="", is_pick=False)
        assert ev.hero_name == ""


# ---------------------------------------------------------------------------
# DraftExtractor._resolve_name
# ---------------------------------------------------------------------------


class TestResolveNameLiveMapHit:
    """Live map (tier 1) takes priority over all other lookups."""

    def test_live_map_returns_mapped_name(self):
        ext = DraftExtractor()
        ext._live_id_to_npc[42] = "npc_dota_hero_skeleton_king"
        assert ext._resolve_name(42) == "npc_dota_hero_skeleton_king"

    def test_live_map_overrides_static_dict(self):
        # hero_id 2 is axe in static dict, but live map overrides it
        ext = DraftExtractor()
        ext._live_id_to_npc[2] = "npc_dota_hero_pudge"
        result = ext._resolve_name(2)
        assert result == "npc_dota_hero_pudge"


class TestResolveNameStaticLookup:
    """Static ``heroes.json`` lookup when no hero entity has been seen."""

    @pytest.mark.parametrize(
        ("hero_id", "name"),
        [
            (1, "npc_dota_hero_antimage"),
            (14, "npc_dota_hero_pudge"),
            (79, "npc_dota_hero_shadow_demon"),
            (150, "npc_dota_hero_bex"),
        ],
    )
    def test_resolves_real_hero_id(self, hero_id, name):
        assert DraftExtractor()._resolve_name(hero_id) == name


class TestResolveNameUnknown:
    """Unknown hero_id returns empty string."""

    def test_unknown_id_returns_empty(self):
        ext = DraftExtractor()
        assert ext._resolve_name(9999) == ""

    def test_zero_id_returns_empty(self):
        ext = DraftExtractor()
        assert ext._resolve_name(0) == ""

    def test_very_large_id_returns_empty(self):
        ext = DraftExtractor()
        assert ext._resolve_name(100000) == ""


# ---------------------------------------------------------------------------
# DraftExtractor.finalize
# ---------------------------------------------------------------------------


class TestFinalize:
    def test_finalize_updates_empty_hero_name(self):
        ext = DraftExtractor()
        ev = DraftEvent(tick=0, slot_index=0, hero_id=79, hero_name="", is_pick=False)
        ext.draft_events.append(ev)
        ext._live_id_to_npc[79] = "npc_dota_hero_shadow_demon"
        ext.finalize()
        assert ev.hero_name == "npc_dota_hero_shadow_demon"

    def test_finalize_overwrites_wrong_static_lookup(self):
        # The live map corrects a name recorded during the draft
        ext = DraftExtractor()
        ev = DraftEvent(
            tick=0, slot_index=0, hero_id=79, hero_name="npc_dota_hero_wrong", is_pick=True
        )
        ext.draft_events.append(ev)
        ext._live_id_to_npc[79] = "npc_dota_hero_shadow_demon"
        ext.finalize()
        assert ev.hero_name == "npc_dota_hero_shadow_demon"

    def test_finalize_does_not_clear_unresolvable_names(self):
        # If resolution returns "" (unknown), existing name should be kept
        ext = DraftExtractor()
        ev = DraftEvent(
            tick=0, slot_index=0, hero_id=9999, hero_name="npc_dota_hero_existing", is_pick=False
        )
        ext.draft_events.append(ev)
        # No live map entry for 9999; _resolve_name returns ""
        ext.finalize()
        # hero_name should be unchanged because resolved == "" is falsy
        assert ev.hero_name == "npc_dota_hero_existing"

    def test_finalize_on_empty_events_is_no_op(self):
        ext = DraftExtractor()
        ext.finalize()  # Should not raise
        assert ext.draft_events == []

    def test_finalize_updates_multiple_events(self):
        ext = DraftExtractor()
        ev1 = DraftEvent(tick=0, slot_index=0, hero_id=79, hero_name="", is_pick=False)
        ev2 = DraftEvent(tick=0, slot_index=1, hero_id=80, hero_name="", is_pick=False)
        ext.draft_events.extend([ev1, ev2])
        ext._live_id_to_npc[79] = "npc_dota_hero_shadow_demon"
        ext._live_id_to_npc[80] = "npc_dota_hero_lone_druid"
        ext.finalize()
        assert ev1.hero_name == "npc_dota_hero_shadow_demon"
        assert ev2.hero_name == "npc_dota_hero_lone_druid"

    def test_finalize_resolves_all_events_not_just_empty(self):
        # finalize re-resolves ALL events to let live map override wrong static ones
        ext = DraftExtractor()
        ev = DraftEvent(
            tick=0, slot_index=0, hero_id=79, hero_name="npc_dota_hero_shadow_demon", is_pick=True
        )
        ext.draft_events.append(ev)
        ext._live_id_to_npc[79] = "npc_dota_hero_pudge"  # live map says pudge (hypothetical)
        ext.finalize()
        # finalize must re-resolve even non-empty names so live map wins
        assert ev.hero_name == "npc_dota_hero_pudge"


# ---------------------------------------------------------------------------
# DraftExtractor._check_draft — idempotency via _seen set
# ---------------------------------------------------------------------------


class TestCheckDraftIdempotency:
    def test_same_ban_not_duplicated(self):
        ext = DraftExtractor()
        ext._parser = None  # tick=0

        entity = _make_entity(
            "CDOTAGamerulesProxy",
            {"m_pGameRules.m_BannedHeroes.0000": 2},  # axe (direct id)
        )
        ext._check_draft(entity)
        ext._check_draft(entity)
        ext._check_draft(entity)

        bans = [e for e in ext.draft_events if not e.is_pick]
        assert len(bans) == 1

    def test_same_pick_not_duplicated(self):
        ext = DraftExtractor()
        ext._parser = None

        entity = _make_entity(
            "CDOTAGamerulesProxy",
            {"m_pGameRules.m_SelectedHeroes.0000": 14},  # pudge (direct id)
        )
        ext._check_draft(entity)
        ext._check_draft(entity)

        picks = [e for e in ext.draft_events if e.is_pick]
        assert len(picks) == 1

    def test_different_slot_creates_separate_events(self):
        ext = DraftExtractor()
        ext._parser = None

        entity = _make_entity(
            "CDOTAGamerulesProxy",
            {
                "m_pGameRules.m_BannedHeroes.0000": 2,  # axe, slot 0
                "m_pGameRules.m_BannedHeroes.0001": 14,  # pudge, slot 1
            },
        )
        ext._check_draft(entity)

        bans = [e for e in ext.draft_events if not e.is_pick]
        assert len(bans) == 2
        slots = {b.slot_index for b in bans}
        assert slots == {0, 1}

    def test_zero_hero_id_skipped(self):
        ext = DraftExtractor()
        ext._parser = None

        entity = _make_entity(
            "CDOTAGamerulesProxy",
            {"m_pGameRules.m_BannedHeroes.0000": 0},
        )
        ext._check_draft(entity)
        assert ext.draft_events == []

    def test_pick_and_ban_same_hero_id_distinct(self):
        # Same hero_id in both ban and pick slots should yield two events
        ext = DraftExtractor()
        ext._parser = None

        entity = _make_entity(
            "CDOTAGamerulesProxy",
            {
                "m_pGameRules.m_BannedHeroes.0000": 2,
                "m_pGameRules.m_SelectedHeroes.0000": 2,
            },
        )
        ext._check_draft(entity)
        assert len(ext.draft_events) == 2
        is_picks = {e.is_pick for e in ext.draft_events}
        assert is_picks == {True, False}

    def test_hero_name_resolved_on_ban(self):
        ext = DraftExtractor()
        ext._parser = None

        entity = _make_entity(
            "CDOTAGamerulesProxy",
            {"m_pGameRules.m_BannedHeroes.0000": 2},
        )
        ext._check_draft(entity)
        assert ext.draft_events[0].hero_name == "npc_dota_hero_axe"

    def test_hero_name_resolved_on_pick(self):
        ext = DraftExtractor()
        ext._parser = None

        entity = _make_entity(
            "CDOTAGamerulesProxy",
            {"m_pGameRules.m_SelectedHeroes.0000": 14},
        )
        ext._check_draft(entity)
        assert ext.draft_events[0].hero_name == "npc_dota_hero_pudge"

    def test_tick_recorded_from_parser(self):
        from gem.extractors.draft import DraftExtractor as DE

        class FakeParser:
            tick = 777
            entity_manager = None

            def on_entity(self, _):
                pass

            def _on_entity_filtered(self, handler, **_filters):
                self.on_entity(handler)

        ext = DE()
        fp = FakeParser()
        ext.attach(fp)
        ext._parser = fp

        entity = _make_entity(
            "CDOTAGamerulesProxy",
            {"m_pGameRules.m_BannedHeroes.0000": 2},
        )
        ext._check_draft(entity)
        assert ext.draft_events[0].tick == 777

    def test_tick_zero_when_parser_is_none(self):
        ext = DraftExtractor()
        ext._parser = None

        entity = _make_entity(
            "CDOTAGamerulesProxy",
            {"m_pGameRules.m_BannedHeroes.0000": 2},
        )
        ext._check_draft(entity)
        assert ext.draft_events[0].tick == 0


# ---------------------------------------------------------------------------
# DraftExtractor entity dispatch via _on_entity
# ---------------------------------------------------------------------------


class TestOnEntity:
    def _make_parser(self):
        class FakeParser:
            def __init__(self) -> None:
                self.tick = 0
                self.game_start_tick = None
                self.entity_manager = None
                self._handlers: list = []

            def on_entity(self, h):
                self._handlers.append(h)

            def _on_entity_filtered(self, h, **_filters):
                self.on_entity(h)

        return FakeParser()

    def test_non_grp_entity_ignored(self):
        from gem.state.entities import EntityOp

        ext = DraftExtractor()
        parser = self._make_parser()
        ext.attach(parser)

        entity = _make_entity("CDOTA_Unit_Hero_Axe", {"m_pGameRules.m_BannedHeroes.0000": 2})
        ext._on_entity(entity, EntityOp.CREATED)
        assert ext.draft_events == []

    def test_grp_entity_triggers_check(self):
        from gem.state.entities import EntityOp

        ext = DraftExtractor()
        parser = self._make_parser()
        ext.attach(parser)

        entity = _make_entity(
            "CDOTAGamerulesProxy",
            {"m_pGameRules.m_BannedHeroes.0000": 2},
        )
        ext._on_entity(entity, EntityOp.UPDATED)
        assert len(ext.draft_events) == 1

    def test_grp_deleted_clears_grp_ref(self):
        from gem.state.entities import EntityOp

        ext = DraftExtractor()
        parser = self._make_parser()
        ext.attach(parser)

        entity = _make_entity("CDOTAGamerulesProxy")
        ext._on_entity(entity, EntityOp.CREATED)
        assert ext._grp is entity

        ext._on_entity(entity, EntityOp.DELETED)
        assert ext._grp is None

    def test_grp_deleted_does_not_check_draft(self):
        from gem.state.entities import EntityOp

        ext = DraftExtractor()
        parser = self._make_parser()
        ext.attach(parser)

        entity = _make_entity(
            "CDOTAGamerulesProxy",
            {"m_pGameRules.m_BannedHeroes.0000": 2},
        )
        ext._on_entity(entity, EntityOp.DELETED)
        # DELETED should not produce draft events
        assert ext.draft_events == []

    def test_cdota_player_resource_does_not_trigger_draft(self):
        from gem.state.entities import EntityOp

        ext = DraftExtractor()
        parser = self._make_parser()
        ext.attach(parser)

        entity = _make_entity(
            "CDOTA_PlayerResource",
            {"m_pGameRules.m_BannedHeroes.0000": 2},
        )
        ext._on_entity(entity, EntityOp.UPDATED)
        assert ext.draft_events == []


def _attached_draft():
    from gem.parser import ReplayParser
    from gem.state.entities import EntityManager

    parser = ReplayParser(b"")
    # ReplayParser hands its tracker to the entity manager when send tables arrive.
    parser.entity_manager = EntityManager({}, parser.string_tables, tracker=parser._entity_tracker)
    extractor = DraftExtractor()
    extractor.attach(parser)
    return parser, extractor, parser.entity_manager.tracker._dispatch


class TestDraftPollingCutoff:
    def test_pre_start_replacements_and_idempotency(self):
        from gem.state.entities import EntityOp

        parser, ext, dispatch = _attached_draft()
        entity = _make_entity(
            "CDOTAGamerulesProxy",
            {
                "m_pGameRules.m_BannedHeroes.0000": 2,
                "m_pGameRules.m_SelectedHeroes.0000": 14,
                "m_pGameRules.m_iActiveTeam": 2,
            },
        )
        parser.tick = 10
        dispatch(entity, EntityOp.CREATED_ENTERED)
        dispatch(entity, EntityOp.UPDATED)
        parser.tick = 20
        set_fields(entity, {"m_pGameRules.m_SelectedHeroes.0000": 2})
        set_fields(entity, {"m_pGameRules.m_iActiveTeam": 3})
        dispatch(entity, EntityOp.UPDATED)
        assert ext.draft_events == [
            DraftEvent(10, 0, 2, "npc_dota_hero_axe", False, 2),
            DraftEvent(10, 0, 14, "npc_dota_hero_pudge", True, 2),
            DraftEvent(20, 0, 2, "npc_dota_hero_axe", True, 2),
        ]

    def test_start_update_and_same_tick_are_scanned(self, monkeypatch):
        from unittest.mock import Mock

        from gem.state.entities import EntityOp

        parser, ext, dispatch = _attached_draft()
        scan = Mock(wraps=ext._check_draft)
        monkeypatch.setattr(ext, "_check_draft", scan)
        # The first reconstructed entity already contains the start marker.
        entity = _make_entity(
            "CDOTAGamerulesProxy",
            {
                "m_pGameRules.m_flGameStartTime": 100.0,
                "m_pGameRules.m_BannedHeroes.0000": 4,
            },
        )
        dispatch(entity, EntityOp.CREATED_ENTERED)
        assert parser.game_start_tick == 0
        set_fields(entity, {"m_pGameRules.m_SelectedHeroes.0000": 28})
        dispatch(entity, EntityOp.UPDATED)
        assert scan.call_count == 2
        expected = list(ext.draft_events)
        assert [(e.hero_id, e.is_pick, e.tick) for e in expected] == [(4, False, 0), (28, True, 0)]
        parser.tick = 1
        set_fields(entity, {"m_pGameRules.m_SelectedHeroes.0000": 4})
        set_fields(entity, {"m_pGameRules.m_BannedHeroes.0001": 28})
        dispatch(entity, EntityOp.UPDATED)
        assert scan.call_count == 2
        assert ext.draft_events == expected
        dispatch(entity, EntityOp.DELETED_LEFT)
        assert ext._grp is None
        replacement = _make_entity("CDOTAGamerulesProxy", entity.to_map())
        dispatch(replacement, EntityOp.CREATED_ENTERED)
        dispatch(replacement, EntityOp.UPDATED_ENTERED)
        assert ext._grp is replacement
        assert scan.call_count == 2

    def test_missing_marker_continues_polling(self):
        from gem.state.entities import EntityOp

        parser, ext, dispatch = _attached_draft()
        entity = _make_entity("CDOTAGamerulesProxy")
        for tick, hero in ((0, 4), (100_000, 28)):
            parser.tick = tick
            set_fields(entity, {"m_pGameRules.m_SelectedHeroes.0000": hero})
            dispatch(entity, EntityOp.UPDATED)
        assert parser.game_start_tick is None
        assert [e.tick for e in ext.draft_events] == [0, 100_000]
        standalone = DraftExtractor()
        standalone._on_entity(entity, EntityOp.UPDATED)
        assert standalone.draft_events[0].hero_id == 28

    def test_late_player_resource_resolves_names(self):
        from gem.state.entities import EntityOp

        parser, ext, dispatch = _attached_draft()
        entity = _make_entity(
            "CDOTAGamerulesProxy",
            {
                "m_pGameRules.m_flGameStartTime": 100.0,
                "m_pGameRules.m_SelectedHeroes.0000": 9998,
            },
        )
        dispatch(entity, EntityOp.CREATED)
        assert ext.draft_events[0].hero_name == ""
        parser.tick = 100
        resource = _make_entity(
            "CDOTA_PlayerResource",
            {
                "m_vecPlayerTeamData.0000.m_nSelectedHeroID": 9998,
                "m_vecPlayerTeamData.0000.m_hSelectedHero": 1,
            },
        )
        dispatch(resource, EntityOp.UPDATED)
        assert ext._live_id_to_npc == {}
        hero = _make_entity("CDOTA_Unit_Hero_Axe")
        hero.index = 1
        parser.entity_manager.entities = [entity, hero]
        dispatch(resource, EntityOp.UPDATED)
        ext.finalize()
        assert ext.draft_events[0].hero_name == "npc_dota_hero_axe"

    @pytest.mark.parametrize("include_start", [False, True])
    def test_truncated_stream_preserves_collected_draft(self, monkeypatch, include_start):
        from contextlib import nullcontext

        from gem.state.entities import EntityOp

        parser, ext, dispatch = _attached_draft()
        entity = _make_entity("CDOTAGamerulesProxy")

        def stream():
            yield 10, 0, {"m_pGameRules.m_BannedHeroes.0000": 4}
            if include_start:
                yield (
                    20,
                    0,
                    {
                        "m_pGameRules.m_flGameStartTime": 100.0,
                        "m_pGameRules.m_SelectedHeroes.0000": 28,
                    },
                )
                yield 21, 0, {"m_pGameRules.m_SelectedHeroes.0000": 4}
            raise TruncatedReplayError("truncated test stream")

        def update(_kind, state):
            set_fields(entity, state)
            dispatch(entity, EntityOp.UPDATED)

        monkeypatch.setattr("gem.parser.DemoStream", lambda _source: nullcontext(stream()))
        monkeypatch.setattr(parser, "_dispatch_outer", update)
        parser.parse()
        ext.finalize()
        assert isinstance(parser.parse_error, EOFError)
        assert [(e.hero_id, e.tick) for e in ext.draft_events] == (
            [(4, 10), (28, 20)] if include_start else [(4, 10)]
        )


class TestDraftModesAndTeams:
    def test_captains_mode_slot_teams_ignore_active_team(self):
        from gem.state.entities import EntityOp

        parser, ext, dispatch = _attached_draft()
        entity = _make_entity(
            "CDOTAGamerulesProxy",
            {
                "m_pGameRules.m_iGameMode": 2,
                "m_pGameRules.m_iActiveTeam": 3,
                "m_pGameRules.m_BannedHeroes.0000": 2,  # Radiant ban
                "m_pGameRules.m_BannedHeroes.0007": 14,  # Dire ban
                "m_pGameRules.m_SelectedHeroes.0000": 1,  # Radiant pick
                "m_pGameRules.m_SelectedHeroes.0005": 4,  # Dire pick
            },
        )
        parser.tick = 10
        dispatch(entity, EntityOp.CREATED_ENTERED)
        assert [(e.is_pick, e.slot_index, e.team) for e in ext.draft_events] == [
            (False, 0, 2),
            (False, 7, 3),
            (True, 0, 2),
            (True, 5, 3),
        ]

        # Player hero claim in Captains Mode must not emit duplicate picks.
        resource = _make_entity(
            "CDOTA_PlayerResource",
            {
                "m_vecPlayerTeamData.0000.m_nSelectedHeroID": 1,
                "m_vecPlayerData.0000.m_iPlayerTeam": 2,
            },
        )
        parser.tick = 20
        dispatch(resource, EntityOp.UPDATED)
        assert len(ext.draft_events) == 4

    def test_all_pick_global_bans_blind_sentinel_and_swap_dedup(self):
        from gem.state.entities import EntityOp

        parser, ext, dispatch = _attached_draft()
        rules = _make_entity(
            "CDOTAGamerulesProxy",
            {
                "m_pGameRules.m_iGameMode": 22,
                "m_pGameRules.m_vecNewBannedHeroes.0000": 13,
                "m_pGameRules.m_vecNewBannedHeroes.0001": 90,
            },
        )
        parser.tick = 2
        dispatch(rules, EntityOp.CREATED_ENTERED)

        resource = _make_entity(
            "CDOTA_PlayerResource",
            {
                "m_vecPlayerData.0000.m_iPlayerTeam": 2,
                "m_vecPlayerData.0001.m_iPlayerTeam": 2,
                "m_vecPlayerData.0005.m_iPlayerTeam": 3,
                "m_vecPlayerTeamData.0000.m_nSelectedHeroID": 1_000_000,
            },
        )
        parser.tick = 60
        dispatch(resource, EntityOp.UPDATED)

        set_fields(
            resource,
            {
                "m_vecPlayerTeamData.0000.m_nSelectedHeroID": 76,
                "m_vecPlayerTeamData.0001.m_nSelectedHeroID": 49,
                "m_vecPlayerTeamData.0005.m_nSelectedHeroID": 14,
            },
        )
        parser.tick = 280
        dispatch(resource, EntityOp.UPDATED)

        # Pre-game hero swap between slots 0 and 1 must not duplicate picks.
        set_fields(
            resource,
            {
                "m_vecPlayerTeamData.0000.m_nSelectedHeroID": 49,
                "m_vecPlayerTeamData.0001.m_nSelectedHeroID": 76,
            },
        )
        parser.tick = 400
        dispatch(resource, EntityOp.UPDATED)

        assert [(e.tick, e.is_pick, e.slot_index, e.hero_id, e.team) for e in ext.draft_events] == [
            (2, False, 0, 13, 0),
            (2, False, 1, 90, 0),
            (280, True, 0, 76, 2),
            (280, True, 1, 49, 2),
            (280, True, 5, 14, 3),
        ]

    def test_resolve_pick_team_handles_unattributed_bans(self):
        from gem.extractors.draft import resolve_pick_team
        from gem.results.models import ParsedPlayer

        players = [ParsedPlayer(player_id=0, team=3, hero_name="npc_dota_hero_axe")]
        pick = DraftEvent(10, 0, 2, "npc_dota_hero_axe", True, 2)
        cm_ban = DraftEvent(10, 7, 14, "npc_dota_hero_pudge", False, 3)
        ap_ban = DraftEvent(2, 0, 13, "npc_dota_hero_puck", False, 0)

        assert resolve_pick_team(pick, players) == 3
        assert resolve_pick_team(cm_ban, players) == 3
        assert resolve_pick_team(ap_ban, players) == 0
