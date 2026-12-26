"""Check opt-in visibility boundaries and explicit writes against real replay deltas.

References: Manta entity.go and Clarity Entities.java for entity generations.
"""

from __future__ import annotations

from dataclasses import FrozenInstanceError, fields, replace
from pathlib import Path
from types import SimpleNamespace

import pytest

import gem
from examples.cookbook.low_before_hit import low_before_hit
from gem import VisibilityState as State
from gem.state.game_clock import GameClock, GamePause

_TRUNCATED = Path(__file__).parent / "fixtures/ti14_finals_g3_xg_vs_falcons_truncated.dem"
_CONFIG = gem.StateConfig.from_layers("heroes", capture_vitals=True)


@pytest.mark.parametrize("flag", [0, 1, "true", None])
def test_both_options_require_real_booleans(flag: object) -> None:
    with pytest.raises(TypeError, match="capture_vitals"):
        gem.StateConfig(capture_vitals=flag)
    with pytest.raises(TypeError, match="include_vitals"):
        gem.ParsedMatch().at(tick=0, perspective="radiant", include_vitals=flag)


def test_requires_capture_heroes_and_team_perspective() -> None:
    assert gem.StateConfig.default().capture_vitals is False
    assert gem.StateConfig.from_layers(*gem.VALID_STATE_LAYERS).capture_vitals is False
    assert _CONFIG.capture_vitals and _CONFIG.layers == {"heroes"}
    assert _CONFIG.movement_hz is None and not _CONFIG.estimate_tracking
    with pytest.raises(ValueError, match="capture_vitals requires heroes"):
        gem.StateConfig.from_layers("couriers", capture_vitals=True)
    with pytest.raises(ValueError, match="include_vitals requires a team"):
        gem.ParsedMatch().at(tick=0, include_vitals=True)
    for config in (True, gem.StateConfig.from_layers("heroes", movement_hz=30)):
        match = gem.parse(_TRUNCATED, state=config)
        with pytest.raises(RuntimeError, match="capture_vitals=True"):
            match.at(tick=0, perspective="dire", include_vitals=True)


def _match() -> gem.ParsedMatch:
    def read(team: int, slot: int, tick: int) -> tuple:
        # Fail if even asked for allies, unknown vision, fog or the future.
        assert (team, slot) == (2, 9) and 8 <= tick <= 14
        return (8, 30), (4, 100), (7, 0.0), (8, 0.0)

    match = gem.ParsedMatch(
        game_end_tick=30,
        truncated_at_tick=20,
        game_clock=GameClock(pauses=[GamePause(6, 10)]),
        hero_visibility_events=[
            gem.HeroVisibilityEvent(4, 9, "enemy", 42, 1, State.VISIBLE, State.VISIBLE),
            gem.HeroVisibilityEvent(4, 0, "ally", 72, 1, State.VISIBLE, State.HIDDEN),
            gem.HeroVisibilityEvent(15, 9, "enemy", 42, 1, State.HIDDEN, State.VISIBLE),
        ],
    )
    match._state_index = SimpleNamespace(
        layers=("heroes",), export_config=(None,), capture_vitals=True, enemy_vitals=read
    )
    return match


def test_projection_is_detached_with_per_field_pause_adjusted_ages() -> None:
    match = _match()
    before = gem.to_json(match)
    plain = match.at(tick=14, perspective="radiant")
    assert all(h.vitals is None for h in plain.heroes)
    view = match.at(tick=14, perspective="radiant", include_vitals=True)
    v = view.player(9).vitals
    assert v == gem.HeroVitals(30, 100, 0.0, 0.0, 8, 4, 7, 8, 4 / 30, 6 / 30, 4 / 30, 4 / 30)
    assert v.hp_pct == 30 and v.mana_pct is None
    assert replace(v, max_mana=0.5).mana_pct == 0
    assert replace(v, max_hp=30).hp_pct == 100
    assert replace(v, max_hp=29).hp_pct is None
    assert replace(v, hp=None).hp_pct is None
    assert replace(v, hp=-1).hp_pct is None
    names = {
        name + suffix
        for name in ("hp", "max_hp", "mana", "max_mana")
        for suffix in ("", "_tick", "_age_seconds")
    }
    assert {f.name for f in fields(v)} == set(v.__slots__) == names
    assert not hasattr(v, "__dict__")
    with pytest.raises(FrozenInstanceError):
        v.hp = 12
    assert match.at(tick=14, perspective="radiant") == plain
    assert gem.to_json(match) == before
    assert low_before_hit(match, "radiant", 9, 15) is True


