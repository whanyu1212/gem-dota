"""Test team views at the public query boundary.

Reference: dotabuff/manta entity.go and Clarity Entities.java for identity reuse.
"""

from __future__ import annotations

from dataclasses import FrozenInstanceError, fields
from pathlib import Path

import pytest

import gem
from gem import VisibilityState as State

_TRUNCATED = Path(__file__).parent / "fixtures/ti14_finals_g3_xg_vs_falcons_truncated.dem"
VISIBLE, HIDDEN, UNKNOWN = State.VISIBLE, State.HIDDEN, State.UNKNOWN


class _Movement:
    """Expose only clock resolution and movement, with no spectator query methods."""

    layers = ("heroes",)
    export_config = (5,)

    def __init__(self, hidden_x: float) -> None:
        self.hidden_x = hidden_x

    def hero_observation(
        self, player: int, identity: tuple[int, int], start: int, through: int
    ) -> tuple[int, tuple[float, float]] | None:
        assert player == 9 and identity == (42, 1)
        for tick, x in [(14, self.hidden_x), (8, 12.0)]:
            if start <= tick <= through:
                return tick, (x, 34.0)
        return None

    def resolve_timestamp(self, timestamp: str) -> int:
        assert timestamp == "00:01"
        return 14

    def resolve_seconds(self, seconds: float) -> int:
        assert seconds == 1.0
        return 14


def _match(*, hidden_x: float = 99.0) -> gem.ParsedMatch:
    match = gem.ParsedMatch(
        game_end_tick=20,
        hero_visibility_events=[
            gem.HeroVisibilityEvent(4, 9, "hero", 42, 1, VISIBLE, HIDDEN),
            gem.HeroVisibilityEvent(10, 9, "hero", 42, 1, HIDDEN, VISIBLE),
        ],
    )
    match._state_index = _Movement(hidden_x)
    return match


def test_team_view_exposes_only_frozen_observation_data() -> None:
    class ReplayTick(int):
        match: gem.ParsedMatch

    tick = ReplayTick(14)
    tick.match = _match()
    view = tick.match.at(tick=tick, perspective="radiant")
    assert isinstance(view, gem.TeamGameState)
    assert type(view.tick) is int and view.tick == 14
    assert view.visible_entities is view.combat_events is view.known_enemy_items is None
    hero = view.player(9)
    assert isinstance(hero, gem.TeamHeroState)
    assert isinstance(hero.last_seen, gem.HeroSighting)
    for value, allowed in [
        (
            view,
            {
                "tick",
                "perspective",
                "heroes",
                "visible_entities",
                "combat_events",
                "known_enemy_items",
            },
        ),
        (hero, {"player_id", "visibility", "current", "last_seen", "vitals"}),
        (
            hero.last_seen,
            {
                "position",
                "observed_tick",
                "age_ticks",
                "age_seconds",
                "hidden_since_tick",
                "hidden_seconds",
            },
        ),
    ]:
        assert {field.name for field in fields(value)} == allowed
        assert set(value.__slots__) == allowed
        assert not hasattr(value, "__dict__")
        with pytest.raises(FrozenInstanceError):
            setattr(value, fields(value)[0].name, None)


def test_querying_both_sides_preserves_match_serialization() -> None:
    match = _match()
    original = gem.to_json(match)
    match.at(tick=14, perspective="radiant")
    match.at(tick=14, perspective="dire")
    assert gem.to_json(match) == original


def test_hidden_changes_other_team_bits_and_future_do_not_affect_view() -> None:
    original = _match()
    changed = _match(hidden_x=-123.0)
    changed.hero_visibility_events.extend(
        [
            gem.HeroVisibilityEvent(9, 9, "hero", 42, 1, VISIBLE, VISIBLE),
            gem.HeroVisibilityEvent(12, 9, "replacement", 42, 2, HIDDEN, HIDDEN),
            gem.HeroVisibilityEvent(15, 9, "replacement", 42, 2, VISIBLE, VISIBLE),
        ]
    )
    expected = original.at(tick=14, perspective="radiant")
    remembered = gem.HeroSighting((12.0, 34.0), 8, 6, None, 10, None)
    assert expected.player(9) == gem.TeamHeroState(9, HIDDEN, None, remembered)
    assert expected.last_seen_enemies == (expected.player(9),)
    assert expected.visible_enemies == ()
    assert changed.at(tick=14, perspective="radiant") == expected
    assert changed.at("00:01", perspective="radiant") == expected
    assert changed.at(1, perspective="radiant") == expected


def test_reveal_cannot_reuse_hidden_sample_or_previous_memory() -> None:
    match = _match()
    match.hero_visibility_events.append(
        gem.HeroVisibilityEvent(15, 9, "hero", 42, 1, VISIBLE, VISIBLE)
    )
    view = match.at(tick=15, perspective="radiant")
    assert view.visible_enemies == (gem.TeamHeroState(9, VISIBLE, None, None),)
    assert view.last_seen_enemies == ()


