"""Tests for gem.results.dataframes conversion helpers."""

from __future__ import annotations

from dataclasses import fields
from typing import Any

import pandas as pd
import pytest

import gem.results.models as model_module
from gem.combat.log import CombatLogEntry, CombatLogSource, CombatLogType
from gem.extractors.courier import CourierSnapshot
from gem.extractors.draft import DraftEvent
from gem.extractors.fights import (
    Fight,
    FightPlayer,
    OpenDotaTeamfight,
    OpenDotaTeamfightPlayer,
)
from gem.extractors.neutral_camps import NeutralCreep
from gem.extractors.objectives import (
    AegisEvent,
    BannerPlant,
    BarracksKill,
    CourierDeath,
    RoshanKill,
    ShrineKill,
    TormentorKill,
    TowerKill,
)
from gem.extractors.wards import WardEvent
from gem.results.dataframes import CORE_TABLES, OPTIONAL_GROUPS, build_dataframes
from gem.results.models import (
    AssistLogEntry,
    BuybackEvent,
    ChatEntry,
    EntityVisibilityEvent,
    GoldLedger,
    GoldLedgerSnapshot,
    HeroVisibilityEvent,
    NeutralItemFoundEvent,
    ParsedMatch,
    ParsedPlayer,
    SmokeEvent,
    SmokeParticipant,
    VisibilityState,
    VisionModifierEvent,
    VisionModifierPairingIssue,
    VisionModifierSemantic,
)


def arrow_schemas(dfs: dict[str, pd.DataFrame]) -> dict[str, Any]:
    pa = pytest.importorskip("pyarrow")
    return {
        name: pa.Schema.from_pandas(df, preserve_index=False).remove_metadata()
        for name, df in dfs.items()
    }


def assert_schemas_match_empty_match(dfs: dict[str, pd.DataFrame]) -> None:
    """Assert every table has the Parquet schema an empty match produces."""
    expected = arrow_schemas(build_dataframes(ParsedMatch(), include=list(OPTIONAL_GROUPS)))
    for name, schema in arrow_schemas(dfs).items():
        assert schema == expected[name], f"{name}: {schema} != {expected[name]}"


