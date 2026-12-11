"""Tests for gem serialization helpers."""

from __future__ import annotations

import json
from dataclasses import fields

import pytest

import gem
import gem.api
import gem.results.serialization
from gem.analysis.farming import build_farming_routes
from gem.analysis.fight_positioning import build_fight_positioning
from gem.analysis.roshan import build_rosh_conversions
from gem.combat.log import CombatLogEntry, CombatLogSource, CombatLogType
from gem.extractors.fights import Fight, FightPlayer, OpenDotaTeamfight
from gem.extractors.neutral_camps import NeutralCreep
from gem.extractors.objectives import AegisEvent, RoshanKill
from gem.extractors.runes import Rune
from gem.results.models import (
    AssistLogEntry,
    BuybackEvent,
    EntityVisibilityEvent,
    GoldLedger,
    GoldLedgerSnapshot,
    HeroVisibilityEvent,
    ParsedMatch,
    ParsedPlayer,
    SmokeEvent,
    SmokeParticipant,
    VisibilityState,
    VisionModifierEvent,
    VisionModifierPairingIssue,
    VisionModifierSemantic,
)
from gem.results.serialization import SCHEMA_VERSION
from gem.state.game_clock import GameClock, GamePause


def _generic_dataclass_to_dict(value: object) -> dict[str, object]:
    out: dict[str, object] = {}
    for f in fields(value):  # type: ignore[arg-type]
        if not f.metadata.get("serialize", True):
            continue
        raw = getattr(value, f.name)
        out[f.name] = list(raw) if isinstance(raw, tuple) else raw
    return out


def _rich_match() -> ParsedMatch:
    """A match populating nested records, streams, and internal fields."""
    player = ParsedPlayer(
        player_id=0,
        hero_name="npc_dota_hero_axe",
        team=2,
        times=[30, 60],
        gold_t=[500, 650],
        hp_t=[700, 0],
        max_hp_t=[900, 900],
        mana_t=[310.5, 0.0],
        max_mana_t=[400.25, 400.25],
        tower_damage_t_min=[0, 250],
        camps_stacked_t_min=[0, 1],
        position_log=[(30, 100.5, -50.25), (60, 101.0, -49.0)],
        final_items={0: "item_blink", 5: "item_black_king_bar"},
        kills_log=[CombatLogEntry(tick=40, log_type=CombatLogType.DEATH)],
        assists_log=[
            AssistLogEntry(tick=100, victim="npc_dota_hero_lina", game_time_s=30, ambiguous=False)
        ],
        damage_targets={"axe_counter_helix": {"npc_dota_hero_lina": 600}},
        max_hero_hit={"inflictor": "axe_culling_blade", "key": "x", "value": 700, "time": 912},
        _ability_snapshots=[(27_516, {"axe_berserkers_call": 1})],
    )
    player.lane_pos = {"100": {"70": 3}}
    player.buybacks = [
        BuybackEvent(
            tick=13,
            player_slot=0,
            cost=1836,
            net_worth=21278,
            cost_exact=True,
            reliable_gold=1625,
            unreliable_gold=211,
        )
    ]
    player.gold_ledger = GoldLedger(
        final=GoldLedgerSnapshot(
            tick=90, game_time_s=62, spent_on_buybacks=1836, summon_kill_gold=1326
        ),
        per_minute=[GoldLedgerSnapshot(tick=30, game_time_s=0)],
    )
    return ParsedMatch(
        match_id=8822520406,
        players=[player] + [ParsedPlayer(player_id=i) for i in range(1, 10)],
        combat_log=[
            CombatLogEntry(
                tick=10,
                log_type=CombatLogType.DAMAGE,
                value=5,
                source=CombatLogSource.S2_BULK,
                assist_players=(0, 3),
            )
        ],
        objectives=[{"type": "building_kill", "time": 600, "key": "npc_dota_badguys_tower1_mid"}],
        hero_visibility_events=[
            HeroVisibilityEvent(
                tick=100,
                player_id=0,
                hero_name="npc_dota_hero_axe",
                entity_index=5,
                entity_serial=1,
                radiant_state=VisibilityState.VISIBLE,
                dire_state=VisibilityState.HIDDEN,
            )
        ],
        entity_visibility_events=[
            EntityVisibilityEvent(
                tick=120,
                entity_index=300,
                entity_serial=2,
                class_name="CDOTA_BaseNPC_Creep_Neutral",
                npc_name="npc_dota_neutral_kobold",
                team=None,
                active=True,
                radiant_state=VisibilityState.VISIBLE,
                dire_state=VisibilityState.UNKNOWN,
            )
        ],
        fights=[
            Fight(
                start_tick=1,
                end_tick=2,
                first_death_tick=1,
                last_death_tick=1,
                deaths=1,
                players=[FightPlayer(player_id=0, item_uses={"item_blink": 1})],
            )
        ],
        game_clock=GameClock(
            game_start_tick=30_206,
            pauses=[GamePause(start_tick=31_143, end_tick=33_920), GamePause(40_000, None)],
            game_start_time_s=1019.3,
            net_tick_offset=374,
        ),
        runes=[
            Rune(
                spawn_tick=40,
                rune_type=5,
                x=15388.0,
                y=20815.0,
                end_tick=50,
                outcome="bottled",
                player_id=6,
                used_tick=90,
            ),
            Rune(spawn_tick=60, rune_type=0, x=None, y=None),
        ],
    )