@pytest.mark.parametrize(("perspective", "team"), [("radiant", 2), ("dire", 3)])
def test_slots_do_not_depend_on_observed_roster(perspective: str, team: int) -> None:
    match = _match()
    match.truncated_at_tick = 12
    for tick in (3, 12, 13):
        view = match.at(tick=tick, perspective=perspective)
        assert (view.tick, view.perspective, view.observing_team) == (tick, perspective, team)
        assert isinstance(view.heroes, tuple)
        assert tuple(hero.player_id for hero in view.heroes) == tuple(range(10))
        radiant, dire = view.heroes[:5], view.heroes[5:]
        assert (view.allies, view.enemies) == ((radiant, dire) if team == 2 else (dire, radiant))
        assert view.player(-1) is view.player(10) is view.player(True) is None
        assert view.player(0) is view.heroes[0]
        if tick == 12:
            assert view.player(9).visibility is (HIDDEN if team == 2 else VISIBLE)
            assert view.visible_enemies == ()
        else:
            assert view.heroes == tuple(
                gem.TeamHeroState(i, UNKNOWN, None, None) for i in range(10)
            )
            assert view.visible_enemies == view.last_seen_enemies == ()


def test_no_movement_preserves_visibility_without_positions() -> None:
    match = gem.parse(_TRUNCATED, state=True)
    match.hero_visibility_events.extend(_match().hero_visibility_events)
    visible = match.at(tick=9, perspective="radiant")
    assert visible.visible_enemies == (gem.TeamHeroState(9, VISIBLE, None, None),)
    hidden = match.at(tick=14, perspective="radiant")
    assert hidden.player(9) == gem.TeamHeroState(9, HIDDEN, None, None)
    assert hidden.last_seen_enemies == ()
    assert isinstance(match.at(tick=14), gem.GameState)
    assert match.at(tick=14) == match.at(tick=14, perspective="spectator")
    for timestamp in ("00:00", 1.0):
        with pytest.raises(ValueError, match="cannot resolve"):
            match.at(timestamp, perspective="radiant")


def test_team_requires_hero_index() -> None:
    with pytest.raises(RuntimeError, match="state"):
        gem.ParsedMatch().at(tick=0, perspective="radiant")
    match = gem.parse(_TRUNCATED, state=gem.StateConfig.from_layers("couriers", movement_hz=5))
    with pytest.raises(RuntimeError, match="heroes"):
        match.at(tick=0, perspective="dire")


class _SpectatorImpostor:
    def __eq__(self, other: object) -> bool:
        return other == "spectator"


@pytest.mark.parametrize(
    "invalid", [None, "", "Radiant", "Spectator", 2, False, _SpectatorImpostor()]
)
def test_invalid_perspective_never_falls_back_to_spectator(invalid: object) -> None:
    with pytest.raises(ValueError, match="perspective"):
        _match().at(tick=14, perspective=invalid)


def test_team_time_validation() -> None:
    match = _match()
    with pytest.raises(ValueError, match="either"):
        match.at("00:01", tick=14, perspective="dire")
    with pytest.raises(TypeError, match="tick"):
        match.at(tick=True, perspective="dire")
    with pytest.raises(ValueError, match="tick"):
        match.at(tick=-1, perspective="dire")
    assert match.at(tick=0xFFFF_FFFF, perspective="dire").tick == 0xFFFF_FFFF
    with pytest.raises(ValueError, match="tick"):
        match.at(tick=0x1_0000_0000, perspective="dire")
    with pytest.raises(ValueError, match="finite"):
        match.at(float("nan"), perspective="dire")


@pytest.mark.integration
@pytest.mark.slow
def test_ringmaster_frozen_for_dire_as_radiant_sees_new_position(
    canonical_movement_match: gem.ParsedMatch,
) -> None:
    match = canonical_movement_match
    before = match.at(tick=27457, perspective="dire")
    current = gem.HeroSighting((11708.375, 19951.1875), 27456, 1, 1 / 30, None, None)
    assert before.player(0) == gem.TeamHeroState(0, VISIBLE, current, None)
    assert before.player(0) in before.visible_enemies
    after = match.at(tick=27459, perspective="dire")
    memory = gem.HeroSighting(current.position, 27456, 3, 3 / 30, 27458, 1 / 30)
    assert after.player(0) == gem.TeamHeroState(0, HIDDEN, None, memory)
    assert after.player(0) in after.last_seen_enemies
    ally = match.at(tick=27459, perspective="radiant").player(0)
    assert ally.current.observed_tick == 27458
    assert ally.current.position != memory.position
    past_end = match.at(tick=match.game_end_tick + 1, perspective="dire")
    assert past_end.player(0) == gem.TeamHeroState(0, UNKNOWN, None, None)
    for timestamp in ("-00:30", 300, 300.5):
        tick = match.at(timestamp).tick
        assert match.at(timestamp, perspective="dire") == match.at(tick=tick, perspective="dire")
