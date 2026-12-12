"""Tests for opt-in world-state reconstruction (ParsedMatch.at and StateConfig)."""

from __future__ import annotations

from dataclasses import FrozenInstanceError
from pathlib import Path

import pytest

import gem
from gem.analysis.abilities import ability_level_at_tick
from gem.analysis.vision import hero_visibility_at
from gem.results.models import VisibilityState
from gem.results.state import (
    DEFAULT_STATE_LAYERS,
    VALID_STATE_LAYERS,
    CourierState,
    GameState,
    HeroState,
    RuneState,
    StateConfig,
    WardState,
)

_FIXTURES = Path(__file__).parent / "fixtures"
_TRUNCATED = _FIXTURES / "ti14_finals_g3_xg_vs_falcons_truncated.dem"


class TestStateConfig:
    def test_defaults_and_from_layers(self) -> None:
        default = StateConfig.default()
        assert default.layers == DEFAULT_STATE_LAYERS
        assert default.layers == VALID_STATE_LAYERS

        subset = StateConfig.from_layers("heroes", "wards", "heroes")
        assert subset.layers == frozenset({"heroes", "wards"})

    @pytest.mark.parametrize(
        "layers",
        [
            frozenset(),
            frozenset({"unknown"}),
            frozenset({"heroes", "projectiles"}),
        ],
    )
    def test_rejects_empty_or_unknown_layers(self, layers: frozenset[str]) -> None:
        with pytest.raises(ValueError):
            StateConfig(layers=layers)

    def test_parse_rejects_invalid_state_type(self) -> None:
        with pytest.raises(TypeError, match="bool or StateConfig"):
            gem.parse(_TRUNCATED, state="heroes")  # type: ignore[arg-type]


class TestWorldStateAPI:
    def test_default_parse_disables_state_index(self) -> None:
        match = gem.parse(_TRUNCATED)
        assert match.state_layers == frozenset()
        with pytest.raises(RuntimeError, match="state=True"):
            match.at(tick=1000)

    def test_opt_in_parse_on_truncated_fixture_preserves_serialization(self) -> None:
        baseline = gem.parse(_TRUNCATED)
        with_state = gem.parse(_TRUNCATED, state=True)

        assert with_state.state_layers == DEFAULT_STATE_LAYERS
        assert with_state == baseline
        assert gem.to_dict(with_state) == gem.to_dict(baseline)
        assert gem.to_json(with_state) == gem.to_json(baseline)

        state = with_state.at(tick=2000)
        assert isinstance(state, GameState)
        assert state.tick == 2000
        assert state.layers == DEFAULT_STATE_LAYERS
        with pytest.raises(FrozenInstanceError):
            state.tick = 0  # type: ignore[misc]

        for hero in state.heroes:
            assert isinstance(hero, HeroState)
            assert hero.sample_tick <= state.tick
            assert hero.sample_age_ticks == state.tick - hero.sample_tick
            assert hero.alive == (hero.life_state == 0)

        for ward in state.wards:
            assert isinstance(ward, WardState)
            assert ward.placed_tick <= state.tick

        for rune in state.runes:
            assert isinstance(rune, RuneState)
            assert rune.spawn_tick <= state.tick

        for courier in state.couriers:
            assert isinstance(courier, CourierState)
            assert courier.sample_tick <= state.tick

    def test_layer_subsetting_omits_disabled_layers(self) -> None:
        cfg = StateConfig.from_layers("heroes")
        match = gem.parse(_TRUNCATED, state=cfg)

        assert match.state_layers == frozenset({"heroes"})
        state = match.at(tick=2000)
        assert state.layers == frozenset({"heroes"})
        assert state.wards == ()
        assert state.runes == ()
        assert state.couriers == ()

    def test_at_validates_arguments(self) -> None:
        match = gem.parse(_TRUNCATED, state=True)

        with pytest.raises(ValueError, match="either"):
            match.at()
        with pytest.raises(ValueError, match="either"):
            match.at("00:00", tick=100)
        with pytest.raises(ValueError, match="tick must be"):
            match.at(tick=-1)
        with pytest.raises(ValueError, match="tick must be"):
            match.at(tick=0x1_0000_0000)
        with pytest.raises(TypeError, match="tick must be an int"):
            match.at(tick=True)
        with pytest.raises(TypeError, match="tick must be an int"):
            match.at(tick=1.5)  # type: ignore[arg-type]
        with pytest.raises(TypeError, match="timestamp must be"):
            match.at(True)  # type: ignore[arg-type]
        with pytest.raises(ValueError, match="finite"):
            match.at(float("nan"))
        with pytest.raises(ValueError, match="finite"):
            match.at(float("inf"))
        with pytest.raises(ValueError, match="finite"):
            match.at(float("-inf"))
        with pytest.raises(ValueError, match="representable range"):
            match.at(10**400)
        with pytest.raises(ValueError):
            match.at("not-a-timestamp")
        # Truncated fixture ends before horn, so clock-based lookup raises ValueError.
        with pytest.raises(ValueError, match="cannot resolve"):
            match.at("00:00")
        with pytest.raises(ValueError, match="cannot resolve"):
            match.at(30.0)

    def test_game_state_hero_and_player_lookup(self) -> None:
        axe = HeroState(
            player_id=2,
            hero_name="npc_dota_hero_axe",
            team=2,
            level=6,
            xp=2000,
            gold=500,
            net_worth=4000,
            total_earned_gold=4500,
            total_earned_xp=2200,
            last_hits=40,
            denies=5,
            hp=900,
            max_hp=1000,
            mana=300.0,
            max_mana=450.0,
            position=(100.0, 200.0),
            life_state=0,
            alive=True,
            radiant_visibility=VisibilityState.VISIBLE,
            dire_visibility=VisibilityState.HIDDEN,
            ability_levels={"axe_berserkers_call": 2},
            sample_tick=1000,
            sample_age_ticks=10,
        )
        state = GameState(
            tick=1010,
            game_time_s=0.33,
            game_time_str="00:00",
            layers=frozenset({"heroes"}),
            heroes=(axe,),
            wards=(),
            runes=(),
            couriers=(),
        )
        assert state.hero("Axe") is axe
        assert state.hero("axe") is axe
        assert state.hero("npc_dota_hero_axe") is axe
        assert state.hero("Anti-Mage") is None
        assert state.player(2) is axe
        assert state.player(0) is None