class TestSerializationHelpers:
    def test_to_dict_converts_defaultdict_and_tuples(self):
        pp = ParsedPlayer(
            player_id=0,
            hero_name="npc_dota_hero_axe",
            team=2,
            times=[30],
            total_earned_xp_t=[725],
            position_log=[(30, 100.5, -50.25)],
        )
        pp.lane_pos = {"100": {"200": 3}}

        match = ParsedMatch(
            match_id=42,
            players=[pp] + [ParsedPlayer(player_id=i) for i in range(1, 10)],
        )

        data = gem.to_dict(match)

        assert isinstance(data, dict)
        assert data["match_id"] == 42
        assert isinstance(data["players"][0]["lane_pos"], dict)
        assert data["players"][0]["lane_pos"] == {"100": {"200": 3}}
        assert isinstance(data["players"][0]["position_log"], list)
        assert data["players"][0]["position_log"][0] == [30, 100.5, -50.25]
        assert data["players"][0]["total_earned_xp_t"] == [725]

    def test_to_json_returns_valid_json(self):
        match = ParsedMatch(match_id=7)
        payload = gem.to_json(match, sort_keys=True)

        decoded = json.loads(payload)
        assert decoded["match_id"] == 7
        assert "players" in decoded
        assert decoded["schema_version"] == SCHEMA_VERSION
        assert isinstance(decoded["gem_version"], str)
        assert "analysis" not in decoded

    def test_farming_routes_serialize_enum_and_missing_evidence_values(self):
        player = ParsedPlayer(
            player_id=0,
            hero_name="npc_dota_hero_axe",
            team=2,
            position_log=[(0, 8647.0, 15564.0), (30, 8650.0, 15564.0)],
        )
        # Camp 5 spawns only on 7.41, so the routes report that patch.
        spawned = [NeutralCreep(camp_id=camp_id, spawned_tick=0) for camp_id in (1, 5)]
        match = ParsedMatch(players=[player], neutral_creeps=spawned)

        decoded = json.loads(json.dumps(gem.to_dict(build_farming_routes(match))))
        segment = decoded[0]["segments"][0]

        assert segment["start_reason"] == "zone_entry"
        assert segment["end_reason"] == "log_end"
        assert segment["evidence_strength"] == "transit_like"
        assert segment["window_xp_delta"] is None
        assert segment["camp_owner_team"] == 2
        assert segment["camp_catalog_version"] == 5
        assert segment["camp_map_patch"] == "7.41"
        assert segment["camp_topology_patch"] == "7.41"
        assert "context" not in segment  # removed in 0.13

    def test_positioning_analysis_preserves_enum_values_and_unknowns(self):
        players = [
            ParsedPlayer(
                player_id=0,
                hero_name="npc_dota_hero_axe",
                team=2,
                position_log=[(1_000, 100.0, 200.0)],
            ),
            ParsedPlayer(player_id=5, hero_name="npc_dota_hero_bane", team=3),
        ]
        fight_players = [FightPlayer(player_id=i) for i in range(10)]
        match = ParsedMatch(
            players=players,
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

        payload = gem.to_dict(build_fight_positioning(match))
        decoded = json.loads(json.dumps(payload))

        assert decoded[0]["engagement_start_source"] == "first_death_fallback"
        assert decoded[0]["snapshots"][0]["kind"] == "pre_engagement"
        heroes = decoded[0]["snapshots"][1]["heroes"]
        assert {hero["visibility"] for hero in heroes} == {"unknown"}
        bane = next(hero for hero in heroes if hero["player_id"] == 5)
        assert bane["x"] is None
        assert bane["sample_tick"] is None

    def test_to_dict_includes_opendota_teamfights(self):
        match = ParsedMatch(
            match_id=7,
            opendota_teamfights=[OpenDotaTeamfight(start=10, end=30, last_death=15, deaths=3)],
        )

        data = gem.to_dict(match)

        assert data["opendota_teamfights"][0]["start"] == 10
        assert data["opendota_teamfights"][0]["players"][0]["damage"] == 0

    def test_to_dict_preserves_nested_smoke_lifecycle_ticks(self):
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
                            applied_tick=1_002,
                            removed_tick=1_452,
                            modifier_duration_s=45.0,
                            modifier_elapsed_duration_s=15.0,
                            applied_game_time_s=11,
                            removed_game_time_s=26,
                        )
                    ],
                )
            ]
        )

        data = gem.to_dict(match)

        smoke = data["smoke_events"][0]
        assert smoke["tick"] == 1_000
        assert smoke["activation_game_time_s"] == 10
        assert smoke["participants"][0]["applied_tick"] == 1_002
        assert smoke["participants"][0]["removed_tick"] == 1_452
        assert smoke["participants"][0]["modifier_elapsed_duration_s"] == 15.0
        assert smoke["participants"][0]["applied_game_time_s"] == 11
        assert smoke["participants"][0]["removed_game_time_s"] == 26

    def test_to_dict_serializes_roshan_provenance_and_nested_fight_evidence(self):
        players = [
            ParsedPlayer(
                player_id=player_id,
                hero_name=f"npc_dota_hero_hero_{player_id}",
                team=2 if player_id < 5 else 3,
            )
            for player_id in range(10)
        ]
        fight_players = [FightPlayer(player_id=player_id) for player_id in range(10)]
        fight_players[0].damage_dealt = 250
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
                    killer_team=2,
                )
            ],
            aegis_events=[AegisEvent(1010, 0, "pickup")],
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

        decoded = json.loads(json.dumps(gem.to_dict(build_rosh_conversions(match))))
        conversion = decoded[0]

        assert conversion["roshan_team_source"] == "protocol"
        assert conversion["conversion_team_source"] == "player_id"
        assert conversion["aegis_fate_source"] == "nominal_expiry"
        assert conversion["fight_evidence"][0]["relation"] == "in_window"
        assert conversion["fight_evidence"][0]["engagement_start_source"] in {
            "first_damage",
            "first_death_fallback",
        }

    def test_to_dict_omits_internal_fields(self):
        match = ParsedMatch(match_id=7)
        match._match_details_fields.add("duration")
        match.players[0]._match_details_fields.add("hero_damage")
        match.players[0]._ability_snapshots = [(27_516, {"axe_berserkers_call": 2})]

        data = gem.to_dict(match)
        decoded = json.loads(gem.to_json(match))

        assert "_match_details_fields" not in data
        assert "_match_details_fields" not in data["players"][0]
        assert "_ability_snapshots" not in data["players"][0]
        assert "_ability_snapshots" not in decoded["players"][0]
        assert gem.ability_level_at_tick(match.players[0], "axe_berserkers_call", 27_516) == 2

    def test_to_dict_preserves_vision_lifecycle_and_pairing_evidence(self):
        match = ParsedMatch(
            vision_modifiers=[
                VisionModifierEvent(
                    10,
                    20,
                    "modifier_slardar_amplify_damage",
                    "npc_dota_hero_riki",
                    "npc_dota_hero_slardar",
                    2,
                    semantic=VisionModifierSemantic.DIRECT_TARGET_REVEAL,
                    add_source=CombatLogSource.S2_DIRECT,
                )
            ],
            vision_modifier_pairing_issues=[
                VisionModifierPairingIssue(
                    tick=30,
                    reason="unmatched",
                    modifier_name="modifier_bounty_hunter_track",
                    caster_name="",
                    target_name="npc_dota_hero_riki",
                    source=CombatLogSource.S2_BULK,
                )
            ],
        )

        data = gem.to_dict(match)

        assert data["vision_modifiers"][0]["semantic"] == "direct_target_reveal"
        assert data["vision_modifiers"][0]["add_source"] == "s2_direct"
        assert data["vision_modifier_pairing_issues"][0]["reason"] == "unmatched"
        assert data["vision_modifier_pairing_issues"][0]["source"] == "s2_bulk"

    def test_to_dict_preserves_permanent_buff_availability(self):
        match = ParsedMatch()
        match.players[0].aghanims_scepter = 1
        match.players[0].aghanims_shard = 0

        data = gem.to_dict(match)

        assert data["players"][0]["aghanims_scepter"] == 1
        assert data["players"][0]["aghanims_shard"] == 0
        assert data["players"][0]["moonshard"] is None

    def test_parse_to_json_uses_parse_result(self, monkeypatch):
        fake_match = ParsedMatch(match_id=999)

        monkeypatch.setattr(gem.api, "parse", lambda path: fake_match)

        payload = gem.parse_to_json("dummy.dem")
        decoded = json.loads(payload)

        assert decoded["match_id"] == 999

    def test_direct_builders_match_dataclass_fields_and_order(self):
        combat_entry = CombatLogEntry(
            tick=1234,
            log_type=CombatLogType.DEATH,
            attacker_name="npc_dota_hero_axe",
            damage_source_name="npc_dota_hero_axe",
            target_name="npc_dota_hero_lina",
            inflictor_name="axe_culling_blade",
            value=450,
            attacker_is_hero=True,
            target_is_hero=True,
            attacker_is_illusion=False,
            target_is_illusion=False,
            ability_level=3,
            gold_reason=12,
            xp_reason=1,
            value_name="item_blink",
            damage_type="pure",
            stun_duration=1.5,
            neutral_camp_type=2,
            neutral_camp_team=3,
            location_x=100.5,
            location_y=-200.25,
            timestamp_s=42.5,
            game_time_s=42,
            will_reincarnate=True,
            visible_radiant=True,
            visible_dire=False,
            modifier_duration_s=5.0,
            modifier_elapsed_duration_s=2.5,
            attacker_team=2,
            target_team=3,
            source=CombatLogSource.S2_DIRECT,
            aura_modifier=False,
            modifier_purged=True,
            modifier_purged_duration_s=1.25,
            rune_type=4,
            attacker_is_hero_present=True,
            target_is_hero_present=True,
            attacker_is_illusion_present=True,
            target_is_illusion_present=True,
            assist_players=(1, 2, 4),
        )
        hero_vis = HeroVisibilityEvent(
            tick=500,
            player_id=3,
            hero_name="npc_dota_hero_lina",
            entity_index=42,
            entity_serial=7,
            radiant_state=VisibilityState.VISIBLE,
            dire_state=VisibilityState.HIDDEN,
        )
        entity_vis = EntityVisibilityEvent(
            tick=600,
            entity_index=310,
            entity_serial=9,
            class_name="CDOTA_BaseNPC_Creep_Neutral",
            npc_name="npc_dota_neutral_kobold",
            team=4,
            active=False,
            radiant_state=VisibilityState.UNKNOWN,
            dire_state=VisibilityState.VISIBLE,
        )

        default_combat_entry = CombatLogEntry(tick=1, log_type=CombatLogType.DAMAGE)
        for obj in (combat_entry, default_combat_entry, hero_vis, entity_vis):
            actual = gem.to_dict(obj)
            expected = _generic_dataclass_to_dict(obj)
            assert list(actual.keys()) == list(expected.keys())
            assert actual == expected
            # Also exercise the homogeneous list fast path and heterogeneous fallback.
            assert gem.to_dict([obj]) == [expected]
            assert gem.to_dict([obj, {"extra": 1}]) == [expected, {"extra": 1}]
        assert gem.to_dict([hero_vis, entity_vis]) == [
            _generic_dataclass_to_dict(hero_vis),
            _generic_dataclass_to_dict(entity_vis),
        ]

    @pytest.mark.parametrize("name", ["from_dict", "load_json"])
    def test_deserialization_helpers_removed(self, name):
        assert name not in gem.__all__
        assert name not in gem.api.__all__
        assert not hasattr(gem, name)
        assert not hasattr(gem.api, name)
        assert not hasattr(gem.results.serialization, name)


