"""Causal projectile queries from the pinned Dota user messages."""

from pathlib import Path

import pytest

import gem


def test_projectile_opt_ins() -> None:
    assert "projectiles" not in gem.StateConfig.default().layers
    assert not gem.StateConfig(layers=gem.VALID_STATE_LAYERS).estimate_tracking
    with pytest.raises(ValueError, match="requires projectiles"):
        gem.StateConfig(estimate_tracking=True)
    with pytest.raises(TypeError, match="bool"):
        gem.StateConfig.from_layers("projectiles", estimate_tracking=1)  # type: ignore[arg-type]
    path = Path(__file__).parent / "fixtures/ti14_finals_g3_xg_vs_falcons_truncated.dem"
    default = gem.parse(path, state=True)
    assert default.at(tick=0).projectiles is None
    observed = gem.parse(path, state=gem.StateConfig.from_layers("projectiles"))
    assert observed.state_layers == {"projectiles"}
    assert observed.at(tick=0).projectiles.estimated_tracking is None
    assert gem.to_dict(observed) == gem.to_dict(default)


@pytest.mark.integration
@pytest.mark.slow
def test_legacy_pause_and_linear_boundaries(patch_741_replay_path: Path) -> None:
    match = gem.parse(patch_741_replay_path, state=gem.StateConfig.from_layers("projectiles"))
    assert not match.at(tick=23579).projectiles.launches
    (shot,) = match.at(tick=23580).projectiles.launches
    assert shot.handle == 1073741824
    assert shot.is_attack and shot.ability_handle is None
    assert not match.at(tick=23581).projectiles.launches
    pair = match.at(tick=37544).projectiles
    assert [f.launch.handle for f in pair.linear] == [3086, 3087]
    assert pair.estimated_tracking is None
    flight = match.at(tick=37549).projectiles.linear[0]
    start = flight.launch
    assert flight.estimated_position == pytest.approx(
        tuple(a + v * 5 / 30 for a, v in zip(start.origin, start.velocity, strict=True))
    )
    end = match.at(tick=37550).projectiles
    assert not end.linear
    assert [e.handle for e in end.events if isinstance(e, gem.ProjectileDestroy)] == [3087, 3086]
    instant = match.at(tick=77722).projectiles
    assert all(f.launch.handle != 11077 for f in instant.linear)
    assert [type(e) for e in instant.events if getattr(e, "handle", None) == 11077] == [
        gem.LinearLaunch,
        gem.ProjectileDestroy,
    ]
    assert not match.at(tick=match.game_end_tick + 1).projectiles.events


@pytest.mark.integration
@pytest.mark.slow
def test_tracking_estimates_are_separate_and_stop_at_destroy(medium_replay_path: Path) -> None:
    config = gem.StateConfig.from_layers("projectiles", estimate_tracking=True)
    match = gem.parse(medium_replay_path, state=config)
    first = match.at(tick=30796).projectiles
    assert first.linear[0].launch.handle == 0
    assert first.estimated_tracking == ()
    shots = match.at(tick=34186).projectiles
    launch = next(s for s in shots.launches if s.handle == 1073742206)
    assert launch.ability_class == "CDOTA_Ability_Tusk_Snowball"
    assert launch.source_position is None
    assert launch.target_handle == 3113295
    assert not launch.is_attack
    flight = next(e for e in shots.estimated_tracking if e.launch == launch)
    assert flight.position == flight.origin
    assert flight.origin != flight.destination
    assert any(e.launch == launch for e in match.at(tick=34199).projectiles.estimated_tracking)
    end = match.at(tick=34200).projectiles
    assert any(
        isinstance(e, gem.ProjectileDestroy) and e.handle == launch.handle for e in end.events
    )
    assert all(e.launch != launch for e in end.estimated_tracking)
    assert match.at(tick=match.game_end_tick + 1).projectiles.estimated_tracking == ()


@pytest.mark.integration
@pytest.mark.slow
def test_tracking_uses_unpaused_time(performance_baseline_replay_path: Path) -> None:
    config = gem.StateConfig.from_layers("projectiles", estimate_tracking=True)
    match = gem.parse(performance_baseline_replay_path, state=config)

    def get(tick: int) -> gem.TrackingEstimate:
        shots = match.at(tick=tick).projectiles
        return next(e for e in shots.estimated_tracking if e.launch.handle == 1073756933)

    # Final clock boundaries are 98223 and 98385. The rules packets first
    # show the pause and resume at 98224 and 98384, respectively.
    assert get(98224) == get(98384)
    assert get(98223).position != get(98224).position
    assert get(98384).position != get(98385).position


@pytest.mark.integration
@pytest.mark.slow
def test_departing_source_uses_same_handle_before_delta(short_replay_path: Path) -> None:
    config = gem.StateConfig.from_layers("projectiles", estimate_tracking=True)
    match = gem.parse(short_replay_path, state=config)
    shots = match.at(tick=56424).projectiles
    flight = next(e for e in shots.estimated_tracking if e.launch.handle == 1073748536)
    assert flight.source_before_delta
    assert flight.launch in shots.launches
    assert flight.launch.source_position is None
    assert flight.position == flight.origin


def test_dodge_and_control_are_distinct_observations() -> None:
    from gem.results.projectiles import _materialize_projectiles

    events = [
        ("dodge", (1, 32, 7, False)),
        ("control", (2, 32, 0, 3, (2.0, 3.0, 4.0))),
    ]
    state = _materialize_projectiles((events, [], None))
    assert state == gem.ProjectileState(
        events=(
            gem.ProjectileDodge(1, 32, 7, False),
            gem.ProjectileControlPoint(2, 32, 0, 3, (2.0, 3.0, 4.0)),
        ),
        linear=(),
        estimated_tracking=None,
    )
    assert not state.launches