class TestBuildDataframes:
    def test_player_timeseries_carries_hero_hp_and_mana(self):
        pp = ParsedPlayer(
            player_id=0,
            times=[30, 60],
            hp_t=[700, 0],
            max_hp_t=[900, 900],
            mana_t=[310.5, 0.0],
            max_mana_t=[400.25, 400.25],
        )
        match = ParsedMatch(players=[pp] + [ParsedPlayer(player_id=i) for i in range(1, 10)])

        series = build_dataframes(match)["player_timeseries"]

        assert series[["hp", "max_hp"]].values.tolist() == [[700, 900], [0, 900]]
        assert series["mana"].tolist() == [310.5, 0.0]
        assert series["max_mana"].tolist() == [400.25, 400.25]
        assert str(series["hp"].dtype) == "Int64"
        assert str(series["mana"].dtype) == "Float64"
        assert "hp" not in build_dataframes(match)["players_minute"].columns

    def test_player_timeseries_hero_state_is_missing_without_samples(self):
        """A match without hero state (older JSON) reports missing, not a dead hero."""
        pp = ParsedPlayer(player_id=0, times=[30, 60], gold_t=[500, 600])
        match = ParsedMatch(players=[pp] + [ParsedPlayer(player_id=i) for i in range(1, 10)])

        series = build_dataframes(match)["player_timeseries"]

        assert series[["hp", "max_hp", "mana", "max_mana"]].isna().all().all()
        assert series["gold"].tolist() == [500, 600]

    def test_player_tables_split_summary_and_timeseries(self):
        pp = ParsedPlayer(
            player_id=0,
            hero_name="npc_dota_hero_axe",
            team=2,
            times=[30],
            gold_t=[500],
            total_earned_gold_t=[900],
            total_earned_xp_t=[1200],
            lh_t=[10],
            dn_t=[2],
            xp_t=[600],
            aghanims_scepter=1,
            aghanims_shard=0,
            moonshard=1,
        )
        pp.damage_by_type = {"physical": 1200, "magical": 300, "pure": 50}
        pp.damage_taken_by_type = {"physical": 800, "magical": 450, "pure": 20}

        match = ParsedMatch(players=[pp] + [ParsedPlayer(player_id=i) for i in range(1, 10)])

        dfs = build_dataframes(match)
        assert "players" not in dfs

        summary_df = dfs["player_summary"]
        assert len(summary_df) == 10
        assert summary_df["player_id"].is_unique

        series = dfs["player_timeseries"].iloc[0]
        assert series["tick"] == 30
        assert series["gold"] == 500
        assert series["total_earned_gold"] == 900
        assert series["total_earned_xp"] == 1200
        assert "kills" not in dfs["player_timeseries"].columns

        row = summary_df.iloc[0]
        assert row["damage_physical"] == 1200
        assert row["damage_magical"] == 300
        assert row["damage_pure"] == 50
        assert row["damage_taken_physical"] == 800
        assert row["damage_taken_magical"] == 450
        assert row["damage_taken_pure"] == 20
        assert row["aghanims_scepter"] == 1
        assert row["aghanims_shard"] == 0
        assert row["moonshard"] == 1

    def test_log_type_is_plain_str_in_every_log_bearing_table(self):
        # log_type is a CombatLogType enum internally, but every exported table
        # built from CombatLogEntry objects must hold plain str cells so the
        # public DataFrame/Parquet schema is unchanged. This covers the
        # top-level combat_log table AND the per-player log projections.
        pp = ParsedPlayer(player_id=0)
        pp.kills_log = [CombatLogEntry(tick=10, log_type=CombatLogType.DEATH)]
        pp.purchase_log = [CombatLogEntry(tick=11, log_type=CombatLogType.PURCHASE)]
        pp.runes_log = [CombatLogEntry(tick=12, log_type=CombatLogType.PICKUP_RUNE)]
        pp.buyback_log = [CombatLogEntry(tick=13, log_type=CombatLogType.BUYBACK)]

        match = ParsedMatch(players=[pp] + [ParsedPlayer(player_id=i) for i in range(1, 10)])
        match.combat_log = [
            CombatLogEntry(tick=10, log_type=CombatLogType.DAMAGE, value=100),
            CombatLogEntry(tick=20, log_type=CombatLogType.DEATH),
        ]

        dfs = build_dataframes(match)

        log_tables = [
            "combat_log",
            "player_kills_log",
            "player_purchase_log",
            "player_runes_log",
            "player_buyback_log",
        ]
        for name in log_tables:
            df = dfs[name]
            assert "log_type" in df.columns, name
            assert all(type(v) is str for v in df["log_type"]), name

        assert list(dfs["combat_log"]["log_type"]) == ["DAMAGE", "DEATH"]
        assert list(dfs["player_kills_log"]["log_type"]) == ["DEATH"]
        assert list(dfs["player_purchase_log"]["log_type"]) == ["PURCHASE"]
        assert list(dfs["player_runes_log"]["log_type"]) == ["PICKUP_RUNE"]
        assert list(dfs["player_buyback_log"]["log_type"]) == ["BUYBACK"]

    def test_player_assists_log_and_assist_players_cell(self):
        pp = ParsedPlayer(player_id=2)
        pp.assists_log = [
            AssistLogEntry(tick=100, victim="npc_dota_hero_lina", game_time_s=30, ambiguous=False),
            AssistLogEntry(tick=200, victim="npc_dota_hero_lion", game_time_s=63, ambiguous=True),
        ]
        match = ParsedMatch(
            match_id=42,
            players=[ParsedPlayer(player_id=i) if i != 2 else pp for i in range(10)],
            combat_log=[
                CombatLogEntry(tick=100, log_type=CombatLogType.DEATH, assist_players=(2, 4)),
            ],
        )

        dfs = build_dataframes(match)
        assists_df = dfs["player_assists_log"]
        assert list(assists_df.columns) == [
            "match_id",
            "player_id",
            "tick",
            "victim",
            "game_time_s",
            "ambiguous",
        ]
        assert list(assists_df["player_id"]) == [2, 2]
        assert list(assists_df["victim"]) == ["npc_dota_hero_lina", "npc_dota_hero_lion"]
        assert list(assists_df["ambiguous"]) == [False, True]
        assert list(dfs["combat_log"]["assist_players"]) == ["2;4"]

    def test_default_tables_are_core_and_groups_are_opt_in(self):
        match = ParsedMatch()

        dfs = build_dataframes(match)
        assert tuple(dfs) == CORE_TABLES
        for group_tables in OPTIONAL_GROUPS.values():
            assert not set(group_tables) & set(dfs)

        analysis_only = build_dataframes(match, include="analysis")
        assert set(analysis_only) == set(CORE_TABLES) | set(OPTIONAL_GROUPS["analysis"])

    def test_unknown_include_group_raises(self):
        with pytest.raises(ValueError, match="Unknown DataFrame group"):
            build_dataframes(ParsedMatch(), include=["players_legacy"])

    def test_every_table_leads_with_match_id(self):
        match = ParsedMatch(match_id=8822520406, players=[ParsedPlayer(player_id=0, times=[1])])

        dfs = build_dataframes(match, include=list(OPTIONAL_GROUPS))

        for name, df in dfs.items():
            assert df.columns[0] == "match_id", name
            assert (df["match_id"] == 8822520406).all(), name

    def test_build_dataframes_returns_extended_parity_keys(self):
        match = ParsedMatch()
        dfs = build_dataframes(match, include=["analysis", "opendota"])

        assert "player_summary" in dfs
        assert "player_timeseries" in dfs
        assert "player_breakdowns" in dfs
        assert "positions" in dfs
        assert "combat_log" in dfs
        assert "wards" in dfs
        assert "objectives" in dfs
        assert "chat" in dfs

        assert "players_minute" in dfs
        assert "match" in dfs
        assert "radiant_advantage" in dfs
        assert "draft" in dfs
        assert "fights" in dfs
        assert "fight_positioning" in dfs
        assert "roshan_conversions" in dfs
        assert "roshan_conversion_fights" in dfs
        assert "opendota_teamfights" in dfs
        assert "smoke_events" in dfs
        assert "smoke_members" in dfs
        for removed in (
            "smoke_fight_insights",
            "smoke_fight_members",
            "smoke_fight_followups",
            "farming_context_tags",
        ):
            assert removed not in dfs  # removed in 0.13
        assert "farming_routes" in dfs
        assert "farming_route_segments" in dfs
        assert "farming_route_points" in dfs
        assert "courier_snapshots" in dfs
        assert "neutral_item_finds" in dfs
        assert "vision_modifiers" in dfs
        assert "vision_modifier_pairing_issues" in dfs
        assert "player_kills_log" in dfs
        assert "player_purchase_log" in dfs
        assert "player_runes_log" in dfs
        assert "player_buyback_log" in dfs

        assert dfs["neutral_item_finds"].empty
        assert dfs["opendota_teamfights"].empty
        assert dfs["fight_positioning"].empty
        assert dfs["roshan_conversions"].empty
        assert dfs["roshan_conversion_fights"].empty
        assert dfs["farming_route_segments"].empty
        assert dfs["farming_route_points"].empty
        assert list(dfs["farming_route_segments"].columns[1:7]) == [
            "player_id",
            "hero_name",
            "team",
            "segment_index",
            "camp_id",
            "camp_type",
        ]
        assert list(dfs["roshan_conversions"].columns[1:7]) == [
            "rosh_number",
            "rosh_tick",
            "killer_name",
            "roshan_team",
            "roshan_team_source",
            "conversion_team",
        ]
        assert list(dfs["roshan_conversion_fights"].columns[1:6]) == [
            "rosh_number",
            "fight_index",
            "relation",
            "engagement_start_tick",
            "engagement_start_source",
        ]
        assert list(dfs["fight_positioning"].columns[1:9]) == [
            "fight_index",
            "fight_start_tick",
            "engagement_start_tick",
            "first_death_tick",
            "fight_end_tick",
            "engagement_start_source",
            "snapshot_kind",
            "snapshot_tick",
        ]
        assert dfs["smoke_members"].empty
        assert list(dfs["smoke_members"].columns) == [
            "match_id",
            "smoke_event_index",
            "activation_tick",
            "activation_game_time_s",
            "activator",
            "team",
            "hero_name",
            "player_id",
            "applied_tick",
            "removed_tick",
            "modifier_duration_s",
            "modifier_elapsed_duration_s",
            "applied_x",
            "applied_y",
            "removed_x",
            "removed_y",
            "applied_game_time_s",
            "removed_game_time_s",
        ]
        assert dfs["vision_modifiers"].empty
        assert dfs["vision_modifier_pairing_issues"].empty
        assert list(dfs["vision_modifiers"].columns[1:7]) == [
            "tick",
            "end_tick",
            "modifier_name",
            "target_name",
            "caster_name",
            "caster_team",
        ]
        assert list(dfs["vision_modifier_pairing_issues"].columns[1:7]) == [
            "tick",
            "reason",
            "modifier_name",
            "caster_name",
            "target_name",
            "source",
        ]

    def test_roshan_conversion_tables_flatten_provenance_and_fight_evidence(self):
        players = [
            ParsedPlayer(
                player_id=player_id,
                hero_name=f"npc_dota_hero_hero_{player_id}",
                team=2 if player_id < 5 else 3,
            )
            for player_id in range(10)
        ]
        fight_players = [FightPlayer(player_id=player_id) for player_id in range(10)]
        fight_players[0].damage_dealt = 500
        fight_players[5].deaths = 1
        match = ParsedMatch(
            game_start_tick=0,
            game_end_tick=20000,
            players=players,
            roshans=[
                RoshanKill(
                    1000,
                    "npc_dota_hero_hero_0",
                    1,
                    drops=["aegis"],
                    killer_team=2,
                )
            ],
            aegis_events=[AegisEvent(1010, 0, "pickup")],
            towers=[
                TowerKill(
                    1500,
                    3,
                    "",
                    "npc_dota_badguys_tower1_mid",
                    killer_team=2,
                )
            ],
            fights=[
                Fight(
                    start_tick=1100,
                    end_tick=1400,
                    first_death_tick=1300,
                    last_death_tick=1300,
                    deaths=1,
                    winner="radiant",
                    players=fight_players,
                )
            ],
        )

        frames = build_dataframes(match, include="analysis")
        assert_schemas_match_empty_match(frames)
        conversion = frames["roshan_conversions"].iloc[0]
        fight = frames["roshan_conversion_fights"].iloc[0]
        objective_rows = frames["objectives"].set_index("type")

        assert objective_rows.loc["roshan", "killer_team"] == 2
        assert objective_rows.loc["tower", "killer_team"] == 2
        assert conversion["roshan_team_source"] == "protocol"
        assert conversion["conversion_team_source"] == "player_id"
        assert conversion["aegis_fate_source"] == "nominal_expiry"
        assert conversion["unattributed_towers"] == 0
        assert fight["fight_index"] == 0
        assert fight["relation"] == "in_window"
        assert fight["engagement_start_source"] in {
            "first_damage",
            "first_death_fallback",
        }
        assert fight["conversion_participant_ids"] == "0"
        assert fight["opponent_participant_ids"] == "5"

    def test_fight_positioning_table_is_flat_and_preserves_missing_values(self):
        radiant = ParsedPlayer(
            player_id=0,
            hero_name="npc_dota_hero_axe",
            team=2,
            position_log=[(1_000, 100.0, 200.0)],
        )
        dire = ParsedPlayer(
            player_id=5,
            hero_name="npc_dota_hero_bane",
            team=3,
            position_log=[],
        )
        fight_players = [FightPlayer(player_id=i) for i in range(10)]
        fight_players[0].damage_dealt = 50
        match = ParsedMatch(
            players=[radiant, dire],
            fights=[
                Fight(
                    start_tick=550,
                    end_tick=1_450,
                    first_death_tick=1_000,
                    last_death_tick=1_000,
                    deaths=1,
                    players=fight_players,
                )
            ],
        )

        frames = build_dataframes(match, include="analysis")
        assert_schemas_match_empty_match(frames)
        frame = frames["fight_positioning"]

        assert len(frame) == 8  # four logical snapshots × two canonical heroes
        assert set(frame["snapshot_kind"]) == {
            "pre_engagement",
            "engagement_start",
            "first_death",
            "fight_end",
        }
        assert set(frame["engagement_start_source"]) == {"first_death_fallback"}
        assert set(frame["visibility"]) == {"unknown"}
        assert all(type(value) is str for value in frame["snapshot_kind"])
        bane = frame[frame["player_id"] == 5]
        assert bane["x"].isna().all()
        assert bane["sample_tick"].isna().all()
        assert set(bane["dire_completeness"]) == {"unavailable"}

    def test_vision_modifier_tables_are_flat_and_enum_backed_values_are_plain(self):
        match = ParsedMatch(
            vision_modifiers=[
                VisionModifierEvent(
                    100,
                    200,
                    "modifier_slardar_amplify_damage",
                    "npc_dota_hero_riki",
                    "npc_dota_hero_slardar",
                    2,
                    semantic=VisionModifierSemantic.DIRECT_TARGET_REVEAL,
                )
            ],
            vision_modifier_pairing_issues=[
                VisionModifierPairingIssue(
                    tick=300,
                    reason="unmatched",
                    modifier_name="modifier_bounty_hunter_track",
                    caster_name="",
                    target_name="npc_dota_hero_riki",
                    source=CombatLogSource.S2_BULK,
                    candidate_add_ticks=[],
                )
            ],
        )

        dfs = build_dataframes(match)

        assert dfs["vision_modifiers"].iloc[0]["semantic"] == "direct_target_reveal"
        assert dfs["vision_modifier_pairing_issues"].iloc[0]["source"] == "s2_bulk"
        assert dfs["vision_modifier_pairing_issues"].iloc[0]["candidate_add_ticks"] == ""

    def test_smoke_members_dataframe_is_flat_and_preserves_exact_ticks(self):
        match = ParsedMatch(
            smoke_events=[
                SmokeEvent(
                    tick=1_000,
                    activator="npc_dota_hero_axe",
                    team=2,
                    activation_game_time_s=10,
                    participants=[
                        SmokeParticipant(
                            hero_name="npc_dota_hero_axe",
                            player_id=0,
                            applied_tick=1_001,
                            removed_tick=1_448,
                            modifier_duration_s=45.0,
                            modifier_elapsed_duration_s=14.9,
                            applied_x=100.0,
                            applied_y=200.0,
                            removed_x=300.0,
                            removed_y=400.0,
                            applied_game_time_s=11,
                            removed_game_time_s=26,
                        )
                    ],
                )
            ]
        )

        row = build_dataframes(match)["smoke_members"].iloc[0]

        assert row["smoke_event_index"] == 0
        assert row["activation_tick"] == 1_000
        assert row["activation_game_time_s"] == 10
        assert row["activator"] == "npc_dota_hero_axe"
        assert row["applied_tick"] == 1_001
        assert row["removed_tick"] == 1_448
        assert row["modifier_elapsed_duration_s"] == 14.9
        assert row["applied_game_time_s"] == 11
        assert row["removed_game_time_s"] == 26

    def test_farming_route_tables_preserve_segments_points_and_missing_evidence(self):
        player = ParsedPlayer(
            player_id=0,
            hero_name="npc_dota_hero_axe",
            team=2,
            position_log=[(0, 8647.0, 15564.0), (150, 8650.0, 15564.0)],
        )
        # Camp 5 spawns only on 7.41, so the routes report that patch.
        spawned = [NeutralCreep(camp_id=camp_id, spawned_tick=0) for camp_id in (1, 5)]
        match = ParsedMatch(players=[player], neutral_creeps=spawned)

        dfs = build_dataframes(match, include="analysis")
        assert_schemas_match_empty_match(dfs)
        route = dfs["farming_routes"].iloc[0]
        segment = dfs["farming_route_segments"].iloc[0]
        points = dfs["farming_route_points"]

        assert route["camp_catalog_version"] == 5
        assert route["camp_map_patch"] == "7.41"
        assert route["camp_topology_patch"] == "7.41"
        assert route["status"] == "partial"
        assert route["segment_count"] == 1
        assert segment["camp_id"] == 1
        assert segment["evidence_strength"] == "weak_farm_evidence"
        assert pd.isna(segment["window_xp_delta"])
        assert pd.isna(segment["window_total_earned_gold_delta"])
        assert segment["camp_owner_team"] == 2
        assert segment["camp_lane"] == "top"
        assert segment["camp_catalog_version"] == 5
        assert segment["camp_map_patch"] == "7.41"
        assert segment["camp_topology_patch"] == "7.41"
        assert not any(
            column.startswith("context_") for column in dfs["farming_route_segments"].columns
        )
        assert list(points["segment_index"]) == [1, 1]
        assert list(points["inside_base_zone"]) == [True, True]

    def test_minute_tables_include_authoritative_game_time_axis(self):
        pp = ParsedPlayer(
            player_id=0,
            team=2,
            times_min=[12_345, 14_145],
            gold_t_min=[600, 700],
            game_times_min=[0, 60],
        )
        match = ParsedMatch(
            players=[pp],
            radiant_gold_adv=[100, 250],
            radiant_xp_adv=[50, 125],
            game_times_min=[0, 60],
        )

        dfs = build_dataframes(match)

        assert list(dfs["players_minute"]["game_time_s"]) == [0, 60]
        assert list(dfs["players_minute"]["minute"]) == [0, 1]
        assert list(dfs["radiant_advantage"]["game_time_s"]) == [0, 60]
        assert list(dfs["radiant_advantage"]["minute"]) == [0, 1]

        legacy = ParsedMatch(radiant_gold_adv=[100, 250], radiant_xp_adv=[50, 125])
        legacy_adv = build_dataframes(legacy)["radiant_advantage"]
        assert list(legacy_adv["game_time_s"]) == [0, 60]
        assert list(legacy_adv["minute"]) == [0, 1]

    def test_players_minute_exports_counter_columns(self):
        import pandas as pd

        pp_with = ParsedPlayer(
            player_id=0,
            team=2,
            times_min=[1800, 3600],
            game_times_min=[0, 60],
            tower_damage_t_min=[0, 420],
            total_hero_damage_t_min=[100, 950],
            camps_stacked_t_min=[0, 2],
        )
        pp_without = ParsedPlayer(
            player_id=1,
            team=2,
            times_min=[1800],
            game_times_min=[0],
        )
        dfs = build_dataframes(ParsedMatch(players=[pp_with, pp_without]))
        pm = dfs["players_minute"]
        assert str(pm["tower_damage"].dtype) == "Int64"
        assert str(pm["hero_damage"].dtype) == "Int64"
        assert str(pm["camps_stacked"].dtype) == "Int64"
        assert list(pm[pm["player_id"] == 0]["tower_damage"]) == [0, 420]
        assert list(pm[pm["player_id"] == 0]["hero_damage"]) == [100, 950]
        assert list(pm[pm["player_id"] == 0]["camps_stacked"]) == [0, 2]
        row_without = pm[pm["player_id"] == 1].iloc[0]
        assert pd.isna(row_without["tower_damage"])
        assert pd.isna(row_without["hero_damage"])
        assert pd.isna(row_without["camps_stacked"])

    def test_neutral_item_finds_dataframe_includes_event_fields(self):
        neutral_event_cls = getattr(model_module, "NeutralItemFoundEvent", None)
        assert neutral_event_cls is not None
        match = ParsedMatch(
            neutral_item_finds=[
                neutral_event_cls(
                    tick=29858,
                    player_id=6,
                    item_ability_id=1861,
                    item_key="stonefeather_satchel",
                    item_tier=4,
                    tier_item_count=2,
                    enhancement_ability_id=1865,
                    enhancement_key="enhancement_vital",
                    enhancement_level=1,
                    trinket_level=1,
                )
            ]
        )

        df = build_dataframes(match)["neutral_item_finds"]

        assert len(df) == 1
        row = df.iloc[0]
        assert row["tick"] == 29858
        assert row["player_id"] == 6
        assert row["item_ability_id"] == 1861
        assert row["item_key"] == "stonefeather_satchel"
        assert row["item_tier"] == 4
        assert row["tier_item_count"] == 2
        assert row["enhancement_ability_id"] == 1865
        assert row["enhancement_key"] == "enhancement_vital"
        assert row["enhancement_level"] == 1
        assert row["trinket_level"] == 1

    def test_objectives_dataframe_includes_new_objective_types(self):
        match = ParsedMatch(
            tormentors=[
                TormentorKill(
                    tick=1000,
                    killer="npc_dota_hero_axe",
                    killer_player_id=0,
                    kill_number=1,
                    drops=["aghanims_shard", "horn_of_battle_greater"],
                )
            ],
            shrines=[ShrineKill(tick=1100, team=2)],
            aegis_events=[AegisEvent(tick=1200, player_id=3, event_type="pickup")],
        )

        objectives_df = build_dataframes(match)["objectives"]
        assert not objectives_df.empty
        objective_types = set(objectives_df["type"].tolist())

        assert "tormentor" in objective_types
        assert "shrine" in objective_types
        assert "aegis" in objective_types
        tormentor = objectives_df[objectives_df["type"] == "tormentor"].iloc[0]
        assert tormentor["drops"] == "aghanims_shard,horn_of_battle_greater"

    def test_player_breakdowns_is_long_form_of_player_dicts(self):
        pp = ParsedPlayer(player_id=3)
        pp.damage = {"npc_dota_hero_lina": 900}
        pp.damage_targets = {
            "axe_counter_helix": {"npc_dota_hero_lina": 600, "npc_dota_hero_bane": 40}
        }
        pp.gold_reasons = {"12": 350}
        pp.max_hero_hit = {
            "inflictor": "axe_culling_blade",
            "key": "npc_dota_hero_lina",
            "value": 700,
            "time": 912,
        }

        dfs = build_dataframes(ParsedMatch(players=[pp]))
        breakdowns = dfs["player_breakdowns"]

        assert list(breakdowns.columns) == [
            "match_id",
            "player_id",
            "stat",
            "key",
            "subkey",
            "value",
        ]
        rows = {
            (row.stat, row.key, None if pd.isna(row.subkey) else row.subkey): row.value
            for row in breakdowns.itertuples()
        }
        assert rows == {
            ("damage", "npc_dota_hero_lina", None): 900,
            ("damage_targets", "axe_counter_helix", "npc_dota_hero_lina"): 600,
            ("damage_targets", "axe_counter_helix", "npc_dota_hero_bane"): 40,
            ("gold_reasons", "12", None): 350,
        }
        summary = dfs["player_summary"].iloc[0]
        assert summary["max_hero_hit_value"] == 700
        assert summary["max_hero_hit_inflictor"] == "axe_culling_blade"
        assert summary["max_hero_hit_target"] == "npc_dota_hero_lina"
        assert summary["max_hero_hit_time"] == 912

    def test_fights_export_players_as_their_own_table(self):
        fight_players = [FightPlayer(player_id=i) for i in range(10)]
        fight_players[2].damage_dealt = 450
        fight_players[2].ability_uses = {"axe_berserkers_call": 1}
        match = ParsedMatch(
            fights=[
                Fight(
                    start_tick=100,
                    end_tick=900,
                    first_death_tick=500,
                    last_death_tick=600,
                    deaths=2,
                    players=fight_players,
                )
            ]
        )

        dfs = build_dataframes(match)

        assert "players" not in dfs["fights"].columns
        assert dfs["fights"].iloc[0]["fight_index"] == 0
        fight_rows = dfs["fight_players"]
        assert len(fight_rows) == 10
        assert "ability_uses" not in fight_rows.columns
        assert fight_rows.set_index("player_id").loc[2, "damage_dealt"] == 450

    def test_smoke_events_join_smoked_and_drop_participants(self):
        match = ParsedMatch(
            smoke_events=[
                SmokeEvent(
                    tick=1_000,
                    activator="npc_dota_hero_axe",
                    team=2,
                    smoked=["npc_dota_hero_axe", "npc_dota_hero_lina"],
                    participants=[
                        SmokeParticipant(
                            hero_name="npc_dota_hero_axe", player_id=0, applied_tick=1_001
                        )
                    ],
                )
            ]
        )

        row = build_dataframes(match)["smoke_events"].iloc[0]

        assert "participants" not in row.index
        assert row["smoked"] == "npc_dota_hero_axe;npc_dota_hero_lina"

    def test_core_tables_hold_only_primitive_cells(self):
        pp = ParsedPlayer(
            player_id=0,
            hero_name="npc_dota_hero_axe",
            team=2,
            times=[30, 60],
            gold_t=[500, 600],
            times_min=[30],
            gold_t_min=[500],
            position_log=[(30, 1.0, 2.0)],
        )
        pp.damage = {"npc_dota_hero_lina": 900}
        pp.damage_targets = {"axe_counter_helix": {"npc_dota_hero_lina": 600}}
        pp.lane_pos = {"100": {"70": 3}}
        pp.max_hero_hit = {"inflictor": "axe_culling_blade", "key": "x", "value": 1, "time": 2}
        pp.kills_log = [CombatLogEntry(tick=10, log_type=CombatLogType.DEATH)]
        match = ParsedMatch(
            players=[pp],
            combat_log=[CombatLogEntry(tick=10, log_type=CombatLogType.DAMAGE, value=5)],
            fights=[
                Fight(
                    start_tick=1,
                    end_tick=2,
                    first_death_tick=1,
                    last_death_tick=1,
                    deaths=1,
                    players=[FightPlayer(player_id=0, item_uses={"blink": 1})],
                )
            ],
            smoke_events=[SmokeEvent(tick=1, activator="a", team=2, smoked=["a"])],
            vision_modifiers=[VisionModifierEvent(1, 2, "m", "t", "c", 2, evidence_gaps=["gap"])],
            vision_modifier_pairing_issues=[
                VisionModifierPairingIssue(
                    tick=3,
                    reason="unmatched",
                    modifier_name="m",
                    caster_name="",
                    target_name="t",
                    source=CombatLogSource.S2_BULK,
                    candidate_add_ticks=[1, 2],
                )
            ],
        )

        dfs = build_dataframes(match)

        for name, df in dfs.items():
            for column in df.columns:
                nested = [v for v in df[column] if isinstance(v, (dict, list, tuple, set))]
                assert not nested, f"{name}.{column} holds nested cells: {nested[:1]}"


