"""Unit tests for gem.extractors.players.

Covers _pos, _snapshot_hero, PlayerExtractor._on_entity, _maybe_sample,
_sample (with controller and data-team overlays), _read_abilities,
_read_inventory, _diff_inventory, hero_pos, and time_series.
All tests use fake entities and a fake parser — no real .dem files.
"""

from __future__ import annotations

import math

import pytest

from gem.extractors._snapshots import (
    TEAM_DIRE,
    TEAM_RADIANT,
    _player_id_from_entity,
    scan_player_resource,
    team_data_field,
    team_data_prefix,
)
from gem.extractors.players import (
    PlayerExtractor,
    PlayerStateSnapshot,
    PlayerTimeSeries,
    _pos,
    _snapshot_hero,
)
from gem.state.entities import Entity, EntityOp
from tests._entities import set_fields

# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------


class FakeClass:
    def __init__(self, name: str = "Test") -> None:
        self.name = name
        self.class_id = 1
        self.serializer = None


def _ent(class_name: str = "Test", index: int = 0, serial: int = 0, **state) -> Entity:
    e = Entity(index=index, serial=serial, cls=FakeClass(class_name))
    set_fields(e, state)
    return e


def _hero(ending: str = "Axe", player_id: int = 0, **extra) -> Entity:
    """Build a minimal CDOTA_Unit_Hero_* entity."""
    return _ent(
        f"CDOTA_Unit_Hero_{ending}",
        **{
            "m_nPlayerID": player_id,
            "m_iTeamNum": 2,
            "m_nCurrentLevel": 5,
            "m_iCurrentXP": 1000,
            "m_iHealth": 600,
            "m_iMaxHealth": 700,
            "m_flMana": 300.0,
            "m_flMaxMana": 400.0,
            "m_iLastHitCount": 20,
            "m_iDenies": 3,
            **extra,
        },
    )


class TestPlayerIdFromEntity:
    """The shared hero/owned-unit -> player-slot resolver.

    Consolidates the resolvers that previously lived in
    players/wards/intervals/aggregator. Locks in the resolution chain
    (m_nPlayerID -> m_iPlayerID, plus m_iPlayerOwnerID only when
    ``allow_owner=True``).
    """

    def test_none_entity(self):
        assert _player_id_from_entity(None) is None

    def test_reads_m_nplayerid(self):
        assert _player_id_from_entity(_ent(m_nPlayerID=3)) == 3

    def test_falls_back_to_m_iplayerid(self):
        e = _ent(m_iPlayerID=4)  # no m_nPlayerID
        assert _player_id_from_entity(e) == 4

    def test_owner_id_ignored_by_default(self):
        # Default (hero lookups): the owner field must NOT resolve, so a
        # hero-class illusion carrying only m_iPlayerOwnerID stays unresolved
        # instead of misattributing to the owner.
        e = _ent(m_iPlayerOwnerID=4)
        assert _player_id_from_entity(e) is None

    def test_owner_id_used_when_allowed(self):
        # Owned-unit context (e.g. a ward's owner) opts into the fallback.
        e = _ent(m_iPlayerOwnerID=2)
        assert _player_id_from_entity(e, allow_owner=True) == 2

    def test_prefers_nplayerid_over_others(self):
        e = _ent(m_nPlayerID=1, m_iPlayerID=4, m_iPlayerOwnerID=9)
        assert _player_id_from_entity(e, allow_owner=True) == 1

    def test_negative_slot_is_unresolved(self):
        assert _player_id_from_entity(_ent(m_nPlayerID=-1)) is None

    def test_no_fields_unresolved(self):
        assert _player_id_from_entity(_ent()) is None

    def test_skips_negative_and_uses_next_field(self):
        # m_nPlayerID == -1 (unset sentinel) should fall through to m_iPlayerID.
        e = _ent(m_nPlayerID=-1, m_iPlayerID=5)
        assert _player_id_from_entity(e) == 5


def _player_resource(rows: list[tuple[int, int | None]]) -> Entity:
    """Build a CDOTA_PlayerResource entity from (team, team_slot) rows.

    Each tuple occupies a sequential resource-array index; a team_slot of None
    omits the m_iTeamSlot field for that row (simulating an unpopulated entry).
    """
    state: dict[str, int] = {}
    for idx, (team, slot) in enumerate(rows):
        state[f"m_vecPlayerData.{idx:04d}.m_iPlayerTeam"] = team
        if slot is not None:
            state[f"m_vecPlayerTeamData.{idx:04d}.m_iTeamSlot"] = slot
    return _ent("CDOTA_PlayerResource", **state)


class TestScanPlayerResource:
    """The shared CDOTA_PlayerResource scan (formerly duplicated in
    PlayerExtractor._refresh_team_slots and IntervalExtractor._refresh_player_mappings).
    """

    def test_no_coach_is_identity_map(self):
        rows = [(TEAM_RADIANT, i) for i in range(5)] + [(TEAM_DIRE, i) for i in range(5)]
        scan = scan_player_resource(_player_resource(rows))
        assert scan.resolved is True
        assert scan.index_by_id == {i: i for i in range(10)}
        assert scan.team_by_id[0] == TEAM_RADIANT
        assert scan.team_by_id[9] == TEAM_DIRE

    def test_coach_row_is_skipped_and_shifts_indices(self):
        # A coach (team 1) at resource index 0 shifts the 10 players to indices 1..10.
        rows = [(1, 0)] + [(TEAM_RADIANT, i) for i in range(5)] + [(TEAM_DIRE, i) for i in range(5)]
        scan = scan_player_resource(_player_resource(rows))
        assert scan.resolved is True
        # Logical slot 0 maps to resource index 1 (past the coach).
        assert scan.index_by_id[0] == 1
        assert scan.team_by_id[0] == TEAM_RADIANT
        assert scan.team_slot_by_id[0] == 0

    def test_partial_scan_is_unresolved(self):
        scan = scan_player_resource(_player_resource([(TEAM_RADIANT, i) for i in range(4)]))
        assert scan.resolved is False
        assert len(scan.index_by_id) == 4

    def test_missing_team_slot_row_is_skipped(self):
        # A row with no m_iTeamSlot is not a valid player and must be skipped.
        rows = [(TEAM_RADIANT, None)] + [(TEAM_RADIANT, i) for i in range(5)]
        scan = scan_player_resource(_player_resource(rows))
        # 5 valid players (the None-slot row dropped), so it never resolves to 10.
        assert len(scan.index_by_id) == 5
        assert scan.index_by_id[0] == 1

    def test_caps_at_ten_players(self):
        # More than 10 valid rows: only the first 10 are mapped.
        rows = [(TEAM_RADIANT, i) for i in range(12)]
        scan = scan_player_resource(_player_resource(rows))
        assert len(scan.index_by_id) == 10
        assert scan.resolved is True


class TestTeamDataPathHelpers:
    """The m_vecDataTeam path builders that single-source the field strings."""

    def test_team_data_prefix_pads_slot(self):
        assert team_data_prefix(3) == "m_vecDataTeam.0003"

    def test_team_data_field_appends_field(self):
        assert team_data_field(3, "m_iTotalEarnedGold") == "m_vecDataTeam.0003.m_iTotalEarnedGold"

    def test_field_builds_on_prefix(self):
        assert team_data_field(7, "m_iNetWorth") == f"{team_data_prefix(7)}.m_iNetWorth"


class FakeCombatLog:
    def __init__(self):
        self.emitted = []

    def _emit(self, entry):
        self.emitted.append(entry)


class FakeParser:
    def __init__(self, tick: int = 300, game_time_s: int | None = None):
        self.tick = tick
        self.game_time_s = game_time_s
        self.entity_manager = None
        self.string_tables = None
        self.combat_log = FakeCombatLog()
        self._handlers = []

    def on_entity(self, h):
        self._handlers.append(h)

    def _on_entity_filtered(self, h, **_filters):
        self.on_entity(h)

    def on_combat_log_entry(self, h):
        pass

    def on_game_start(self, h):
        pass

    def on_game_end(self, h):
        pass


class FakeEntityManager:
    def __init__(self, by_handle=None):
        self.by_handle = by_handle or {}

    def find_by_handle(self, handle):
        return self.by_handle.get(handle)


# ---------------------------------------------------------------------------
# _pos
# ---------------------------------------------------------------------------


class TestPos:
    def test_all_fields_present(self):
        e = _ent(
            **{
                "CBodyComponent.m_cellX": 10,
                "CBodyComponent.m_cellY": 20,
                "CBodyComponent.m_vecX": 5.0,
                "CBodyComponent.m_vecY": 7.0,
            }
        )
        result = _pos(e)
        assert result == (10 * 128 + 5.0, 20 * 128 + 7.0)

    def test_missing_cell_x_returns_none(self):
        e = _ent(
            **{
                "CBodyComponent.m_cellY": 1,
                "CBodyComponent.m_vecX": 0.0,
                "CBodyComponent.m_vecY": 0.0,
            }
        )
        assert _pos(e) is None

    def test_missing_vec_y_returns_none(self):
        e = _ent(
            **{
                "CBodyComponent.m_cellX": 1,
                "CBodyComponent.m_cellY": 1,
                "CBodyComponent.m_vecX": 0.0,
            }
        )
        assert _pos(e) is None

    def test_zero_coordinates(self):
        e = _ent(
            **{
                "CBodyComponent.m_cellX": 0,
                "CBodyComponent.m_cellY": 0,
                "CBodyComponent.m_vecX": 0.0,
                "CBodyComponent.m_vecY": 0.0,
            }
        )
        assert _pos(e) == (0.0, 0.0)

    @pytest.mark.parametrize("bad", [float("inf"), float("-inf"), float("nan")])
    def test_non_finite_offset_returns_none(self, bad):
        e_x = _ent(
            **{
                "CBodyComponent.m_cellX": 1,
                "CBodyComponent.m_cellY": 1,
                "CBodyComponent.m_vecX": bad,
                "CBodyComponent.m_vecY": 0.0,
            }
        )
        e_y = _ent(
            **{
                "CBodyComponent.m_cellX": 1,
                "CBodyComponent.m_cellY": 1,
                "CBodyComponent.m_vecX": 0.0,
                "CBodyComponent.m_vecY": bad,
            }
        )
        assert _pos(e_x) is None
        assert _pos(e_y) is None


# ---------------------------------------------------------------------------
# _snapshot_hero
# ---------------------------------------------------------------------------