@pytest.mark.integration
@pytest.mark.slow
def test_world_state_matches_full_replay_timelines() -> None:
    path = _FIXTURES / "opendota" / "8974053011.dem"
    if not path.is_file():
        pytest.skip(f"Local replay fixture unavailable: {path.name}")

    match = gem.parse(path, state=True)
    assert match.game_clock is not None
    assert match.at(300.0) == match.at("05:00")

    for ts in ("-00:30", "00:00", "05:00", "15:00", "25:00"):
        state = match.at(ts)
        expected_tick = match.game_clock.tick_at_timestamp(ts)
        assert expected_tick is not None
        assert state.tick == expected_tick
        assert state.game_time_str == match.game_clock.format_tick(expected_tick)
        assert len(state.heroes) == 10

        for hero in state.heroes:
            pp = match.players[hero.player_id]
            assert hero.hero_name == pp.hero_name
            assert hero.sample_tick <= state.tick
            assert hero.sample_age_ticks == state.tick - hero.sample_tick
            assert hero.sample_age_ticks <= 35
            assert hero.radiant_visibility == hero_visibility_at(
                match, player_id=hero.player_id, observing_team=2, tick=state.tick
            )
            assert hero.dire_visibility == hero_visibility_at(
                match, player_id=hero.player_id, observing_team=3, tick=state.tick
            )
            if hero.sample_tick in pp.times:
                for ability_name, lvl in hero.ability_levels.items():
                    assert lvl == ability_level_at_tick(pp, ability_name, hero.sample_tick)

        expected_active_wards = [
            w
            for w in match.wards
            if w.tick <= state.tick
            and (
                (w.killed_tick is None or state.tick < w.killed_tick)
                and (w.expires_tick is None or state.tick < w.expires_tick)
            )
        ]
        assert len(state.wards) == len(expected_active_wards)

        expected_active_runes = [
            r
            for r in match.runes
            if r.spawn_tick <= state.tick and (r.end_tick is None or state.tick < r.end_tick)
        ]
        assert len(state.runes) == len(expected_active_runes)