def _populated_match() -> ParsedMatch:
    """A synthetic match with rows in every core and OpenDota table.

    Values deliberately mix present and missing optionals (e.g. one player
    with lane advantages, one without) and include all-``None`` columns, which
    is what made inferred dtypes differ between real replays.
    """
    visible, hidden = VisibilityState.VISIBLE, VisibilityState.HIDDEN
    laner = ParsedPlayer(
        player_id=0,
        hero_name="npc_dota_hero_axe",
        team=2,
        times=[30, 60],
        gold_t=[500, 600],
        times_min=[1800],
        game_times_min=[60],
        gold_t_min=[600],
        position_log=[(30, 1.0, 2.0)],
        lane_gold_adv=120,
        lane_xp_adv=-40,
        aghanims_scepter=1,
    )
    laner.damage = {"npc_dota_hero_lina": 900}
    laner.damage_targets = {"axe_counter_helix": {"npc_dota_hero_lina": 600}}
    laner.max_hero_hit = {"inflictor": "axe_culling_blade", "key": "x", "value": 700, "time": 9}
    laner.kills_log = [CombatLogEntry(tick=10, log_type=CombatLogType.DEATH, assist_players=(1, 2))]
    laner.assists_log = [
        AssistLogEntry(tick=15, victim="npc_dota_hero_lina", game_time_s=5, ambiguous=False)
    ]
    laner.purchase_log = [CombatLogEntry(tick=11, log_type=CombatLogType.PURCHASE)]
    laner.runes_log = [CombatLogEntry(tick=12, log_type=CombatLogType.PICKUP_RUNE)]
    laner.buyback_log = [CombatLogEntry(tick=13, log_type=CombatLogType.BUYBACK)]
    laner.buybacks = [
        BuybackEvent(
            tick=13,
            player_slot=0,
            cost=400,
            net_worth=2600,
            cost_exact=True,
            reliable_gold=150,
            unreliable_gold=250,
        )
    ]
    laner.gold = 321
    laner.gold_ledger = GoldLedger(
        final=GoldLedgerSnapshot(
            tick=90, game_time_s=62, hero_kill_gold=300, spent_on_buybacks=400, summon_kill_gold=50
        ),
        per_minute=[GoldLedgerSnapshot(tick=1800, game_time_s=60, hero_kill_gold=300)],
    )
    # No lane advantages, no max hit, and a buyback without a BuybackEvent.
    roamer = ParsedPlayer(player_id=1, hero_name="npc_dota_hero_lina", team=3)
    roamer.buyback_log = [CombatLogEntry(tick=14, log_type=CombatLogType.BUYBACK)]

    return ParsedMatch(
        match_id=7,
        radiant_win=True,
        game_start_tick=100,
        post_game_tick=None,
        players=[laner, roamer],
        towers=[TowerKill(tick=1, team=3, killer="npc_dota_hero_axe", tower_name="t1")],
        barracks=[BarracksKill(tick=2, team=3, killer="npc_dota_hero_axe", barracks_name="rax")],
        roshans=[RoshanKill(tick=3, killer="npc_dota_hero_axe", kill_number=1, drops=["aegis"])],
        aegis_events=[AegisEvent(tick=4, player_id=0, event_type="pickup")],
        tormentors=[TormentorKill(tick=5, killer="x", killer_player_id=0, kill_number=1)],
        shrines=[ShrineKill(tick=6, team=2)],
        courier_deaths=[CourierDeath(tick=7, killer="npc_dota_hero_lina")],
        banner_plants=[BannerPlant(tick=8, team=2, player_id=0, x=None, y=None)],
        objectives=[
            {"time": 1, "type": "building_kill", "key": "t1", "unit": "axe", "slot": 0},
            {
                "time": 2,
                "type": "CHAT_MESSAGE_COURIER_LOST",
                "team": 3,
                "killer": 128,
                "value": 85,
            },
            {
                "time": 3,
                "type": "CHAT_MESSAGE_FIRSTBLOOD",
                "key": "8",
                "slot": 0,
                "player_slot": 0,
                "victim_player_slot": 131,
            },
        ],
        wards=[WardEvent(10, 0, "axe", "observer", 2, 1.0, 2.0, None, None, "")],
        radiant_gold_adv=[0, 150],
        radiant_xp_adv=[0, -20],
        game_times_min=[0, 60],
        combat_log=[
            CombatLogEntry(tick=10, log_type=CombatLogType.DAMAGE, value=5),
            CombatLogEntry(tick=11, log_type=CombatLogType.MODIFIER_ADD, modifier_duration_s=4),
        ],
        chat=[ChatEntry(tick=1, player_slot=0, channel="all", text="gg")],
        courier_snapshots=[CourierSnapshot(1, 2, 0, True, None, None)],
        neutral_item_finds=[NeutralItemFoundEvent(tick=1, player_id=0, item_ability_id=2)],
        smoke_events=[
            SmokeEvent(
                tick=1,
                activator="npc_dota_hero_axe",
                team=2,
                smoked=["npc_dota_hero_axe"],
                participants=[
                    SmokeParticipant("npc_dota_hero_axe", 0, 1),
                    SmokeParticipant("npc_dota_hero_lina", None, 1),
                ],
            )
        ],
        draft=[DraftEvent(tick=1, slot_index=0, hero_id=2, hero_name="axe", is_pick=True)],
        fights=[
            Fight(
                start_tick=1,
                end_tick=2,
                first_death_tick=1,
                last_death_tick=1,
                deaths=1,
                players=[FightPlayer(player_id=0)],
            )
        ],
        opendota_teamfights=[
            OpenDotaTeamfight(
                start=1,
                end=2,
                last_death=1,
                deaths=1,
                players=[OpenDotaTeamfightPlayer(killed={"npc_dota_hero_lina": 1})],
            )
        ],
        vision_modifiers=[VisionModifierEvent(1, None, "m", "t", "c", 2, evidence_gaps=["g"])],
        vision_modifier_pairing_issues=[
            VisionModifierPairingIssue(
                tick=3,
                reason="unmatched",
                modifier_name="m",
                caster_name="",
                target_name="t",
                source=CombatLogSource.S2_BULK,
                candidate_add_ticks=[1, 2],
            )
        ],
        hero_visibility_events=[HeroVisibilityEvent(1, 0, "axe", 5, 6, visible, hidden)],
        entity_visibility_events=[
            EntityVisibilityEvent(1, 5, 6, "CDOTA_Unit", "npc", None, True, visible, hidden)
        ],
    )