class TestSnapshotHero:
    def test_basic_snapshot(self):
        e = _hero("Axe", player_id=0)
        snap = _snapshot_hero(e, tick=100)
        assert snap is not None
        assert snap.player_id == 0
        assert snap.tick == 100
        assert snap.npc_name == "npc_dota_hero_axe"
        assert snap.level == 5
        assert snap.xp == 1000
        assert snap.hp == 600

    def test_hot_snapshot_path_bypasses_public_entity_get(self, monkeypatch):
        entity = _hero("Axe", player_id=2)

        def fail(*_args):
            raise AssertionError("snapshot fell back through Entity.get")

        monkeypatch.setattr(Entity, "get", fail)

        snap = _snapshot_hero(entity, tick=100)

        assert snap is not None
        assert snap.player_id == 2

    def test_player_id_halved(self):
        e = _hero("Pudge", player_id=3)
        snap = _snapshot_hero(e, tick=0)
        assert snap is not None
        assert snap.player_id == 3

    def test_negative_player_id_returns_none(self):
        e = _ent("CDOTA_Unit_Hero_Axe", **{"m_nPlayerID": -2})
        snap = _snapshot_hero(e, tick=0)
        assert snap is None

    def test_missing_player_id_returns_none(self):
        e = _ent("CDOTA_Unit_Hero_Axe")
        snap = _snapshot_hero(e, tick=0)
        assert snap is None

    def test_fallback_to_m_iPlayerID(self):
        e = _ent("CDOTA_Unit_Hero_Axe", **{"m_iPlayerID": 2})
        snap = _snapshot_hero(e, tick=0)
        assert snap is not None
        assert snap.player_id == 2

    def test_gold_zero_by_default(self):
        snap = _snapshot_hero(_hero("Axe"), tick=0)
        assert snap is not None
        assert snap.gold == 0
        assert snap.net_worth == 0

    def test_pos_included_when_available(self):
        e = _hero(
            "Axe",
            **{
                "CBodyComponent.m_cellX": 5,
                "CBodyComponent.m_cellY": 10,
                "CBodyComponent.m_vecX": 1.0,
                "CBodyComponent.m_vecY": 2.0,
            },
        )
        snap = _snapshot_hero(e, tick=0)
        assert snap is not None
        assert snap.x == 5 * 128 + 1.0
        assert snap.y == 10 * 128 + 2.0

    def test_pos_none_when_missing(self):
        e = _hero("Axe")
        snap = _snapshot_hero(e, tick=0)
        assert snap is not None
        assert snap.x is None
        assert snap.y is None

    @pytest.mark.parametrize("bad", [float("inf"), float("-inf"), float("nan"), -0.0])
    def test_non_finite_mana_defaults_zero(self, bad):
        e = _hero("Axe", **{"m_flMana": bad, "m_flMaxMana": bad})
        snap = _snapshot_hero(e, tick=0)
        assert snap is not None
        assert snap.mana == 0.0
        assert snap.max_mana == 0.0
        assert math.copysign(1.0, snap.mana) > 0
        assert math.copysign(1.0, snap.max_mana) > 0

    def test_camelcase_class_name_converted(self):
        e = _ent(
            "CDOTA_Unit_Hero_TemplarAssassin",
            **{
                "m_nPlayerID": 0,
                "m_iTeamNum": 2,
                "m_nCurrentLevel": 1,
                "m_iCurrentXP": 0,
                "m_iHealth": 100,
                "m_iMaxHealth": 100,
                "m_flMana": 0.0,
                "m_flMaxMana": 0.0,
                "m_iLastHitCount": 0,
                "m_iDenies": 0,
            },
        )
        snap = _snapshot_hero(e, tick=0)
        assert snap is not None
        assert snap.npc_name == "npc_dota_hero_templar_assassin"

    def test_underscore_class_name_converted(self):
        # "Shadow_Demon" → ending.replace("_","") = "ShadowDemon"
        # → re.sub camelCase → "_shadow_demon" → "npc_dota_hero_shadow_demon"
        e = _ent(
            "CDOTA_Unit_Hero_Shadow_Demon",
            **{
                "m_nPlayerID": 0,
                "m_iTeamNum": 3,
                "m_nCurrentLevel": 1,
                "m_iCurrentXP": 0,
                "m_iHealth": 100,
                "m_iMaxHealth": 100,
                "m_flMana": 0.0,
                "m_flMaxMana": 0.0,
                "m_iLastHitCount": 0,
                "m_iDenies": 0,
            },
        )
        snap = _snapshot_hero(e, tick=0)
        assert snap is not None
        assert snap.npc_name == "npc_dota_hero_shadow_demon"


# ---------------------------------------------------------------------------
# PlayerExtractor._on_entity — hero registration / deletion
# ---------------------------------------------------------------------------


class TestOnEntityHero:
    def test_hero_registered_on_created(self):
        ext = PlayerExtractor()
        parser = FakeParser()
        ext.attach(parser)
        e = _hero("Axe", index=5)
        ext._on_entity(e, EntityOp.CREATED)
        assert 5 in ext._heroes
        assert ext._hero_to_pid("npc_dota_hero_axe") == 0

    def test_hero_removed_on_deleted(self):
        ext = PlayerExtractor()
        parser = FakeParser()
        ext.attach(parser)
        e = _hero("Axe", index=5)
        ext._on_entity(e, EntityOp.CREATED)
        ext._on_entity(e, EntityOp.DELETED)
        assert 5 not in ext._heroes

    def test_hero_alias_normalization_is_cached_by_class(self):
        ext = PlayerExtractor()
        parser = FakeParser()
        ext.attach(parser)

        ext._on_entity(_hero("TemplarAssassin", index=5), EntityOp.CREATED)
        ext._on_entity(_hero("TemplarAssassin", index=6), EntityOp.CREATED)

        assert ext._hero_aliases_by_class == {
            "CDOTA_Unit_Hero_TemplarAssassin": (
                "npc_dota_hero_templarassassin",
                "npc_dota_hero_templar_assassin",
            )
        }

    def test_recycled_hero_slot_removes_only_old_identity(self):
        ext = PlayerExtractor()
        parser = FakeParser()
        ext.attach(parser)
        old = _hero("Axe", index=5, serial=1)
        replacement = _hero("Pudge", index=5, serial=2)

        ext._on_entity(old, EntityOp.CREATED)
        ext._on_entity(replacement, EntityOp.CREATED)
        ext._on_entity(old, EntityOp.DELETED)

        assert ext._heroes[5] is replacement
        assert ext._hero_to_pid("npc_dota_hero_pudge") == 0

    def test_hero_names_survive_entity_deletion(self):
        # OpenDota never clears name_to_slot; late combat-log entries naming a
        # deleted hero entity must still resolve.
        ext = PlayerExtractor()
        ext.attach(FakeParser())
        axe = _hero("Axe", player_id=3, index=5)

        ext._on_entity(axe, EntityOp.CREATED)
        ext._on_entity(axe, EntityOp.DELETED)

        assert ext._hero_to_pid("npc_dota_hero_axe") == 3

    def test_controller_registered(self):
        ext = PlayerExtractor()
        parser = FakeParser()
        ext.attach(parser)
        e = _ent("CDOTAPlayerController", **{"m_nPlayerID": 1})
        ext._on_entity(e, EntityOp.CREATED)
        assert 1 in ext._controllers

    def test_controller_fallback_to_m_iPlayerID(self):
        ext = PlayerExtractor()
        parser = FakeParser()
        ext.attach(parser)
        e = _ent("CDOTAPlayerController", **{"m_iPlayerID": 2})
        ext._on_entity(e, EntityOp.CREATED)
        assert 2 in ext._controllers

    def test_controller_deleted(self):
        ext = PlayerExtractor()
        parser = FakeParser()
        ext.attach(parser)
        e = _ent("CDOTAPlayerController", **{"m_nPlayerID": 0})
        ext._on_entity(e, EntityOp.CREATED)
        ext._on_entity(e, EntityOp.DELETED)
        assert 0 not in ext._controllers

    def test_data_radiant_registered(self):
        ext = PlayerExtractor()
        parser = FakeParser()
        ext.attach(parser)
        e = _ent("CDOTADataRadiant")
        ext._on_entity(e, EntityOp.CREATED)
        assert ext._data_radiant is e

    def test_data_radiant_underscore_variant(self):
        ext = PlayerExtractor()
        parser = FakeParser()
        ext.attach(parser)
        e = _ent("CDOTA_DataRadiant")
        ext._on_entity(e, EntityOp.CREATED)
        assert ext._data_radiant is e

    def test_data_dire_registered(self):
        ext = PlayerExtractor()
        parser = FakeParser()
        ext.attach(parser)
        e = _ent("CDOTADataDire")
        ext._on_entity(e, EntityOp.CREATED)
        assert ext._data_dire is e

    def test_data_dire_deleted(self):
        ext = PlayerExtractor()
        parser = FakeParser()
        ext.attach(parser)
        e = _ent("CDOTADataDire")
        ext._on_entity(e, EntityOp.CREATED)
        ext._on_entity(e, EntityOp.DELETED)
        assert ext._data_dire is None

    def test_player_resource_registered(self):
        ext = PlayerExtractor()
        parser = FakeParser()
        ext.attach(parser)
        e = _ent("CDOTA_PlayerResource")
        ext._on_entity(e, EntityOp.CREATED)
        assert ext._player_resource is e

    def test_player_resource_deleted(self):
        ext = PlayerExtractor()
        parser = FakeParser()
        ext.attach(parser)
        e = _ent("CDOTA_PlayerResource")
        ext._on_entity(e, EntityOp.CREATED)
        ext._on_entity(e, EntityOp.DELETED)
        assert ext._player_resource is None

    def test_unknown_class_ignored(self):
        ext = PlayerExtractor()
        parser = FakeParser()
        ext.attach(parser)
        e = _ent("SomeRandomClass")
        ext._on_entity(e, EntityOp.CREATED)
        assert ext._heroes == {}
        assert ext._controllers == {}


# ---------------------------------------------------------------------------
# PlayerExtractor.hero_pos
# ---------------------------------------------------------------------------