class TestJsonExportOptions:
    def test_to_json_includes_raw_streams_by_default(self):
        match = _rich_match()

        decoded = json.loads(gem.to_json(match))

        assert len(decoded["combat_log"]) == 1
        assert decoded["combat_log"][0]["assist_players"] == [0, 3]
        assert len(decoded["entity_visibility_events"]) == 1
        assert len(decoded["hero_visibility_events"]) == 1
        assert "_ability_snapshots" not in decoded["players"][0]

    @pytest.mark.parametrize(
        ("include_combat_log", "include_entity_visibility"),
        [
            (False, True),
            (True, False),
            (False, False),
        ],
    )
    def test_to_json_omits_excluded_raw_streams(
        self, include_combat_log: bool, include_entity_visibility: bool
    ):
        match = _rich_match()

        decoded = json.loads(
            gem.to_json(
                match,
                include_combat_log=include_combat_log,
                include_entity_visibility=include_entity_visibility,
            )
        )

        assert ("combat_log" in decoded) is include_combat_log
        assert ("entity_visibility_events" in decoded) is include_entity_visibility
        # Per-player logs and hero visibility remain included.
        assert len(decoded["players"][0]["kills_log"]) == 1
        assert len(decoded["hero_visibility_events"]) == 1

    def test_to_json_skips_excluded_streams_before_serialization(self):
        match = _rich_match()
        # Non-finite float / unserializable sentinel inside excluded streams must not be touched.
        match.combat_log[0].location_x = float("nan")
        match.entity_visibility_events = [object()]  # type: ignore[list-item]

        decoded = json.loads(
            gem.to_json(
                match,
                include_combat_log=False,
                include_entity_visibility=False,
            )
        )

        assert "combat_log" not in decoded
        assert "entity_visibility_events" not in decoded

    def test_parse_to_json_forwards_stream_flags(self, monkeypatch):
        monkeypatch.setattr(gem.api, "parse", lambda path: _rich_match())

        decoded = json.loads(
            gem.parse_to_json(
                "dummy.dem",
                include_combat_log=False,
                include_entity_visibility=False,
            )
        )

        assert "combat_log" not in decoded
        assert "entity_visibility_events" not in decoded
        assert decoded["match_id"] == 8822520406

    def test_analysis_section_is_embedded_on_request(self):
        match = _rich_match()

        decoded = json.loads(gem.to_json(match, analysis=gem.analyze(match)))

        assert set(decoded["analysis"]) == {
            "smoke",
            "roshan_conversions",
            "farming_routes",
            "fight_positioning",
        }

    def test_to_json_rejects_nan(self):
        match = ParsedMatch()
        match.players[0].lane_efficiency_pct = float("nan")

        with pytest.raises(ValueError):
            gem.to_json(match)

    def test_metadata_keys_do_not_collide_with_match_fields(self):
        names = {f.name for f in fields(ParsedMatch)}

        assert not names & {"schema_version", "gem_version", "analysis"}

    def test_parse_to_json_embeds_analysis_when_requested(self, monkeypatch):
        monkeypatch.setattr(gem.api, "parse", lambda path: ParsedMatch(match_id=999))

        decoded = json.loads(gem.parse_to_json("dummy.dem", analyze=True))

        assert decoded["match_id"] == 999
        assert decoded["analysis"]["smoke"] == []