class TestStableSchemas:
    def test_populated_match_matches_empty_match_schema_for_every_table(self):
        dfs = build_dataframes(_populated_match(), include=list(OPTIONAL_GROUPS))

        populated = {*CORE_TABLES, *OPTIONAL_GROUPS["opendota"], *OPTIONAL_GROUPS["gold_ledger"]}
        assert [name for name in populated if dfs[name].empty] == []
        assert_schemas_match_empty_match(dfs)

    def test_columns_use_nullable_dtypes_and_missing_values_are_na(self):
        dfs = build_dataframes(_populated_match(), include=list(OPTIONAL_GROUPS))

        allowed = {"Int64", "Float64", "boolean", "string"}
        for name, df in dfs.items():
            odd = {column: str(dtype) for column, dtype in df.dtypes.items()}
            odd = {column: dtype for column, dtype in odd.items() if dtype not in allowed}
            assert not odd, f"{name} has non-nullable dtypes: {odd}"

        objectives = dfs["opendota_objectives"].set_index("type")
        assert objectives.loc["CHAT_MESSAGE_COURIER_LOST", "value"] == 85
        assert objectives.loc["CHAT_MESSAGE_FIRSTBLOOD", "victim_player_slot"] == 131
        assert pd.isna(objectives.loc["building_kill", "value"])

        summary = dfs["player_summary"].set_index("player_id")
        assert summary.loc[0, "lane_gold_adv"] == 120
        assert pd.isna(summary.loc[1, "lane_gold_adv"])
        assert summary.loc[0, "gold"] == 321
        buybacks = dfs["player_buyback_log"].set_index("player_id")
        assert buybacks.loc[0, "cost"] == 400
        assert bool(buybacks.loc[0, "cost_exact"]) is True
        assert (buybacks.loc[0, "reliable_gold"], buybacks.loc[0, "unreliable_gold"]) == (150, 250)
        assert pd.isna(buybacks.loc[1, "cost"])
        assert pd.isna(buybacks.loc[1, "reliable_gold"])
        ledger = dfs["player_gold_ledger"]
        assert ledger[
            ["player_id", "tick", "hero_kill_gold", "spent_on_buybacks"]
        ].values.tolist() == [[0, 90, 300, 400]]
        assert ledger.loc[0, "summon_kill_gold"] == 50
        assert pd.isna(ledger.loc[0, "midas_gold"])
        minutes = dfs["player_gold_ledger_minutes"]
        assert minutes[["player_id", "game_time_s"]].values.tolist() == [[0, 60]]
        members = dfs["smoke_members"]
        assert members["player_id"].tolist()[0] == 0
        assert pd.isna(members["player_id"].tolist()[1])
        assert dfs["vision_modifiers"]["remove_modifier_duration_s"].isna().all()

    def test_parquet_schema_is_identical_for_empty_and_populated_matches(self, tmp_path):
        pq = pytest.importorskip("pyarrow.parquet")
        from gem.api import to_parquet

        groups = list(OPTIONAL_GROUPS)
        to_parquet(ParsedMatch(), tmp_path / "empty", include=groups)
        to_parquet(_populated_match(), tmp_path / "full", include=groups)

        for path in sorted((tmp_path / "empty").glob("*.parquet")):
            empty = pq.read_schema(path).remove_metadata()
            full = pq.read_schema(tmp_path / "full" / path.name).remove_metadata()
            assert empty == full, path.stem