class TestHeroNameOwnership:
    """Combat-log hero names belong to the player's own hero (OpenDota name_to_slot).

    Dark Seer's Wall of Replica spawns ``CDOTA_Unit_Hero_<Target>`` illusions
    that carry Dark Seer's player ID (seen on replay 8974053011).
    """

    _LIFE_STEALER = "npc_dota_hero_life_stealer"

    def _ext_with_selected_heroes(self):
        ext = PlayerExtractor()
        parser = FakeParser()
        life_stealer = _hero("Life_Stealer", player_id=4, index=11)
        dark_seer = _hero("DarkSeer", player_id=7, index=12)
        parser.entity_manager = FakeEntityManager({101: life_stealer, 202: dark_seer})
        ext.attach(parser)
        ext._player_resource = _ent(
            "CDOTA_PlayerResource",
            **{
                "m_vecPlayerTeamData.0004.m_hSelectedHero": 101,
                "m_vecPlayerTeamData.0007.m_hSelectedHero": 202,
            },
        )
        ext._register_hero_names(life_stealer, life_stealer.get_class_name())
        ext._register_hero_names(dark_seer, dark_seer.get_class_name())
        return ext

    def test_enemy_illusion_does_not_steal_the_name(self):
        ext = self._ext_with_selected_heroes()
        wall_illusion = _hero("Life_Stealer", player_id=7, index=30)

        ext._register_hero_names(wall_illusion, wall_illusion.get_class_name())

        assert ext._hero_to_pid(self._LIFE_STEALER) == 4

    def test_deleted_illusion_does_not_orphan_the_name(self):
        ext = self._ext_with_selected_heroes()
        wall_illusion = _hero("Life_Stealer", player_id=7, index=30)
        ext._heroes[30] = wall_illusion

        ext._register_hero_names(wall_illusion, wall_illusion.get_class_name())
        ext._on_entity(wall_illusion, EntityOp.DELETED)

        assert ext._hero_to_pid(self._LIFE_STEALER) == 4

    def test_first_claim_holds_until_the_hero_handle_is_known(self):
        ext = PlayerExtractor()
        ext.attach(FakeParser())
        real = _hero("Life_Stealer", player_id=4, index=11)
        illusion = _hero("Life_Stealer", player_id=7, index=30)

        ext._register_hero_names(real, real.get_class_name())
        ext._register_hero_names(illusion, illusion.get_class_name())

        assert ext._hero_to_pid(self._LIFE_STEALER) == 4

    def test_own_hero_replaces_an_earlier_provisional_claim(self):
        ext = PlayerExtractor()
        parser = FakeParser()
        real = _hero("Life_Stealer", player_id=4, index=11)
        illusion = _hero("Life_Stealer", player_id=7, index=30)
        parser.entity_manager = FakeEntityManager({101: real})
        ext.attach(parser)

        ext._register_hero_names(illusion, illusion.get_class_name())
        ext._player_resource = _ent(
            "CDOTA_PlayerResource", **{"m_vecPlayerTeamData.0004.m_hSelectedHero": 101}
        )
        ext._register_hero_names(real, real.get_class_name())

        assert ext._hero_to_pid(self._LIFE_STEALER) == 4

    def test_gold_goes_to_the_real_hero_while_an_illusion_exists(self):
        from gem.combat.aggregator import _CombatAggregator
        from gem.combat.log import CombatLogEntry

        ext = self._ext_with_selected_heroes()
        wall_illusion = _hero("Life_Stealer", player_id=7, index=30)
        ext._register_hero_names(wall_illusion, wall_illusion.get_class_name())
        agg = _CombatAggregator(ext)

        agg.on_entry(
            CombatLogEntry(
                tick=100,
                log_type="GOLD",
                target_name=self._LIFE_STEALER,
                value=300,
                gold_reason=12,
            )
        )

        assert agg.players[4].gold_reasons == {"12": 300}
        assert 7 not in agg.players


class TestHeroPos:
    def test_returns_position_when_tracked(self):
        ext = PlayerExtractor()
        parser = FakeParser(tick=0)
        ext.attach(parser)
        e = _hero(
            "Axe",
            **{
                "CBodyComponent.m_cellX": 3,
                "CBodyComponent.m_cellY": 4,
                "CBodyComponent.m_vecX": 0.0,
                "CBodyComponent.m_vecY": 0.0,
            },
        )
        ext._on_entity(e, EntityOp.CREATED)
        pos = ext.hero_pos("npc_dota_hero_axe")
        assert pos is not None
        assert pos[0] == 3 * 128

    def test_returns_none_for_unknown_hero(self):
        ext = PlayerExtractor()
        parser = FakeParser()
        ext.attach(parser)
        assert ext.hero_pos("npc_dota_hero_nonexistent") is None

    def test_prefers_selected_hero_handle_over_last_seen_hero_entity(self):
        ext = PlayerExtractor()
        parser = FakeParser()
        real = _hero(
            "Sven",
            player_id=0,
            index=11,
            **{
                "CBodyComponent.m_cellX": 5,
                "CBodyComponent.m_cellY": 6,
                "CBodyComponent.m_vecX": 1.0,
                "CBodyComponent.m_vecY": 2.0,
            },
        )
        illusion = _hero(
            "Sven",
            player_id=0,
            index=22,
            **{
                "CBodyComponent.m_cellX": 8,
                "CBodyComponent.m_cellY": 9,
                "CBodyComponent.m_vecX": 3.0,
                "CBodyComponent.m_vecY": 4.0,
            },
        )
        parser.entity_manager = FakeEntityManager({123: real})
        ext.attach(parser)
        ext._player_resource = _ent(
            "CDOTA_PlayerResource", **{"m_vecPlayerTeamData.0000.m_hSelectedHero": 123}
        )
        ext._register_hero_names(real, real.get_class_name())
        ext._register_hero_names(illusion, illusion.get_class_name())
        assert ext.hero_pos("npc_dota_hero_sven") == (5 * 128 + 1.0, 6 * 128 + 2.0)


# ---------------------------------------------------------------------------
# PlayerExtractor._maybe_sample and _sample
# ---------------------------------------------------------------------------


class TestMaybeSample:
    def test_entity_sampling_check_runs_once_per_tick(self):
        ext = PlayerExtractor()
        parser = FakeParser(tick=300)
        ext.attach(parser)
        calls = []
        ext._maybe_sample = lambda: calls.append(parser.tick)  # type: ignore[method-assign]

        ext._on_entity(_hero("Axe", index=1), EntityOp.UPDATED)
        ext._on_entity(_ent("CDOTADataRadiant"), EntityOp.UPDATED)
        ext._on_entity(_ent("CDOTAGamerulesProxy"), EntityOp.UPDATED)
        parser.tick = 301
        ext._on_entity(_ent("CDOTADataDire"), EntityOp.UPDATED)

        assert calls == [300, 301]

    def test_deletion_does_not_consume_tick_sampling_check(self):
        ext = PlayerExtractor()
        parser = FakeParser(tick=300)
        ext.attach(parser)
        hero = _hero("Axe", index=1, serial=2)
        ext._heroes[1] = hero
        calls = []
        ext._maybe_sample = lambda: calls.append(parser.tick)  # type: ignore[method-assign]

        ext._on_entity(hero, EntityOp.DELETED)
        ext._on_entity(_ent("CDOTADataRadiant"), EntityOp.UPDATED)

        assert calls == [300]

    def test_game_start_preserves_late_minute_zero_sample(self):
        ext = PlayerExtractor(sample_interval=0)
        parser = FakeParser(tick=300, game_time_s=None)
        ext.attach(parser)
        samples = []
        ext._sample = (  # type: ignore[method-assign]
            lambda tick, minute=False: samples.append((tick, minute))
        )

        ext._on_entity(_hero("Axe", index=1), EntityOp.UPDATED)
        parser.game_time_s = 0
        ext._on_game_start(parser.tick)
        ext._on_entity(_ent("CDOTAGamerulesProxy"), EntityOp.UPDATED)

        assert samples == [(300, False), (300, True)]

    def test_game_start_leaves_first_entity_to_take_minute_zero_sample(self):
        ext = PlayerExtractor(sample_interval=9999)
        parser = FakeParser(tick=300, game_time_s=0)
        ext.attach(parser)
        samples = []
        ext._sample = (  # type: ignore[method-assign]
            lambda tick, minute=False: samples.append((tick, minute))
        )

        ext._on_game_start(parser.tick)
        assert samples == []

        ext._on_entity(_ent("CDOTAGamerulesProxy"), EntityOp.UPDATED)

        assert samples == [(300, True)]

    def test_sample_taken_when_interval_elapsed(self):
        ext = PlayerExtractor(sample_interval=100)
        parser = FakeParser(tick=200)
        ext.attach(parser)
        ext._last_sample = 0
        e = _hero("Axe")
        ext._heroes[0] = e
        ext._maybe_sample()
        assert len(ext.snapshots) == 1

    def test_sample_skipped_when_too_soon(self):
        ext = PlayerExtractor(sample_interval=100)
        parser = FakeParser(tick=50)
        ext.attach(parser)
        ext._last_sample = 0
        e = _hero("Axe")
        ext._heroes[0] = e
        ext._maybe_sample()
        assert len(ext.snapshots) == 0

    def test_sample_without_parser_does_nothing(self):
        ext = PlayerExtractor()
        ext._parser = None
        ext._maybe_sample()  # should not raise

    def test_sampling_stops_after_game_end_tick(self):
        ext = PlayerExtractor(sample_interval=0)
        parser = FakeParser(tick=100)
        ext.attach(parser)
        ext._heroes[0] = _hero("Axe")
        ext._on_game_end(100)
        parser.tick = 130
        ext._maybe_sample()
        assert len(ext.snapshots) == 1

    def test_game_end_forces_final_snapshot(self):
        ext = PlayerExtractor(sample_interval=100)
        parser = FakeParser(tick=250)
        ext.attach(parser)
        ext._heroes[0] = _hero("Axe")
        ext._last_sample = 200
        ext._on_game_end(250)
        assert ext._game_end_tick == 250
        assert len(ext.snapshots) == 1
        assert ext.snapshots[0].tick == 250

    def test_current_gold_is_reliable_plus_unreliable(self):
        # Current replays have no m_iGold on CDOTAPlayerController; current
        # gold lives in the team data entity as reliable + unreliable gold.
        ext = PlayerExtractor(sample_interval=0)
        parser = FakeParser(tick=100)
        ext.attach(parser)
        hero = _hero("Axe", player_id=0)
        data = _ent(
            "CDOTA_DataRadiant",
            **{
                "m_vecDataTeam.0000.m_iTotalEarnedGold": 3000,
                "m_vecDataTeam.0000.m_iReliableGold": 400,
                "m_vecDataTeam.0000.m_iUnreliableGold": 100,
                # Another slot's gold must not leak into slot 0.
                "m_vecDataTeam.0001.m_iReliableGold": 9999,
            },
        )
        ext._heroes[0] = hero
        ext._data_radiant = data
        ext._player_team_slot[0] = 0
        ext._last_sample = -999
        ext._sample(100)
        snap = ext.snapshots[0]
        assert snap.gold == 500
        assert snap.total_earned_gold == 3000

    def test_current_gold_uses_team_slot_offset(self):
        ext = PlayerExtractor(sample_interval=0)
        parser = FakeParser(tick=100)
        ext.attach(parser)
        ext._heroes[0] = _hero("Axe", player_id=0)
        ext._data_radiant = _ent(
            "CDOTA_DataRadiant",
            **{
                "m_vecDataTeam.0003.m_iReliableGold": 0,
                "m_vecDataTeam.0003.m_iUnreliableGold": 250,
                "m_vecDataTeam.0003.m_iDenyCount": 7,
            },
        )
        ext._player_team_slot[0] = 3
        ext._last_sample = -999
        ext._sample(100)
        snap = ext.snapshots[0]
        assert snap.gold == 250
        assert snap.dn == 7

    def test_data_radiant_overlay(self):
        ext = PlayerExtractor(sample_interval=0)
        parser = FakeParser(tick=100)
        ext.attach(parser)
        hero = _hero("Axe", player_id=0)  # team=2 → radiant
        data = _ent(
            "CDOTADataRadiant",
            **{
                "m_vecDataTeam.0000.m_iNetWorth": 2000,
                "m_vecDataTeam.0000.m_iTotalEarnedGold": 3000,
                "m_vecDataTeam.0000.m_iLastHitCount": 50,
                "m_vecDataTeam.0000.m_iDenyCount": 5,
            },
        )
        ext._heroes[0] = hero
        ext._data_radiant = data
        ext._player_team_slot[0] = 0
        ext._last_sample = -999
        ext._sample(100)
        snap = ext.snapshots[0]
        assert snap.net_worth == 2000
        assert snap.gold == 0
        assert snap.total_earned_gold == 3000
        assert snap.lh == 50
        assert snap.dn == 5

    def test_data_dire_overlay(self):
        ext = PlayerExtractor(sample_interval=0)
        parser = FakeParser(tick=100)
        ext.attach(parser)
        # team=3 → dire, player_id=5 (team slot 0)
        hero = _ent(
            "CDOTA_Unit_Hero_Axe",
            **{
                "m_nPlayerID": 5,
                "m_iTeamNum": 3,
                "m_nCurrentLevel": 1,
                "m_iCurrentXP": 0,
                "m_iHealth": 100,
                "m_iMaxHealth": 100,
                "m_flMana": 0.0,
                "m_flMaxMana": 0.0,
                "m_iLastHitCount": 0,
                "m_iDenies": 0,
            },
        )
        data = _ent(
            "CDOTADataDire",
            **{
                "m_vecDataTeam.0000.m_iNetWorth": 1800,
                "m_vecDataTeam.0000.m_iLastHitCount": 30,
                "m_vecDataTeam.0000.m_iDenyCount": 2,
            },
        )
        ext._heroes[0] = hero
        ext._data_dire = data
        ext._player_team_slot[5] = 0
        ext._last_sample = -999
        ext._sample(100)
        snap = ext.snapshots[0]
        assert snap.net_worth == 1800
        assert snap.lh == 30

    def test_sample_prefers_selected_hero_handle_and_dedupes_player(self):
        from gem.state.string_table import StringTables

        ext = PlayerExtractor(sample_interval=0)
        parser = FakeParser(tick=100)
        real = _hero(
            "Sven",
            player_id=0,
            index=11,
            **{
                "CBodyComponent.m_cellX": 5,
                "CBodyComponent.m_cellY": 6,
                "CBodyComponent.m_vecX": 1.0,
                "CBodyComponent.m_vecY": 2.0,
            },
        )
        illusion = _hero(
            "Sven",
            player_id=0,
            index=22,
            **{
                "CBodyComponent.m_cellX": 8,
                "CBodyComponent.m_cellY": 9,
                "CBodyComponent.m_vecX": 3.0,
                "CBodyComponent.m_vecY": 4.0,
            },
        )
        parser.entity_manager = FakeEntityManager({123: real})
        parser.string_tables = StringTables()
        ext.attach(parser)
        ext._heroes[11] = real
        ext._heroes[22] = illusion
        ext._player_resource = _ent(
            "CDOTA_PlayerResource", **{"m_vecPlayerTeamData.0000.m_hSelectedHero": 123}
        )
        ext._sample(100)
        assert len(ext.snapshots) == 1
        assert ext.snapshots[0].x == 5 * 128 + 1.0
        assert ext.snapshots[0].y == 6 * 128 + 2.0


