"""Tests for gem.results.models — ParsedPlayer and ParsedMatch dataclasses."""

from __future__ import annotations

import pytest

from gem.results.models import ParsedMatch, ParsedPlayer


class TestParsedPlayerLanePos:
    def test_lane_pos_defaults_to_empty_nested_map(self):
        assert ParsedPlayer(player_id=0).lane_pos == {}

    def test_independent_players(self):
        p1, p2 = ParsedPlayer(player_id=0), ParsedPlayer(player_id=1)
        p1.lane_pos.setdefault("100", {})["70"] = 5
        assert p2.lane_pos == {}

    def test_lane_defaults(self):
        pp = ParsedPlayer(player_id=0)
        assert (pp.lane, pp.lane_role, pp.is_roaming) == (0, 0, False)


class TestParsedPlayerRepr:
    def test_slot_hero_team_kda(self):
        pp = ParsedPlayer(
            player_id=3,
            hero_name="npc_dota_hero_axe",
            team=2,
            kills=5,
            deaths=2,
            assists=8,
        )
        r = repr(pp)
        assert "slot=3" in r
        assert "axe" in r
        assert "Radiant" in r
        assert "5/2/8" in r

    def test_dire_team(self):
        assert "Dire" in repr(ParsedPlayer(player_id=7, team=3))

    def test_unknown_team(self):
        assert "team=0" in repr(ParsedPlayer(player_id=0, team=0))

    def test_no_hero_shows_unknown(self):
        assert "unknown" in repr(ParsedPlayer(player_id=0))


class TestParsedPlayerPermanentBuffFlags:
    def test_defaults_distinguish_unavailable_from_confirmed_zero(self):
        pp = ParsedPlayer(player_id=0)

        assert pp.aghanims_scepter is None
        assert pp.aghanims_shard is None
        assert pp.moonshard is None


class TestParsedMatchRepr:
    def test_radiant_win(self):
        r = repr(ParsedMatch(match_id=12345, radiant_win=True))
        assert "12345" in r
        assert "Radiant" in r

    def test_dire_win(self):
        assert "Dire" in repr(ParsedMatch(match_id=99, radiant_win=False))

    def test_unknown_winner(self):
        assert "?" in repr(ParsedMatch(match_id=0, radiant_win=None))

    def test_player_count(self):
        assert "players=10" in repr(ParsedMatch())

    @pytest.mark.parametrize(
        ("duration", "ticks", "expected"),
        [
            (1516, [27000, 72242], "~25min"),
            (1516, [], "~25min"),
            (29, [], "~0min"),
            (0, [27000, 72242], "?"),
            (0, [], "?"),
        ],
    )
    def test_displays_match_duration(self, duration, ticks, expected):
        match = ParsedMatch(
            duration=duration,
            game_start_tick=27000,
            game_end_tick=72242,
            players=[ParsedPlayer(player_id=0, times=ticks)],
        )

        assert f"duration={expected}," in repr(match)
        # The public raw-tick duration properties retain their existing contract.
        assert match.duration_seconds == (72242 - 27000) / 30.0
        assert match.duration_minutes == match.duration_seconds / 60.0


class TestParsedMatchFieldOrder:
    """``ParsedMatch`` is a public dataclass that supports positional
    construction, so additive fields must stay at the end of the declaration
    order — inserting one in the middle silently shifts every later positional
    argument by one slot.
    """

    # Released positional order. Append new constructor fields to this list;
    # never insert or reorder, which would silently shift positional callers.
    _POSITIONAL_ORDER = [
        "match_id",
        "game_mode",
        "leagueid",
        "radiant_win",
        "radiant_team_id",
        "radiant_team_name",
        "radiant_team_tag",
        "dire_team_id",
        "dire_team_name",
        "dire_team_tag",
        "game_start_tick",
        "game_end_tick",
        "duration",
        "radiant_score",
        "dire_score",
        "first_blood_time",
        "pre_game_duration",
        "players",
        "towers",
        "barracks",
        "roshans",
        "aegis_events",
        "tormentors",
        "shrines",
        "courier_deaths",
        "objectives",
        "tower_status_radiant",
        "tower_status_dire",
        "barracks_status_radiant",
        "barracks_status_dire",
        "wards",
        "radiant_gold_adv",
        "radiant_xp_adv",
        "combat_log",
        "chat",
        "courier_snapshots",
        "neutral_item_finds",
        "smoke_events",
        "draft",
        "fights",
        "opendota_teamfights",
        "vision_modifiers",
        "banner_plants",
        "game_times_min",
        "hero_visibility_events",
        "vision_modifier_pairing_issues",
        "entity_visibility_events",
        "post_game_tick",
        "game_clock",
        "parse_error",
        "truncated_at_tick",
        "runes",
        "neutral_creeps",
        "camp_stacks",
    ]

    def test_positional_order_is_append_only(self):
        import dataclasses

        fields = [f.name for f in dataclasses.fields(ParsedMatch) if f.init]
        assert fields == self._POSITIONAL_ORDER, (
            "new constructor fields must be appended to preserve positional "
            f"construction; current order: {fields}"
        )

    def test_positional_duration_is_not_shifted(self):
        import dataclasses

        defaults = []
        for f in dataclasses.fields(ParsedMatch):
            if f.name == "duration":
                break
            defaults.append(
                f.default_factory() if f.default_factory is not dataclasses.MISSING else f.default
            )
        match = ParsedMatch(*defaults, 3005)
        assert match.duration == 3005
        assert match.post_game_tick is None

    def test_positional_construction_keeps_objectives_aligned(self):
        # Build positionally through the `objectives` slot and confirm the
        # sentinel lands in `.objectives`, not the trailing `.banner_plants`.
        import dataclasses

        sentinel = [{"sentinel": True}]
        args = []
        for f in dataclasses.fields(ParsedMatch):
            if f.name == "objectives":
                args.append(sentinel)
                break
            if f.default_factory is not dataclasses.MISSING:
                args.append(f.default_factory())
            elif f.default is not dataclasses.MISSING:
                args.append(f.default)
            else:
                args.append(None)
        match = ParsedMatch(*args)
        assert match.objectives == sentinel
        assert match.banner_plants == []