class TestColumnarBuilders:
    def test_fast_extractors_match_dataclass_fields(self):
        """Explicit single-pass extractors stay in lockstep with dataclass fields."""
        from gem.results.dataframes import (
            _combat_log_columns,
            _courier_snapshot_columns,
            _entity_visibility_columns,
            _hero_visibility_columns,
        )

        checks = [
            (CombatLogEntry, _combat_log_columns([])),
            (HeroVisibilityEvent, _hero_visibility_columns([])),
            (EntityVisibilityEvent, _entity_visibility_columns([])),
            (CourierSnapshot, _courier_snapshot_columns([])),
        ]
        for cls, cols in checks:
            assert list(cols.keys()) == [f.name for f in fields(cls)], cls.__name__

    @pytest.mark.parametrize("match_factory", [ParsedMatch, _populated_match])
    def test_pandas_fallback_matches_arrow(self, monkeypatch, match_factory):
        """NumPy/pandas fallback produces identical DataFrames to the PyArrow path."""
        pytest.importorskip("pyarrow")
        import gem.results.dataframes as df_mod

        match = match_factory()
        groups = list(OPTIONAL_GROUPS)
        arrow_dfs = build_dataframes(match, include=groups)

        monkeypatch.setattr(df_mod, "_import_pyarrow", lambda: None)
        pandas_dfs = build_dataframes(match, include=groups)

        assert list(pandas_dfs.keys()) == list(arrow_dfs.keys())
        for name in arrow_dfs:
            pd.testing.assert_frame_equal(
                pandas_dfs[name], arrow_dfs[name], check_exact=True, check_dtype=True
            )
            for col in pandas_dfs[name].columns:
                if str(pandas_dfs[name][col].dtype) == "string":
                    assert all(type(v) is str for v in pandas_dfs[name][col].dropna()), (name, col)

    @pytest.mark.parametrize("use_arrow", [True, False])
    def test_coerces_edge_case_values(self, monkeypatch, use_arrow):
        """Mixed scalars, NaN, plain-str enums, and None match_id coerce identically."""
        import numpy as np

        import gem.results.dataframes as df_mod

        if use_arrow:
            pytest.importorskip("pyarrow")
        else:
            monkeypatch.setattr(df_mod, "_import_pyarrow", lambda: None)

        nan32 = np.float32("nan")
        schema = {"i": "Int64", "f": "Float64", "b": "boolean", "s": "string"}
        df = df_mod._columns_to_dataframe(
            {
                "i": [True, False, None, pd.NA, nan32, 7],
                "f": [1, float("nan"), None, pd.NA, nan32, 2.5],
                "b": [1, 0, None, pd.NA, nan32, True],
                "s": [42, None, pd.NA, nan32, "ok", CombatLogType.DEATH.value],
            },
            schema,
        )
        assert list(df["i"].isna()) == [False, False, True, True, True, False]
        assert df["i"].dropna().tolist() == [1, 0, 7]
        assert list(df["f"].isna()) == [False, True, True, True, True, False]
        assert df["f"].dropna().tolist() == [1.0, 2.5]
        assert list(df["b"].isna()) == [False, False, True, True, True, False]
        assert df["b"].dropna().tolist() == [True, False, True]
        assert list(df["s"].isna()) == [False, True, True, True, False, False]
        assert df["s"].dropna().tolist() == ["42", "ok", "DEATH"]

        # Plain str passed in place of CombatLogType + None match_id
        match = ParsedMatch(
            match_id=None,  # type: ignore[arg-type]
            combat_log=[
                CombatLogEntry(
                    tick=10,
                    log_type="DAMAGE",  # type: ignore[arg-type]
                    location_x=float("nan"),
                    assist_players=None,  # type: ignore[arg-type]
                )
            ],
        )
        cl = build_dataframes(match)["combat_log"]
        assert pd.isna(cl.loc[0, "match_id"])
        assert cl.loc[0, "log_type"] == "DAMAGE"
        assert type(cl.loc[0, "log_type"]) is str
        assert pd.isna(cl.loc[0, "location_x"])
        assert pd.isna(cl.loc[0, "assist_players"])

    @pytest.mark.parametrize("use_arrow", [True, False])
    def test_mismatched_timeseries_lengths(self, monkeypatch, use_arrow):
        """Shorter series pad with defaults and longer series truncate to the time axis."""
        import gem.results.dataframes as df_mod

        if use_arrow:
            pytest.importorskip("pyarrow")
        else:
            monkeypatch.setattr(df_mod, "_import_pyarrow", lambda: None)

        pp = ParsedPlayer(
            player_id=0,
            times=[30, 60, 90],
            gold_t=[100],
            xp_t=[10, 20, 30, 40],
            hp_t=[500],
            times_min=[1800, 3600],
            game_times_min=[0],
            gold_t_min=[200, 400, 600],
        )
        match = ParsedMatch(
            players=[pp],
            radiant_gold_adv=[10, 20],
            radiant_xp_adv=[5],
            game_times_min=[0],
        )
        dfs = build_dataframes(match)

        ts = dfs["player_timeseries"]
        assert ts["gold"].tolist() == [100, 0, 0]
        assert ts["xp"].tolist() == [10, 20, 30]
        assert ts["hp"].iloc[0] == 500
        assert ts["hp"].iloc[1:].isna().all()

        pm = dfs["players_minute"]
        assert pm["gold"].tolist() == [200, 400]
        assert pm["game_time_s"].iloc[0] == 0
        assert pd.isna(pm["game_time_s"].iloc[1])
        assert pm["minute"].iloc[0] == 0
        assert pd.isna(pm["minute"].iloc[1])

        adv = dfs["radiant_advantage"]
        assert adv["radiant_gold_adv"].tolist() == [10, 20]
        assert adv["radiant_xp_adv"].tolist() == [5, 0]
        assert adv["game_time_s"].tolist() == [0, 60]
        assert adv["minute"].tolist() == [0, 1]


