"""Public movement sampling across real packet, life and dense snapshot boundaries."""

from dataclasses import FrozenInstanceError, replace
from pathlib import Path

import pytest

import gem


@pytest.mark.parametrize("hz", [False, True, 0, 4, 31, 15.0, "15"])
def test_movement_requires_integer_rate(hz: object) -> None:
    with pytest.raises(ValueError, match="movement_hz"):
        gem.StateConfig(movement_hz=hz)  # type: ignore[arg-type]


def test_movement_config_is_independent_of_default_layers() -> None:
    assert gem.StateConfig.default().movement_hz is None
    for hz in range(5, 31):
        assert gem.StateConfig(movement_hz=hz).movement_hz == hz
        assert gem.StateConfig.from_layers("couriers", movement_hz=hz).movement_hz == hz
    with pytest.raises(ValueError, match="heroes or couriers"):
        gem.StateConfig.from_layers("units", movement_hz=10)


@pytest.mark.integration
@pytest.mark.slow
def test_blink_is_causal_and_preserves_dense_observations(short_replay_path: Path) -> None:
    match = gem.parse(short_replay_path, state=gem.StateConfig(movement_hz=15))
    before = match.at(tick=51537).player(1)
    after = match.at(tick=51538).player(1)
    assert before is not None and after is not None
    assert before.movement == gem.Movement(3622251, (12069.78125, 20804.65625), 51536, 1, 51536)
    assert after.movement == gem.Movement(3622251, (10883.9375, 20843.5), 51538, 0, 51538)
    assert after.sample_tick == 51530
    assert after.position == before.position == (12204.375, 20775.1875)
    later = match.at(tick=51541).player(1)
    assert later is not None and later.movement is not None
    assert later.movement == replace(after.movement, sample_tick=51540, sample_age_ticks=1)
    with pytest.raises(FrozenInstanceError):
        later.movement.sample_tick = 0  # type: ignore[misc]


@pytest.mark.integration
@pytest.mark.slow
def test_courier_death_and_unscheduled_respawn(short_replay_path: Path) -> None:
    match = gem.parse(
        short_replay_path, state=gem.StateConfig.from_layers("couriers", movement_hz=5)
    )

    def courier(tick: int) -> gem.CourierState:
        state = match.at(tick=tick)
        assert not state.heroes
        return next(c for c in state.couriers if c.handle == 3737030)

    assert courier(28251).movement is not None
    assert courier(28252).movement is None
    assert courier(29751).movement is None
    returned = courier(29753)
    assert returned.movement is not None
    assert returned.movement.handle == returned.handle
    assert returned.movement.position_tick == returned.movement.sample_tick == 29752
    assert returned.movement.sample_age_ticks == 1


@pytest.mark.integration
@pytest.mark.slow
def test_lower_rate_holds_last_packet_across_skipped_point(patch_741_replay_path: Path) -> None:
    match = gem.parse(
        patch_741_replay_path, state=gem.StateConfig.from_layers("heroes", movement_hz=10)
    )
    skipped = match.at(tick=41000)
    assert skipped.couriers == ()
    hero = skipped.player(2)
    assert hero is not None and hero.movement is not None
    assert hero.movement.position == (9776.125, 10048.28125)
    assert hero.movement.sample_tick == 40998
    assert hero.movement.sample_age_ticks == 2
    next_hero = match.at(tick=41002).player(2)
    assert next_hero is not None and next_hero.movement is not None
    assert next_hero.movement.position == (11953.375, 10570.9375)
    assert next_hero.movement.sample_tick == 41002
    dying = match.at(tick=26436).player(4)
    assert dying is not None and dying.alive and dying.movement is None
    returned = match.at(tick=26800).player(4)
    assert returned is not None and returned.movement is not None
    assert returned.movement.position_tick == returned.movement.sample_tick == 26800