# ---------------------------------------------------------------------------
# PlayerExtractor.time_series
# ---------------------------------------------------------------------------


class TestTimeSeries:
    def test_empty_snapshots(self):
        ext = PlayerExtractor()
        ts = ext.time_series(0)
        assert isinstance(ts, PlayerTimeSeries)
        assert ts.ticks == []

    def test_filters_by_player_id(self):
        ext = PlayerExtractor()
        ext.snapshots = [
            PlayerStateSnapshot(
                tick=100,
                player_id=0,
                npc_name="",
                team=2,
                level=1,
                xp=0,
                gold=100,
                net_worth=200,
                lh=5,
                dn=1,
                hp=600,
                max_hp=700,
                mana=100.0,
                max_mana=200.0,
                x=None,
                y=None,
            ),
            PlayerStateSnapshot(
                tick=100,
                player_id=1,
                npc_name="",
                team=2,
                level=1,
                xp=0,
                gold=200,
                net_worth=300,
                lh=3,
                dn=0,
                hp=500,
                max_hp=600,
                mana=50.0,
                max_mana=100.0,
                x=None,
                y=None,
            ),
        ]
        ts = ext.time_series(0)
        assert ts.ticks == [100]
        assert ts.gold_t == [100]

    def test_time_series_fields(self):
        ext = PlayerExtractor()
        ext.snapshots = [
            PlayerStateSnapshot(
                tick=150,
                player_id=2,
                npc_name="",
                team=3,
                level=5,
                xp=1000,
                gold=500,
                net_worth=1500,
                lh=20,
                dn=3,
                hp=400,
                max_hp=700,
                mana=200.0,
                max_mana=400.0,
                x=1.0,
                y=2.0,
            ),
        ]
        ts = ext.time_series(2)
        assert ts.ticks == [150]
        assert ts.gold_t == [500]
        assert ts.net_worth_t == [1500]
        assert ts.lh_t == [20]
        assert ts.dn_t == [3]
        assert ts.xp_t == [1000]
        assert ts.hp_t == [400]
        assert ts.max_hp_t == [700]
        assert ts.mana_t == [200.0]
        assert ts.max_mana_t == [400.0]
        assert ts.x_t == [1.0]
        assert ts.y_t == [2.0]

    def test_minute_time_series_deduplicates_by_game_time_when_present(self):
        ext = PlayerExtractor()
        ext._game_start_tick = 0
        ext._minute_snaps = [
            PlayerStateSnapshot(
                tick=1800,
                game_time_s=60,
                player_id=0,
                npc_name="",
                team=2,
                level=1,
                xp=0,
                gold=100,
                net_worth=200,
                lh=5,
                dn=1,
                hp=600,
                max_hp=700,
                mana=100.0,
                max_mana=200.0,
                x=None,
                y=None,
            ),
            PlayerStateSnapshot(
                tick=99999,
                game_time_s=60,
                player_id=0,
                npc_name="",
                team=2,
                level=1,
                xp=0,
                gold=250,
                net_worth=350,
                lh=6,
                dn=1,
                hp=600,
                max_hp=700,
                mana=100.0,
                max_mana=200.0,
                x=None,
                y=None,
            ),
            PlayerStateSnapshot(
                tick=3600,
                game_time_s=120,
                player_id=0,
                npc_name="",
                team=2,
                level=1,
                xp=0,
                gold=300,
                net_worth=400,
                lh=7,
                dn=1,
                hp=600,
                max_hp=700,
                mana=100.0,
                max_mana=200.0,
                x=None,
                y=None,
            ),
        ]

        ts = ext.minute_time_series(0)

        assert ts.ticks == [99999, 3600]
        assert ts.game_times_s == [60, 120]
        assert ts.gold_t == [250, 300]

    def test_maybe_sample_uses_parser_game_time_for_minute_boundaries(self):
        ext = PlayerExtractor(sample_interval=9999)
        parser = FakeParser(tick=1200, game_time_s=60)
        ext.attach(parser)
        ext._game_start_tick = 1000
        ext._heroes[0] = _hero("Axe")

        ext._maybe_sample()

        assert len(ext._minute_snaps) == 1
        assert ext._minute_snaps[0].game_time_s == 60

    def test_maybe_sample_skips_non_boundary_parser_game_time(self):
        ext = PlayerExtractor(sample_interval=9999)
        parser = FakeParser(tick=1200, game_time_s=61)
        ext.attach(parser)
        ext._game_start_tick = 1000
        ext._heroes[0] = _hero("Axe")

        ext._maybe_sample()

        assert ext._minute_snaps == []

    def test_gamerules_update_can_trigger_minute_sample(self):
        ext = PlayerExtractor(sample_interval=9999)
        parser = FakeParser(tick=1200, game_time_s=60)
        ext.attach(parser)
        ext._game_start_tick = 1000
        ext._heroes[0] = _hero("Axe")

        ext._on_entity(_ent("CDOTAGamerulesProxy"), EntityOp.UPDATED)

        assert len(ext._minute_snaps) == 1
        assert ext._minute_snaps[0].game_time_s == 60


# ---------------------------------------------------------------------------
# PlayerExtractor._read_abilities — no parser / no entity_manager / no table
# ---------------------------------------------------------------------------