class TestParsedPlayerFieldOrder:
    """``ParsedPlayer`` is a public dataclass that supports positional
    construction, so additive fields must stay at the end of the declaration
    order — inserting one in the middle silently shifts every later positional
    argument by one slot.
    """

    _POSITIONAL_ORDER = [
        "player_id",
        "hero_name",
        "player_name",
        "steam_id",
        "account_id",
        "team",
        "times",
        "gold_t",
        "total_earned_gold_t",
        "net_worth_t",
        "lh_t",
        "dn_t",
        "xp_t",
        "times_min",
        "gold_t_min",
        "total_earned_gold_t_min",
        "total_earned_xp_t_min",
        "net_worth_t_min",
        "lh_t_min",
        "dn_t_min",
        "xp_t_min",
        "total_hero_damage_t_min",
        "total_hero_healing_t_min",
        "total_deaths_t_min",
        "total_stuns_t_min",
        "obs_log",
        "sen_log",
        "obs_left_log",
        "sen_left_log",
        "obs",
        "sen",
        "damage",
        "damage_taken",
        "damage_by_type",
        "damage_taken_by_type",
        "damage_inflictor",
        "damage_inflictor_received",
        "damage_targets",
        "ability_targets",
        "hero_hits",
        "max_hero_hit",
        "healing",
        "ability_uses",
        "ability_upgrades_arr",
        "item_uses",
        "final_items",
        "gold_reasons",
        "xp_reasons",
        "kills_log",
        "purchase_log",
        "runes_log",
        "buyback_log",
        "buybacks",
        "lane_pos",
        "position_log",
        "stuns_dealt",
        "kills",
        "deaths",
        "assists",
        "lane",
        "lane_role",
        "is_roaming",
        "lane_last_hits",
        "lane_denies",
        "lane_total_gold",
        "lane_total_xp",
        "lane_efficiency_pct",
        "lane_gold_adv",
        "lane_xp_adv",
        "net_worth",
        "last_hits",
        "denies",
        "camps_stacked",
        "creeps_stacked",
        "obs_placed",
        "sen_placed",
        "rune_pickups",
        "tower_kills",
        "kda",
        "buyback_count",
        "is_radiant",
        "win",
        "kills_per_min",
        "hero_damage",
        "tower_damage",
        "hero_healing",
        "gold_per_min",
        "xp_per_min",
        "total_gold",
        "total_xp",
        "killed",
        "ancient_kills",
        "neutral_kills",
        "lane_kills",
        "courier_kills",
        "observer_kills",
        "sentry_kills",
        "roshan_kills",
        "hero_id",
        "level",
        "gold_spent",
        "life_state_dead",
        "firstblood_claimed",
        "teamfight_participation",
        "purchase",
        "purchase_time",
        "first_purchase_time",
        "purchase_tpscroll",
        "purchase_ward_observer",
        "purchase_ward_sentry",
        "observer_uses",
        "sentry_uses",
        "observers_placed",
        "_ability_snapshots",
        "game_times_min",
        "aghanims_scepter",
        "aghanims_shard",
        "moonshard",
        "total_earned_xp_t",
        "gold",
        "gold_ledger",
        "multi_kills",
        "kill_streaks",
        "killed_by",
        "hp_t",
        "max_hp_t",
        "mana_t",
        "max_mana_t",
        "assists_log",
        "tower_damage_t_min",
        "camps_stacked_t_min",
    ]

    def test_positional_order_is_append_only(self):
        import dataclasses

        fields = [f.name for f in dataclasses.fields(ParsedPlayer) if f.init]
        assert fields == self._POSITIONAL_ORDER, (
            "new constructor fields must be appended to preserve positional "
            f"construction; current order: {fields}"
        )

    def test_positional_total_hero_damage_t_min_is_not_shifted(self):
        import dataclasses

        defaults = []
        for f in dataclasses.fields(ParsedPlayer):
            if f.name == "total_hero_damage_t_min":
                break
            defaults.append(
                f.default_factory() if f.default_factory is not dataclasses.MISSING else f.default
            )
        player = ParsedPlayer(*defaults, [1234])
        assert player.total_hero_damage_t_min == [1234]
        assert player.tower_damage_t_min == []
        assert player.camps_stacked_t_min == []


class TestPublicExports:
    """``ParsedMatch.banner_plants`` is a public parse-result field whose value
    type is documented as ``gem.BannerPlant``, so the package must re-export it
    (matching the ``gem.BuybackEvent`` precedent for a parse-result value type).
    """

    def test_banner_plant_is_publicly_exported(self):
        import gem
        from gem.results.models import AssistLogEntry, BannerPlant

        assert "BannerPlant" in gem.__all__
        assert gem.BannerPlant is BannerPlant
        assert "AssistLogEntry" in gem.__all__
        assert gem.AssistLogEntry is AssistLogEntry