def test_no_lookup_for_fog_allies_unknown_or_truncation() -> None:
    match = _match()
    match.hero_visibility_events.append(
        gem.HeroVisibilityEvent(20, 9, "enemy", 42, 2, State.VISIBLE, State.VISIBLE)
    )
    for t in (0, 15, 21, 31):
        assert all(
            h.vitals is None
            for h in match.at(tick=t, perspective="radiant", include_vitals=True).heroes
        )
    for t in (0, 14, 15, 20, 21):
        assert all(
            h.vitals is None
            for h in match.at(tick=t, perspective="dire", include_vitals=True).heroes
        )
    assert low_before_hit(match, "radiant", 9, 16) is None
    assert low_before_hit(match, "radiant", 9, 0) is None


def test_visible_without_a_write_stays_unknown() -> None:
    match = _match()
    match._state_index.enemy_vitals = lambda *_: None
    hero = match.at(tick=12, perspective="radiant", include_vitals=True).player(9)
    assert hero.visibility is State.VISIBLE
    assert hero.vitals is None
    assert low_before_hit(match, "radiant", 9, 13) is None


def test_clock_missing_does_not_erase_observations() -> None:
    match = _match()
    match.game_clock = None
    v = match.at(tick=14, perspective="radiant", include_vitals=True).player(9).vitals
    assert v.hp == 30 and v.hp_tick == 8
    assert (
        v.hp_age_seconds
        is v.max_hp_age_seconds
        is v.mana_age_seconds
        is v.max_mana_age_seconds
        is None
    )


def test_capture_preserves_spectator_serialization_and_arrow() -> None:
    plain = gem.parse(_TRUNCATED, state=gem.StateConfig.from_layers("heroes"))
    match = gem.parse(_TRUNCATED, state=_CONFIG)
    assert match.truncated_at_tick == plain.truncated_at_tick == 2375
    assert match.at(tick=2375) == plain.at(tick=2375)
    assert gem.to_json(match) == gem.to_json(plain)
    for (a, x), (b, y) in zip(
        gem.iter_state_batches(match), gem.iter_state_batches(plain), strict=True
    ):
        assert a == b and x.equals(y, check_metadata=True)


@pytest.mark.integration
@pytest.mark.slow
def test_lycan_reveal_cannot_inherit_hidden_state(short_replay_path: Path) -> None:
    match = gem.parse(short_replay_path, state=_CONFIG)

    def query(tick: int) -> gem.TeamHeroState:
        return match.at(tick=tick, perspective="radiant", include_vitals=True).player(5)

    assert query(64705).vitals.hp_age_seconds == 1 / 30
    assert query(64703).visibility is State.HIDDEN and query(64703).vitals is None
    assert query(64704).vitals == gem.HeroVitals(
        1126, None, None, None, 64704, None, None, None, 0, None, None, None
    )
    assert low_before_hit(match, "radiant", 5, 64705) is None
    assert match.at(tick=64704, perspective="dire", include_vitals=True).player(5).vitals is None
    assert query(match.game_end_tick + 1).vitals is None


@pytest.mark.integration
@pytest.mark.slow
def test_dazzle_hp_before_damage_uses_independent_writes(
    performance_baseline_replay_path: Path,
) -> None:
    config = gem.StateConfig(movement_hz=30, capture_vitals=True)
    match = gem.parse(performance_baseline_replay_path, state=config)
    v = (
        match.at(
            tick=79623,
            perspective="radiant",
            include_vitals=True,
            include_entities=True,
            include_combat=True,
        )
        .player(6)
        .vitals
    )
    assert (v.hp, v.max_hp, v.hp_tick, v.max_hp_tick) == (657, 1915, 79622, 79562)
    assert (v.mana_tick, v.max_mana_tick) == (79622, 79566)
    assert v.hp_pct == pytest.approx(34.308, abs=0.001)
    assert v.mana_pct == pytest.approx(70.94, abs=0.01)
    assert low_before_hit(match, "radiant", 6, 79624) is False
    assert low_before_hit(match, "radiant", 6, 79625) is True
    timed = match.at("20:00", perspective="dire", include_vitals=True)
    assert timed == match.at(tick=timed.tick, perspective="dire", include_vitals=True)