class TestReadAbilities:
    def test_no_parser_returns_empty(self):
        ext = PlayerExtractor()
        ext._parser = None
        assert ext._read_abilities(_hero("Axe")) == {}

    def test_no_entity_manager_returns_empty(self):
        ext = PlayerExtractor()
        parser = FakeParser()
        parser.entity_manager = None
        ext.attach(parser)
        assert ext._read_abilities(_hero("Axe")) == {}

    def test_no_entity_names_table_returns_empty(self):
        from gem.state.string_table import StringTables

        ext = PlayerExtractor()
        parser = FakeParser()
        parser.entity_manager = object()  # non-None
        parser.string_tables = StringTables()  # no EntityNames table
        ext.attach(parser)
        assert ext._read_abilities(_hero("Axe")) == {}

    def test_no_string_tables_returns_empty(self):
        ext = PlayerExtractor()
        parser = FakeParser()
        parser.entity_manager = FakeEntityManager(
            {123: _ent("CDOTA_Ability_LoneDruid_SpiritLink", **{"m_iLevel": 4})}
        )
        ext.attach(parser)

        hero = _hero("LoneDruid", **{"m_vecAbilities.0000": 123})
        assert ext._read_abilities(hero) == {}

    def test_uses_name_string_table_index(self):
        from gem.state.string_table import StringTable, StringTables

        entity_names = StringTable(index=0, name="EntityNames")
        entity_names.items[7] = ("lone_druid_spirit_link", b"")
        tables = StringTables()
        tables.add(entity_names)

        ext = PlayerExtractor()
        parser = FakeParser()
        parser.entity_manager = FakeEntityManager(
            {
                123: _ent(
                    "CDOTA_Ability_LoneDruid_SpiritLink",
                    **{
                        "m_iLevel": 4,
                        "m_pEntity.m_nameStringTableIndex": 7,
                    },
                )
            }
        )
        parser.string_tables = tables
        ext.attach(parser)

        hero = _hero("LoneDruid", **{"m_vecAbilities.0000": 123})
        assert ext._read_abilities(hero) == {"lone_druid_spirit_link": 4}

    def test_falls_back_to_name_stringable_index(self):
        from gem.state.string_table import StringTable, StringTables

        entity_names = StringTable(index=0, name="EntityNames")
        entity_names.items[7] = ("lone_druid_spirit_link", b"")
        tables = StringTables()
        tables.add(entity_names)

        ext = PlayerExtractor()
        parser = FakeParser()
        parser.entity_manager = FakeEntityManager(
            {
                123: _ent(
                    "CDOTA_Ability_LoneDruid_SpiritLink",
                    **{
                        "m_iLevel": 4,
                        "m_pEntity.m_nameStringableIndex": 7,
                    },
                )
            }
        )
        parser.string_tables = tables
        ext.attach(parser)

        hero = _hero("LoneDruid", **{"m_hAbilities.0000": 123})
        assert ext._read_abilities(hero) == {"lone_druid_spirit_link": 4}

    def test_name_string_table_index_takes_precedence(self):
        from gem.state.string_table import StringTable, StringTables

        entity_names = StringTable(index=0, name="EntityNames")
        entity_names.items[7] = ("table_index_name", b"")
        entity_names.items[8] = ("stringable_index_name", b"")
        tables = StringTables()
        tables.add(entity_names)

        ext = PlayerExtractor()
        parser = FakeParser()
        parser.entity_manager = FakeEntityManager(
            {
                123: _ent(
                    "CDOTA_Ability_LoneDruid_SpiritLink",
                    **{
                        "m_iLevel": 4,
                        "m_pEntity.m_nameStringTableIndex": 7,
                        "m_pEntity.m_nameStringableIndex": 8,
                    },
                )
            }
        )
        parser.string_tables = tables
        ext.attach(parser)

        hero = _hero("LoneDruid", **{"m_hAbilities.0000": 123})
        assert ext._read_abilities(hero) == {"table_index_name": 4}

    def test_missing_entity_name_does_not_use_class_name_fallback(self):
        from gem.state.string_table import StringTables

        ext = PlayerExtractor()
        parser = FakeParser()
        parser.entity_manager = FakeEntityManager(
            {
                123: _ent(
                    "CDOTA_Ability_LoneDruid_SpiritLink",
                    **{
                        "m_iLevel": 4,
                        "m_pEntity.m_nameStringTableIndex": 7,
                    },
                )
            }
        )
        parser.string_tables = StringTables()
        ext.attach(parser)

        hero = _hero("LoneDruid", **{"m_vecAbilities.0000": 123})
        assert ext._read_abilities(hero) == {}

    def test_ignores_unleveled_abilities(self):
        from gem.state.string_table import StringTable, StringTables

        entity_names = StringTable(index=0, name="EntityNames")
        entity_names.items[7] = ("generic_hidden", b"")
        tables = StringTables()
        tables.add(entity_names)

        ext = PlayerExtractor()
        parser = FakeParser()
        parser.entity_manager = FakeEntityManager(
            {
                123: _ent(
                    "CDOTA_Ability_Generic_Hidden",
                    **{
                        "m_iLevel": 0,
                        "m_pEntity.m_nameStringTableIndex": 7,
                    },
                )
            }
        )
        parser.string_tables = tables
        ext.attach(parser)

        hero = _hero("LoneDruid", **{"m_vecAbilities.0000": 123})
        assert ext._read_abilities(hero) == {}


# ---------------------------------------------------------------------------
# PlayerExtractor._read_inventory — no parser / no entity_manager / no table
# ---------------------------------------------------------------------------


class TestReadInventory:
    def test_no_parser_returns_empty(self):
        ext = PlayerExtractor()
        ext._parser = None
        assert ext._read_inventory(_hero("Axe")) == {}

    def test_no_entity_manager_returns_empty(self):
        ext = PlayerExtractor()
        parser = FakeParser()
        parser.entity_manager = None
        ext.attach(parser)
        assert ext._read_inventory(_hero("Axe")) == {}

    def test_no_entity_names_table_returns_empty(self):
        from gem.state.string_table import StringTables

        ext = PlayerExtractor()
        parser = FakeParser()
        parser.entity_manager = object()
        parser.string_tables = StringTables()
        ext.attach(parser)
        assert ext._read_inventory(_hero("Axe")) == {}

    def test_resolves_items_via_name_string_table_index(self):
        # Regression: real item entities expose m_nameStringTableIndex (not the
        # older m_nameStringableIndex). Reading only the latter silently
        # returned an empty inventory for modern replays.
        from gem.state.string_table import StringTable, StringTables

        entity_names = StringTable(index=0, name="EntityNames")
        entity_names.items[7] = ("item_power_treads", b"")
        entity_names.items[8] = ("item_blink", b"")
        tables = StringTables()
        tables.add(entity_names)

        ext = PlayerExtractor()
        parser = FakeParser()
        parser.entity_manager = FakeEntityManager(
            {
                123: _ent("CDOTA_Item_PowerTreads", **{"m_pEntity.m_nameStringTableIndex": 7}),
                456: _ent("CDOTA_Item_Blink", **{"m_pEntity.m_nameStringTableIndex": 8}),
            }
        )
        parser.string_tables = tables
        ext.attach(parser)

        hero = _hero("Axe", **{"m_hItems.0000": 123, "m_hItems.0002": 456})
        assert ext._read_inventory(hero) == {0: "item_power_treads", 2: "item_blink"}

    def test_falls_back_to_name_stringable_index(self):
        from gem.state.string_table import StringTable, StringTables

        entity_names = StringTable(index=0, name="EntityNames")
        entity_names.items[7] = ("item_tango", b"")
        tables = StringTables()
        tables.add(entity_names)

        ext = PlayerExtractor()
        parser = FakeParser()
        parser.entity_manager = FakeEntityManager(
            {123: _ent("CDOTA_Item_Tango", **{"m_pEntity.m_nameStringableIndex": 7})}
        )
        parser.string_tables = tables
        ext.attach(parser)

        hero = _hero("Axe", **{"m_hItems.0000": 123})
        assert ext._read_inventory(hero) == {0: "item_tango"}

    def test_skips_empty_slots(self):
        from gem.state.string_table import StringTable, StringTables

        entity_names = StringTable(index=0, name="EntityNames")
        entity_names.items[7] = ("item_blink", b"")
        tables = StringTables()
        tables.add(entity_names)

        ext = PlayerExtractor()
        parser = FakeParser()
        parser.entity_manager = FakeEntityManager(
            {123: _ent("CDOTA_Item_Blink", **{"m_pEntity.m_nameStringTableIndex": 7})}
        )
        parser.string_tables = tables
        ext.attach(parser)

        # Slot 0 occupied; slot 1 is the empty-slot sentinel (0xFFFFFF).
        hero = _hero("Axe", **{"m_hItems.0000": 123, "m_hItems.0001": 0xFFFFFF})
        assert ext._read_inventory(hero) == {0: "item_blink"}


# ---------------------------------------------------------------------------
# PlayerExtractor._diff_inventory
# ---------------------------------------------------------------------------


class TestDiffInventory:
    def test_no_parser_skips(self):
        ext = PlayerExtractor()
        ext._parser = None
        ext._diff_inventory(_hero("Axe"), 0, "npc_dota_hero_axe", 0)
        # Should not raise

    def test_already_initialized_skips(self):
        ext = PlayerExtractor()
        parser = FakeParser()
        ext.attach(parser)
        ext._inventory_initialized.add(0)
        ext._diff_inventory(_hero("Axe"), 0, "npc_dota_hero_axe", 0)
        assert len(parser.combat_log.emitted) == 0

    def test_first_snapshot_sets_initialized(self):
        from gem.state.string_table import StringTables

        ext = PlayerExtractor()
        parser = FakeParser()
        parser.entity_manager = None  # _read_inventory will return {}
        parser.string_tables = StringTables()
        ext.attach(parser)
        ext._diff_inventory(_hero("Axe"), 0, "npc_dota_hero_axe", 100)
        assert 0 in ext._inventory_initialized
        assert ext.first_snapshot_tick[0] == 100


class TickStartParser(FakeParser):
    """FakeParser with the tick-start hook and OpenDota's chat-event clock."""

    def __init__(self, tick: int = 300):
        super().__init__(tick=tick)
        self.opendota_tick_start_raw_s: int | None = None
        self.opendota_start_s: int | None = None
        self.tick_start_callbacks = []

    def on_tick_start(self, callback):
        self.tick_start_callbacks.append(callback)

    def start_tick(self, tick: int, raw_s: int | None) -> None:
        self.tick = tick
        self.opendota_tick_start_raw_s = raw_s
        for callback in self.tick_start_callbacks:
            callback(tick)