class TestSelectiveTables:
    def test_all_tables_matches_full_build_order(self):
        from gem.results.dataframes import ALL_TABLES

        full = build_dataframes(ParsedMatch(), include=list(OPTIONAL_GROUPS))
        assert tuple(full.keys()) == ALL_TABLES

    def test_filters_core_and_optional_tables_in_canonical_order(self):
        match = _populated_match()
        full = build_dataframes(match, include=list(OPTIONAL_GROUPS))
        wanted = ["player_gold_ledger", "wards", "match", "fight_positioning"]

        subset = build_dataframes(match, tables=wanted)

        assert list(subset.keys()) == [
            "match",
            "wards",
            "fight_positioning",
            "player_gold_ledger",
        ]
        for name, df in subset.items():
            pd.testing.assert_frame_equal(df, full[name], check_exact=True, check_dtype=True)

    def test_include_groups_are_additive_with_tables(self):
        match = _populated_match()
        full = build_dataframes(match, include=list(OPTIONAL_GROUPS))

        combined = build_dataframes(match, include=["gold_ledger"], tables=["match"])
        assert list(combined.keys()) == [
            "match",
            "player_gold_ledger",
            "player_gold_ledger_minutes",
        ]
        for name, df in combined.items():
            pd.testing.assert_frame_equal(df, full[name], check_exact=True, check_dtype=True)

        group_only = build_dataframes(match, include=["opendota"], tables=[])
        assert list(group_only.keys()) == ["opendota_objectives", "opendota_teamfights"]

    @pytest.mark.parametrize(
        "child_table",
        [
            "roshan_conversion_fights",
            "farming_route_segments",
            "farming_route_points",
            "player_gold_ledger_minutes",
        ],
    )
    def test_selects_child_only_optional_table(self, child_table):
        match = _populated_match()
        full = build_dataframes(match, include=list(OPTIONAL_GROUPS))
        subset = build_dataframes(match, tables=[child_table])
        assert list(subset.keys()) == [child_table]
        pd.testing.assert_frame_equal(
            subset[child_table], full[child_table], check_exact=True, check_dtype=True
        )

    def test_accepts_single_string_generator_and_empty_selection(self):
        match = _populated_match()

        single = build_dataframes(match, tables="match")
        assert list(single.keys()) == ["match"]

        generated = build_dataframes(match, tables=(t for t in ["player_summary", "match"]))
        assert list(generated.keys()) == ["match", "player_summary"]

        assert build_dataframes(match, tables=[]) == {}

    def test_rejects_unknown_table_or_include_group(self):
        match = ParsedMatch()
        with pytest.raises(ValueError, match="Unknown DataFrame table"):
            build_dataframes(match, tables=["match", "no_such_table"])
        with pytest.raises(ValueError, match="Unknown DataFrame group"):
            build_dataframes(match, include=["no_such_group"], tables=["match"])

    def test_skips_unselected_heavy_extractors(self, monkeypatch):
        import gem.results.dataframes as df_mod

        def _fail(*args, **kwargs):
            raise AssertionError("unselected extractor should not run")

        monkeypatch.setattr(df_mod, "_combat_log_columns", _fail)
        monkeypatch.setattr(df_mod, "_entity_visibility_columns", _fail)

        dfs = build_dataframes(_populated_match(), tables=["match", "player_summary"])
        assert list(dfs.keys()) == ["match", "player_summary"]

    @pytest.mark.parametrize(
        ("table", "skipped_targets"),
        [
            (
                "fight_positioning",
                (
                    "gem.analysis.roshan.build_rosh_conversions",
                    "gem.analysis.farming.build_farming_routes",
                ),
            ),
            (
                "roshan_conversions",
                (
                    "gem.analysis.fight_positioning.build_fight_positioning",
                    "gem.analysis.farming.build_farming_routes",
                ),
            ),
            (
                "farming_routes",
                (
                    "gem.analysis.fight_positioning.build_fight_positioning",
                    "gem.analysis.roshan.build_rosh_conversions",
                ),
            ),
        ],
    )
    def test_skips_unselected_analysis_builders(self, monkeypatch, table, skipped_targets):
        def _fail(*args, **kwargs):
            raise AssertionError("unselected analysis builder should not run")

        for target in skipped_targets:
            monkeypatch.setattr(target, _fail)

        dfs = build_dataframes(_populated_match(), tables=[table])
        assert list(dfs.keys()) == [table]

    def test_parse_to_dataframe_validates_before_parsing(self, monkeypatch):
        import gem
        import gem.api

        def _fail_parse(path):
            raise AssertionError("parse should not run for unknown tables")

        monkeypatch.setattr(gem.api, "parse", _fail_parse)
        with pytest.raises(ValueError, match="Unknown DataFrame table"):
            gem.parse_to_dataframe("missing.dem", tables=["nope"])