class TestAnalyze:
    def test_analyze_matches_individual_builders(self):
        players = [
            ParsedPlayer(
                player_id=player_id,
                hero_name=f"npc_dota_hero_hero_{player_id}",
                team=2 if player_id < 5 else 3,
                position_log=[(1_000, 100.0 * player_id, 200.0)],
            )
            for player_id in range(10)
        ]
        match = ParsedMatch(
            game_start_tick=0,
            game_end_tick=20_000,
            players=players,
            roshans=[RoshanKill(1000, "npc_dota_hero_hero_0", 1, killer_team=2)],
            aegis_events=[AegisEvent(1010, 0, "pickup")],
            fights=[
                Fight(
                    start_tick=1_100,
                    end_tick=1_400,
                    first_death_tick=1_300,
                    last_death_tick=1_300,
                    deaths=1,
                    players=[FightPlayer(player_id=i) for i in range(10)],
                )
            ],
        )

        analysis = gem.analyze(match)

        assert isinstance(analysis, gem.MatchAnalysis)
        assert gem.to_dict(analysis.roshan_conversions) == gem.to_dict(
            build_rosh_conversions(match)
        )
        assert gem.to_dict(analysis.fight_positioning) == gem.to_dict(
            build_fight_positioning(match)
        )
        assert gem.to_dict(analysis.farming_routes) == gem.to_dict(build_farming_routes(match))
        assert gem.to_dict(analysis.smoke) == gem.to_dict(gem.build_smoke_analysis(match))


@pytest.mark.integration
@pytest.mark.slow
def test_full_replay_json_serialization(canonical_parsed_match):
    full_payload = gem.to_json(canonical_parsed_match)
    trimmed_payload = gem.to_json(
        canonical_parsed_match,
        include_combat_log=False,
        include_entity_visibility=False,
    )

    full = json.loads(full_payload)
    trimmed = json.loads(trimmed_payload)

    assert full["match_id"] == canonical_parsed_match.match_id
    assert len(full["combat_log"]) == len(canonical_parsed_match.combat_log)
    assert len(full["entity_visibility_events"]) == len(
        canonical_parsed_match.entity_visibility_events
    )
    assert all("_ability_snapshots" not in p for p in full["players"])
    assert "combat_log" not in trimmed
    assert "entity_visibility_events" not in trimmed
    assert len(trimmed_payload) < len(full_payload)