class TestStartingInventoryAtTickStart:
    """Starting items follow OpenDota's once-a-second @OnTickStart interval."""

    def _setup(self, monkeypatch, heroes: dict[int, Entity]):
        ext = PlayerExtractor()
        parser = TickStartParser()
        ext.attach(parser)
        ext._player_resource = _ent("CDOTA_PlayerResource")
        monkeypatch.setattr(ext, "_canonical_hero_entity", lambda pid: heroes.get(pid))
        monkeypatch.setattr(
            ext, "_read_inventory", lambda hero: {0: "item_tango", 1: "item_branches"}
        )
        return ext, parser

    def test_emits_once_at_first_interval_with_hero(self, monkeypatch):
        heroes: dict[int, Entity] = {}
        ext, parser = self._setup(monkeypatch, heroes)
        parser.opendota_start_s = 1000
        parser.start_tick(100, 910)  # interval fires, no hero yet
        heroes[0] = _hero("Axe")
        parser.start_tick(110, 910)  # same second: interval does not fire again
        assert parser.combat_log.emitted == []
        parser.start_tick(130, 911)
        emitted = parser.combat_log.emitted
        assert [e.value_name for e in emitted] == ["item_tango", "item_branches"]
        assert all(e.tick == 130 and e.game_time_s == -89 for e in emitted)
        assert all(e.target_name == "npc_dota_hero_axe" for e in emitted)
        assert ext.first_snapshot_tick == {0: 130}
        parser.start_tick(160, 912)
        assert len(parser.combat_log.emitted) == 2

    def test_waits_for_player_resource(self, monkeypatch):
        ext, parser = self._setup(monkeypatch, {0: _hero("Axe")})
        player_resource = ext._player_resource
        ext._player_resource = None
        parser.opendota_start_s = 1000
        parser.start_tick(100, 910)
        assert parser.combat_log.emitted == []
        # The interval then catches up one second per tick start, as OpenDota's
        # nextInterval does, so the next tick start fires.
        ext._player_resource = player_resource
        parser.start_tick(101, 910)
        assert [e.game_time_s for e in parser.combat_log.emitted] == [-90, -90]

    def test_partial_roster_still_emits(self, monkeypatch):
        # A truncated replay or a custom match with fewer than ten players never
        # resolves the full roster remap; OpenDota's init does not require it.
        ext, parser = self._setup(monkeypatch, {0: _hero("Axe")})
        assert ext._resource_index_by_id == {}
        parser.opendota_start_s = 1000
        parser.start_tick(100, 911)
        assert [e.game_time_s for e in parser.combat_log.emitted] == [-89, -89]
        assert ext.first_snapshot_tick == {0: 100}

    def test_shifted_resource_row_does_not_claim_another_slot(self, monkeypatch):
        # Before the roster remap resolves, a coach row can shift PlayerResource
        # so slot 6's row holds player 5's hero. That hero must be recorded for
        # player 5 only, and slot 6 must stay open for its own hero.
        heroes: dict[int, Entity] = {6: _hero("Axe", player_id=5)}
        ext, parser = self._setup(monkeypatch, heroes)
        parser.opendota_start_s = 1000
        parser.start_tick(100, 911)
        assert ext.first_snapshot_tick == {5: 100}
        assert {e.target_name for e in parser.combat_log.emitted} == {"npc_dota_hero_axe"}

        # Once resolved, each slot reads its own hero; player 5 is not repeated.
        heroes.clear()
        heroes.update({5: _hero("Axe", player_id=5), 6: _hero("Lina", player_id=6)})
        parser.start_tick(130, 912)
        assert ext.first_snapshot_tick == {5: 100, 6: 130}
        assert [e.target_name for e in parser.combat_log.emitted].count("npc_dota_hero_axe") == 2

    def test_records_lane_samples_through_game_time_600(self, monkeypatch):
        hero = _hero(
            "Axe",
            **{
                "CBodyComponent.m_cellX": 100,
                "CBodyComponent.m_vecX": 64.0,
                "CBodyComponent.m_cellY": 70,
                "CBodyComponent.m_vecY": 0.0,
            },
        )
        ext, parser = self._setup(monkeypatch, {0: hero})
        parser.opendota_start_s = 1000
        parser.start_tick(100, 911)  # game time -89
        parser.start_tick(130, 1600)  # game time 600: still sampled
        parser.start_tick(160, 1601)  # game time 601: window closed
        assert ext.lane_samples == [
            (0, -89, 100 * 128 + 64.0, 70 * 128.0),
            (0, 600, 100 * 128 + 64.0, 70 * 128.0),
        ]

    def test_records_interval_samples_from_game_time_0_past_the_lane_window(self, monkeypatch):
        # OpenDota's teamfights and life_state_dead read every interval from
        # game time 0: position, total earned XP (team data) and m_lifeState.
        hero = _hero(
            "Axe",
            **{
                "m_iTeamNum": 2,
                "m_lifeState": 0,
                "CBodyComponent.m_cellX": 100,
                "CBodyComponent.m_vecX": 64.0,
                "CBodyComponent.m_cellY": 70,
                "CBodyComponent.m_vecY": 0.0,
            },
        )
        ext, parser = self._setup(monkeypatch, {0: hero})
        ext._data_radiant = _ent(
            "CDOTA_DataRadiant", **{team_data_field(0, "m_iTotalEarnedXP"): 4321}
        )
        parser.opendota_start_s = 1000
        parser.start_tick(100, 999)  # game time -1: not an expanded interval
        parser.start_tick(130, 1000)  # game time 0
        set_fields(hero, {"m_lifeState": 2})  # dead
        parser.start_tick(160, 1700)  # game time 700, past the lane window
        assert ext.interval_samples == [
            (130, 0, 0, 100 * 128 + 64.0, 70 * 128.0, 4321, 0),
            (160, 700, 0, 100 * 128 + 64.0, 70 * 128.0, 4321, 2),
        ]

    def test_interval_samples_before_the_anchor_are_timed_later(self, monkeypatch):
        ext, parser = self._setup(monkeypatch, {0: _hero("Axe")})
        parser.start_tick(100, 1000)  # game time 0, but the anchor is not known yet
        parser.opendota_start_s = 1000
        parser.start_tick(130, 1001)
        assert [(tick, t) for tick, t, *_ in ext.interval_samples] == [(100, 0), (130, 1)]

    def test_lane_samples_before_game_start_are_timed_later(self, monkeypatch):
        hero = _hero(
            "Axe",
            **{
                "CBodyComponent.m_cellX": 100,
                "CBodyComponent.m_vecX": 0.0,
                "CBodyComponent.m_cellY": 70,
                "CBodyComponent.m_vecY": 0.0,
            },
        )
        ext, parser = self._setup(monkeypatch, {0: hero})
        parser.start_tick(100, 911)
        assert ext.lane_samples == []
        parser.opendota_start_s = 1000
        parser.start_tick(130, 912)
        assert [(pid, t) for pid, t, _, _ in ext.lane_samples] == [(0, -89), (0, -88)]

    def test_buffered_lane_samples_past_window_are_dropped(self, monkeypatch):
        hero = _hero(
            "Axe",
            **{
                "CBodyComponent.m_cellX": 100,
                "CBodyComponent.m_vecX": 0.0,
                "CBodyComponent.m_cellY": 70,
                "CBodyComponent.m_vecY": 0.0,
            },
        )
        ext, parser = self._setup(monkeypatch, {0: hero})
        parser.start_tick(100, 1601)  # the anchor is only learned afterwards
        parser.opendota_start_s = 1000
        parser.start_tick(130, 1602)
        assert ext.lane_samples == []

    def test_times_entries_once_game_start_is_known(self, monkeypatch):
        ext, parser = self._setup(monkeypatch, {0: _hero("Axe")})
        parser.start_tick(100, 911)
        emitted = parser.combat_log.emitted
        assert len(emitted) == 2 and all(e.game_time_s is None for e in emitted)
        parser.opendota_start_s = 1000
        parser.start_tick(130, 912)
        assert all(e.game_time_s == -89 for e in emitted)

    def test_dense_snapshot_defers_to_tick_start(self, monkeypatch):
        ext, parser = self._setup(monkeypatch, {})
        calls = []
        monkeypatch.setattr(ext, "_diff_inventory", lambda *args: calls.append(args))
        monkeypatch.setattr(ext, "_read_abilities", lambda e: {})
        ext._heroes = {1: _hero("Axe")}
        parser.opendota_tick_start_raw_s = 911
        ext._sample(300)
        assert calls == []
        # Without OpenDota's clock, the first dense snapshot emits as before.
        parser.opendota_tick_start_raw_s = None
        ext._sample(330)
        assert len(calls) == 1

    def test_parser_without_tick_start_uses_dense_snapshot(self):
        ext = PlayerExtractor()
        ext.attach(FakeParser())
        assert ext._tick_start_inventory is False


# ---------------------------------------------------------------------------
# PlayerExtractor._refresh_team_slots
# ---------------------------------------------------------------------------


def _player_resource_fields(team_by_row: dict[int, int], extra: dict | None = None) -> dict:
    """Build CDOTA_PlayerResource state for the given resource rows.

    Args:
        team_by_row: resource-array index → team number (2/3 for players, 1/14
            for coaches). Each row also gets a team slot and an identity hero
            handle so a complete-scan remap can resolve.
        extra: additional ``field → value`` state to merge in.

    Returns:
        A ``**state`` dict for ``_ent``.
    """
    state: dict = {}
    for row, team in team_by_row.items():
        state[f"m_vecPlayerData.{row:04d}.m_iPlayerTeam"] = team
        state[f"m_vecPlayerTeamData.{row:04d}.m_iTeamSlot"] = row % 5
    if extra:
        state.update(extra)
    return state


class TestRefreshTeamSlots:
    def test_no_player_resource_does_nothing(self):
        ext = PlayerExtractor()
        ext._player_resource = None
        ext._refresh_team_slots()  # should not raise
        assert ext._player_team_slot == {}

    def test_reads_team_slots(self):
        ext = PlayerExtractor()
        # 10 players in rows 0-9 (5 Radiant, 5 Dire), no coach.
        teams = {row: (2 if row < 5 else 3) for row in range(10)}
        pr = _ent("CDOTA_PlayerResource", **_player_resource_fields(teams))
        ext._player_resource = pr
        ext._refresh_team_slots()
        assert ext._player_team_slot[0] == 0
        assert ext._player_team_slot[1] == 1
        # No coach → logical slot == resource index (identity remap).
        assert ext._resource_index(0) == 0
        assert ext._resource_index(9) == 9

    def test_coach_shifts_resource_indices(self):
        # A Radiant coach occupies resource row 5 (team 1). The 10 players live in
        # rows 0-4 and 6-10, so logical slots 5-9 map to resource rows 6-10.
        # Regression for K/D/A and team-slot misattribution in coached replays.
        ext = PlayerExtractor()
        teams = dict.fromkeys(range(5), 2)  # Radiant players rows 0-4
        teams[5] = 1  # coach (team 1) — must be skipped
        for row in range(6, 11):  # Dire players rows 6-10
            teams[row] = 3
        pr = _ent("CDOTA_PlayerResource", **_player_resource_fields(teams))
        ext._player_resource = pr
        ext._refresh_team_slots()
        # Logical Radiant slots map to rows 0-4.
        assert [ext._resource_index(i) for i in range(5)] == [0, 1, 2, 3, 4]
        # Logical Dire slots 5-9 skip the coach → rows 6-10 (not 5-9).
        assert [ext._resource_index(i) for i in range(5, 10)] == [6, 7, 8, 9, 10]

    def test_coach_shift_attributes_kda_to_correct_slot(self):
        # End-to-end: with a coach shift, _on_game_end must read K/D/A at the
        # remapped resource index, so logical Dire slot 5 gets the fifth Dire
        # player's stats (row 6), not the coach's row 5.
        ext = PlayerExtractor()
        teams = dict.fromkeys(range(5), 2)
        teams[5] = 1  # coach
        for row in range(6, 11):
            teams[row] = 3
        kda = {
            "m_vecPlayerTeamData.0005.m_iKills": 99,  # coach row — must NOT leak
            "m_vecPlayerTeamData.0006.m_iKills": 7,  # first Dire player (logical 5)
            "m_vecPlayerTeamData.0006.m_iDeaths": 2,
            "m_vecPlayerTeamData.0006.m_iAssists": 3,
        }
        pr = _ent("CDOTA_PlayerResource", **_player_resource_fields(teams, kda))
        ext.attach(FakeParser(tick=5000))
        ext._player_resource = pr
        ext._refresh_team_slots()
        ext._on_game_end(5000)
        assert ext.scoreboard[5] == (7, 2, 3)
        # The coach's 99 kills must never be attributed to any logical slot.
        assert all(k != 99 for (k, _d, _a) in ext.scoreboard.values())


# ---------------------------------------------------------------------------
# _HERO_CLASS_PREFIX constant
# ---------------------------------------------------------------------------


class TestHeroClassPrefix:
    def test_value(self):
        from gem.extractors.players import _HERO_CLASS_PREFIX

        assert _HERO_CLASS_PREFIX == "CDOTA_Unit_Hero_"

    def test_literal_not_duplicated_in_source(self):
        import inspect

        import gem.extractors.players as pm

        src = inspect.getsource(pm)
        # The raw string literal should appear at most once (the definition line)
        assert src.count('"CDOTA_Unit_Hero_"') <= 1


# ---------------------------------------------------------------------------
# PlayerExtractor — attach and snapshot field coverage
# ---------------------------------------------------------------------------


class TestPlayerExtractorAttach:
    def test_attach_registers_entity_callback(self):
        ext = PlayerExtractor()
        parser = FakeParser()
        ext.attach(parser)
        assert len(parser._handlers) == 1

    def test_snapshot_fields_from_entity_state(self):
        ext = PlayerExtractor(sample_interval=1)
        parser = FakeParser(tick=300)
        ext.attach(parser)
        hero = _ent(
            "CDOTA_Unit_Hero_Juggernaut",
            **{
                "m_nPlayerID": 1,
                "m_iTeamNum": 3,
                "m_nCurrentLevel": 10,
                "m_iCurrentXP": 5000,
                "m_iHealth": 600,
                "m_iMaxHealth": 800,
                "m_flMana": 200.0,
                "m_flMaxMana": 400.0,
                "m_iLastHitCount": 50,
                "m_iDenies": 7,
            },
        )
        ext._on_entity(hero, EntityOp.CREATED_ENTERED)
        snap = ext.snapshots[-1]
        assert snap.player_id == 1
        assert snap.team == 3
        assert snap.level == 10
        assert snap.xp == 5000
        assert snap.hp == 600
        assert snap.lh == 50
        assert snap.dn == 7
        assert snap.tick == 300


# ---------------------------------------------------------------------------
# PlayerExtractor._on_combat_log_entry — death counting (B3 reincarnation)
# ---------------------------------------------------------------------------


class TestDeathCountReincarnation:
    """total_deaths must not count reincarnation/aegis trigger deaths."""

    @staticmethod
    def _ext_with_hero():
        from gem.extractors.players import PlayerExtractor

        ext = PlayerExtractor()
        ext._player_id_by_npc["npc_dota_hero_skeleton_king"] = 0
        return ext

    def test_normal_death_counted(self):
        from gem.combat.log import CombatLogEntry

        ext = self._ext_with_hero()
        ext._on_combat_log_entry(
            CombatLogEntry(
                tick=100,
                log_type="DEATH",
                target_name="npc_dota_hero_skeleton_king",
                target_is_hero=True,
            )
        )
        assert ext._total_deaths.get(0) == 1

    def test_reincarnation_trigger_not_counted(self):
        from gem.combat.log import CombatLogEntry

        ext = self._ext_with_hero()
        # Trigger death (will_reincarnate=True) then the true death — only the
        # true death should count, so the total is 1, not 2.
        ext._on_combat_log_entry(
            CombatLogEntry(
                tick=100,
                log_type="DEATH",
                target_name="npc_dota_hero_skeleton_king",
                target_is_hero=True,
                will_reincarnate=True,
            )
        )
        ext._on_combat_log_entry(
            CombatLogEntry(
                tick=160,
                log_type="DEATH",
                target_name="npc_dota_hero_skeleton_king",
                target_is_hero=True,
                will_reincarnate=False,
            )
        )
        assert ext._total_deaths.get(0) == 1


def _decoded_id_entity(values=(None, None, None), *, nested=False, index=1, serial=1):
    from gem.schema.sendtable.models import Field, ResolvedField, Serializer
    from gem.state.entities import ClassInfo

    names = ("m_nPlayerID", "m_iPlayerID", "m_iPlayerOwnerID")
    serializer = Serializer("Hero", 0)
    serializer.fields = [Field(n, "int32", "", "", 0, "", None, None, None, None) for n in names]
    entity = Entity(index, serial, ClassInfo(1, "CDOTA_Unit_Hero_Axe", serializer))
    for i, (name, value) in enumerate(zip(names, values, strict=True)):
        path = (i, 0) if nested else (i,)
        if nested:
            serializer._resolved_fields[name] = ResolvedField(name, path)
        entity._field_state._set_compact(path, value)
    return entity


def _linear_player_id(entity, mode):
    from gem.extractors._snapshots import _PLAYER_ID_FIELDS

    fields = entity._resolve_fields(_PLAYER_ID_FIELDS)
    for field in fields[: 3 if mode == 1 else 2]:
        value = entity._get_int32_resolved(field)
        if value is None:
            continue
        if value >= 0:
            return value
        if mode == 2:
            return None
    return None


def _resolve_id_mode(entity, mode):
    from gem.extractors._snapshots import _snapshot_player_id

    if mode == 2:
        return _snapshot_player_id(entity)
    return _player_id_from_entity(entity, allow_owner=mode == 1)


class TestGuardedPlayerIds:
    @pytest.mark.parametrize("mode", range(3))
    @pytest.mark.parametrize(
        "values",
        [
            (0, 8, 10),
            (6, 8, 10),
            (None, 8, 10),
            (-1, 8, 10),
            (None, None, 10),
            (-1, -2, 10),
            (None, None, None),
            (6.0, 8, 10),
            ("6", False, 10),
            (True, 8, 10),
            (20, None, None),
        ],
    )
    def test_decoded_modes_match_original(self, values, mode):
        entity = _decoded_id_entity(values)
        assert entity._player_id_cache is None
        expected = _linear_player_id(entity, mode)
        assert _resolve_id_mode(entity, mode) == expected
        assert _resolve_id_mode(entity, mode) == expected
        if expected is None:
            assert entity._player_id_cache is None
        else:
            assert entity._player_id_cache[mode].player_id == expected

    def test_hits_skip_resolved_readers_and_unrelated_updates(self, monkeypatch):
        entity = _decoded_id_entity((0, None, None))
        for mode in range(3):
            assert _resolve_id_mode(entity, mode) == 0
        entries = dict(entity._player_id_cache)

        def unexpected(*args):
            pytest.fail("cache hit resolved fields again")

        monkeypatch.setattr(Entity, "_resolve_fields", unexpected)
        monkeypatch.setattr(Entity, "_get_int32_resolved", unexpected)
        entity._field_state._set_compact((100,), 99)
        entity.active = False
        for mode in range(3):
            assert _resolve_id_mode(entity, mode) == 0
            assert entity._player_id_cache[mode] is entries[mode]
        entity.active = True
        assert _resolve_id_mode(entity, 2) == 0

    @pytest.mark.parametrize("mode", range(3))
    def test_late_population_priority_and_replacement(self, mode):
        entity = _decoded_id_entity()
        for values in [
            (None, None, None),
            (None, 8, 10),
            (0, 8, 10),
            (6, 8, 10),
            (6.0, 8, 10),
            (-1, 8, 10),
            (None, None, 12),
            (None, None, None),
            (False, 8, 10),
        ]:
            for i, value in enumerate(values):
                entity._field_state._state[i] = value
            assert _resolve_id_mode(entity, mode) == _linear_player_id(entity, mode)
            assert _resolve_id_mode(entity, mode) == _linear_player_id(entity, mode)
            if _linear_player_id(entity, mode) is None:
                assert not entity._player_id_cache or mode not in entity._player_id_cache

    @pytest.mark.parametrize("change", ["index", "serial", "class", "serializer", "field_state"])
    def test_identity_changes_discard_entry(self, change):
        from copy import copy

        from gem.schema.field_state import FieldState

        entity = _decoded_id_entity((6, None, None))
        assert _resolve_id_mode(entity, 0) == 6
        old = entity._player_id_cache[0]
        if change == "index":
            entity.index += 1
        elif change == "serial":
            entity.serial += 1
        elif change == "class":
            entity.cls = copy(entity.cls)
        elif change == "serializer":
            entity.cls.serializer = copy(entity.cls.serializer)
        else:
            entity._field_state = FieldState()
            entity._field_state._set_compact((0,), 6)
        assert _resolve_id_mode(entity, 0) == 6
        assert entity._player_id_cache[0] is not old

    def test_current_root_storage_and_extra_slot_bound(self):
        entity = _decoded_id_entity((None, 8, None))
        assert _resolve_id_mode(entity, 0) == 8
        entity._field_state._state = [None, 8]
        assert _resolve_id_mode(entity, 0) is None  # index 1 requires length >= 3
        entity._field_state._state.append(None)
        assert _resolve_id_mode(entity, 0) == 8
        entity._field_state._state = [0, 8, None]
        assert _resolve_id_mode(entity, 0) == 0

    def test_raw_identity_does_not_confuse_equal_float_and_int(self):
        entity = _decoded_id_entity((6, 8, None))
        assert _resolve_id_mode(entity, 0) == 6
        entity._field_state._state[0] = 6.0
        assert _resolve_id_mode(entity, 0) == 8
        entity._field_state._state[0] = int("1000")
        assert _resolve_id_mode(entity, 0) == 1000
        entry = entity._player_id_cache[0]
        entity._field_state._state[0] = int("1000")
        assert _resolve_id_mode(entity, 0) == 1000
        assert entity._player_id_cache[0] is not entry

    def test_cache_follows_changed_field_values(self):
        entity = _decoded_id_entity((6, 8, 10))
        for mode in range(3):
            _resolve_id_mode(entity, mode)
        for value in [0, None, -1, "invalid", 6]:
            set_fields(entity, {"m_nPlayerID": value})
            for mode in range(3):
                assert _resolve_id_mode(entity, mode) == _linear_player_id(entity, mode)

    @pytest.mark.parametrize("mode", range(3))
    def test_nested_paths_are_uncached(self, mode):
        entity = _decoded_id_entity((None, 8, 10), nested=True)
        assert _resolve_id_mode(entity, mode) == 8
        assert entity._player_id_cache is None
        entity._field_state._set_compact((0, 0), 0)
        assert _resolve_id_mode(entity, mode) == 0
        assert entity._player_id_cache is None

    def test_entries_are_entity_local_with_recycled_indices(self):
        first = _decoded_id_entity((6, None, None))
        second = _decoded_id_entity((8, None, None), serial=2)
        third = _decoded_id_entity((0, None, None))
        for e, expected in [(first, 6), (second, 8), (third, 0)]:
            assert e._player_id_cache is None
            assert _resolve_id_mode(e, 0) == expected
        assert first._player_id_cache is not second._player_id_cache
        assert first._player_id_cache is not third._player_id_cache

    def test_absent_primary_schema_and_owner_mode_are_independent(self):
        entity = _decoded_id_entity((None, None, 8))
        entity.cls.serializer.fields = entity.cls.serializer.fields[2:]
        entity._field_state._state = [8, None]
        assert _resolve_id_mode(entity, 1) == 8
        assert _resolve_id_mode(entity, 0) is None
        assert _resolve_id_mode(entity, 2) is None
        assert set(entity._player_id_cache) == {1}
        entity._field_state._state[0] = 10
        assert _resolve_id_mode(entity, 1) == 10


@pytest.mark.parametrize("minute", [False, True])
def test_prefilter_matches_original_selection_and_complete_snapshots(monkeypatch, minute):
    from gem.extractors import players as module

    heroes = [
        _hero("Axe", index=i, m_nPlayerID=raw, m_iHealth=100 + i)
        for i, raw in [(40, 0), (5, 0), (30, 2), (2, 2), (50, 4)]
    ]
    illusion = _ent("CDOTA_Unit_Hero_Axe", m_iPlayerOwnerID=6)
    invalid = _ent("CDOTA_Unit_Hero_Axe", m_nPlayerID=-1, m_iPlayerID=6)
    canonical = [heroes[0], heroes[1], heroes[0], None, illusion, invalid]
    fallback = {
        50: heroes[4],
        30: heroes[2],
        2: heroes[3],
        40: heroes[0],
        60: illusion,
        70: invalid,
    }
    # Original algorithm: construct first, last canonical wins, sorted fallback first wins.
    expected = {}
    for entity in canonical:
        if entity is not None:
            snap = _snapshot_hero(entity, 123)
            if snap is not None:
                expected[snap.player_id] = (entity, snap)
    for _, entity in sorted(fallback.items()):
        snap = _snapshot_hero(entity, 123)
        if snap is not None and snap.player_id not in expected:
            expected[snap.player_id] = (entity, snap)
    ext = PlayerExtractor()
    ext.attach(FakeParser())
    ext._parser.game_time_s = 17
    ext._heroes = fallback
    monkeypatch.setattr(
        ext, "_canonical_hero_entity", lambda p: canonical[p] if p < len(canonical) else None
    )
    monkeypatch.setattr(ext, "_read_abilities", lambda e: {"ability": e.index})
    monkeypatch.setattr(ext, "_read_inventory", lambda e: {0: "item_blink"})
    diffs = []
    monkeypatch.setattr(ext, "_diff_inventory", lambda *args: diffs.append(args))
    built = []
    original = module._build_hero_snapshot

    def build(entity, tick, player_id):
        built.append((player_id, entity))
        return original(entity, tick, player_id)

    monkeypatch.setattr(module, "_build_hero_snapshot", build)
    ext._sample(123, minute=minute)
    assert len(built) == len(expected) == 3
    assert all(entity is expected[pid][0] for pid, entity in built)
    expected_snaps = []
    for pid in sorted(expected):
        entity, snap = expected[pid]
        snap.game_time_s = 17
        snap.ability_levels = {"ability": entity.index}
        if not minute:
            snap.items = {0: "item_blink"}
        expected_snaps.append(snap)
    assert (ext._minute_snaps if minute else ext.snapshots) == expected_snaps
    assert len(diffs) == (0 if minute else 3)


def test_fallback_npc_name_cache_is_bounded_and_reused():
    from gem.extractors._snapshots import _fallback_npc_name

    _fallback_npc_name.cache_clear()
    assert _fallback_npc_name("CDOTA_Unit_Hero_TemplarAssassin") == "npc_dota_hero_templar_assassin"
    assert _fallback_npc_name("CDOTA_Unit_Hero_Nyx_Assassin") == "npc_dota_hero_nyx_assassin"
    _fallback_npc_name("CDOTA_Unit_Hero_TemplarAssassin")
    assert _fallback_npc_name.cache_info().hits == 1
    for i in range(300):
        _fallback_npc_name(f"CDOTA_Unit_Hero_Test{i}")
    assert _fallback_npc_name.cache_info().currsize == 256
    _fallback_npc_name.cache_clear()


def test_cached_fallback_does_not_freeze_entity_names():
    from gem.state.string_table import StringTable, StringTables

    table = StringTable(0, "EntityNames")
    tables = StringTables()
    tables.add(table)
    parser = FakeParser()
    parser.string_tables = tables
    ext = PlayerExtractor()
    ext.attach(parser)
    entity = _hero("QueenOfPain", **{"m_pEntity.m_nameStringableIndex": 7})
    ext._heroes[0] = entity
    ext._sample(1)
    table.items[7] = ("npc_dota_hero_queenofpain", b"")
    ext._sample(2)
    table.items[7] = ("updated_name", b"")
    ext._sample(3)
    assert [s.npc_name for s in ext.snapshots] == [
        "npc_dota_hero_queen_of_pain",
        "npc_dota_hero_queenofpain",
        "updated_name",
    ]


def _names_parser(**items: str):
    from gem.state.string_table import StringTable, StringTables

    table = StringTable(0, "EntityNames")
    for index, name in items.items():
        table.items[int(index.removeprefix("i"))] = (name, b"")
    tables = StringTables()
    tables.add(table)
    parser = FakeParser()
    parser.string_tables = tables
    return parser


def test_hero_name_resolves_from_the_current_string_table_field():
    # Current replays carry m_nameStringTableIndex only (replay 8855242704);
    # reading just the older field left Queen of Pain as queen_of_pain, whose
    # hero_id lookup fails.
    ext = PlayerExtractor()
    ext.attach(_names_parser(i7="npc_dota_hero_queenofpain"))
    ext._heroes[0] = _hero("QueenOfPain", **{"m_pEntity.m_nameStringTableIndex": 7})

    ext._sample(1)

    assert [s.npc_name for s in ext.snapshots] == ["npc_dota_hero_queenofpain"]


def test_hero_name_prefers_the_current_field_over_the_older_one():
    ext = PlayerExtractor()
    ext.attach(_names_parser(i7="npc_dota_hero_queenofpain", i8="stale_name"))
    ext._heroes[0] = _hero(
        "QueenOfPain",
        **{"m_pEntity.m_nameStringTableIndex": 7, "m_pEntity.m_nameStringableIndex": 8},
    )

    ext._sample(1)

    assert ext.snapshots[0].npc_name == "npc_dota_hero_queenofpain"


def test_decoded_cache_and_canonical_handles_remain_parser_local():
    from gem.state.string_table import StringTables

    extractors = []
    for raw in [0, 8]:
        parser = FakeParser()
        parser.string_tables = StringTables()
        entity = _decoded_id_entity((raw, None, None))
        replacement = _decoded_id_entity((raw, None, None), serial=2)
        parser.entity_manager = FakeEntityManager({100: entity, 200: replacement})
        ext = PlayerExtractor()
        ext.attach(parser)
        controller = _ent("CDOTAPlayerController", m_hAssignedHero=100)
        ext._controllers[0] = controller
        ext._sample(1)
        assert entity._player_id_cache[2].player_id == raw
        assert replacement._player_id_cache is None
        set_fields(controller, {"m_hAssignedHero": 200})
        ext._sample(2)
        assert replacement._player_id_cache[2].player_id == raw
        set_fields(controller, {"m_hAssignedHero": 999})
        ext._sample(3)
        assert [s.player_id for s in ext.snapshots] == [raw, raw]
        extractors.append(ext)
    assert extractors[0].snapshots[0].player_id != extractors[1].snapshots[0].player_id


def test_player_resource_tracks_kill_and_death_counter_ticks():
    parser = FakeParser(tick=100)
    ext = PlayerExtractor(sample_interval=9999)
    ext.attach(parser)

    pr = _ent(
        "CDOTA_PlayerResource",
        **{
            "m_vecPlayerTeamData.0001.m_iKills": 0,
            "m_vecPlayerTeamData.0001.m_iDeaths": 0,
            "m_vecPlayerTeamData.0001.m_iAssists": 0,
            "m_vecPlayerTeamData.0002.m_iAssists": 0,
            "m_vecPlayerTeamData.0006.m_iKills": 0,
            "m_vecPlayerTeamData.0006.m_iDeaths": 0,
        },
    )
    ext._on_entity(pr, EntityOp.CREATED)
    assert ext.kill_ticks == []
    assert ext.death_ticks == []
    assert ext.assist_ticks == []

    parser.tick = 11144
    set_fields(
        pr,
        {
            "m_vecPlayerTeamData.0001.m_iKills": 1,
            "m_vecPlayerTeamData.0002.m_iAssists": 2,
            "m_vecPlayerTeamData.0006.m_iDeaths": 1,
        },
    )
    ext._on_entity(pr, EntityOp.UPDATED)

    assert ext.kill_ticks == [(11144, 1, 1)]
    assert ext.death_ticks == [(11144, 6, 1)]
    assert ext.assist_ticks == [(11144, 2, 2)]
