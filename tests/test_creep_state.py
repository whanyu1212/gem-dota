"""Living lane and siege creeps in causal match snapshots."""

from dataclasses import FrozenInstanceError
from pathlib import Path

import pytest

import gem


def test_creeps_require_explicit_selection() -> None:
    assert gem.DEFAULT_STATE_LAYERS | {"creeps", "projectiles"} == gem.VALID_STATE_LAYERS
    assert "creeps" not in gem.StateConfig.default().layers
    with pytest.raises(ValueError, match="heroes or couriers"):
        gem.StateConfig.from_layers("creeps", movement_hz=15)
    path = Path(__file__).parent / "fixtures/ti14_finals_g3_xg_vs_falcons_truncated.dem"
    default = gem.parse(path, state=True)
    selected = gem.parse(path, state=gem.StateConfig.from_layers("creeps"))
    assert not default.at(tick=2000).creeps
    assert selected.state_layers == {"creeps"}
    assert not selected.at(tick=0).units
    assert gem.to_dict(default) == gem.to_dict(selected)


@pytest.mark.integration
@pytest.mark.slow
def test_special_wave_and_pending_upgrades(long_replay_path: Path) -> None:
    match = gem.parse(long_replay_path, state=gem.StateConfig.from_layers("creeps"))
    wave = [c for c in match.at(tick=65742).creeps if c.life_start_tick == 65742]
    assert len(wave) == 18
    assert {c.upgrade_tier for c in wave} == {"mega"}
    assert sum(c.kind == "siege" for c in wave) == 3
    assert sum(c.kind == "flagbearer" for c in wave) == 3
    flag = next(c for c in wave if c.handle == 6440464)
    assert isinstance(flag, gem.CreepState)
    assert flag.kind == "flagbearer"
    assert flag.team == flag.spawn_team == 2
    assert flag.first_seen_tick == flag.position_tick == flag.status_tick == 65742
    with pytest.raises(FrozenInstanceError):
        flag.team = 3  # type: ignore[misc]
    later = {c.handle: c for c in match.at(tick=130670).creeps}
    assert later[4932381].upgrade_tier == "base"
    assert later[8733357].upgrade_tier == "upgraded"
    assert later[8733357].position == (20808.09375, 20218.09375)
    assert later[8733357].hp == later[8733357].max_hp == 833
    assert 4015616 not in later
    assert all(c.handle != flag.handle for c in match.at(tick=65741).creeps)
    assert all(c.handle != 4932381 for c in match.at(tick=130669).creeps)
    assert not match.at(tick=match.game_end_tick + 1).creeps


@pytest.mark.integration
@pytest.mark.slow
def test_legacy_abilities_and_conversion(patch_741_replay_path: Path) -> None:
    match = gem.parse(patch_741_replay_path, state=gem.StateConfig(layers=gem.VALID_STATE_LAYERS))

    def creep(handle: int, tick: int) -> gem.CreepState:
        return next(c for c in match.at(tick=tick).creeps if c.handle == handle)

    assert not match.at(tick=23601).creeps
    ranged = creep(5374958, 23602)
    assert (ranged.kind, ranged.first_seen_tick, ranged.life_start_tick) == ("ranged", 22828, 23602)
    assert ranged.unit_name is None and ranged.upgrade_tier is None
    assert creep(12306747, 27202).kind == "flagbearer"
    assert creep(3916473, 87569).kind == "siege"
    before = creep(12043853, 38685)
    assert before.kind == "melee"
    assert before.team == before.spawn_team == 3
    assert not before.infested
    converted = creep(12043853, 38686)
    unit = next(u for u in match.at(tick=38686).units if u.handle == converted.handle)
    assert converted.life_start_tick == unit.life_start_tick == before.life_start_tick == 37102
    assert converted.team == 2 and converted.spawn_team == 3
    assert converted.infested and unit.infested
    assert converted.owner_player_id == unit.owner_player_id == 4
    assert creep(12043853, 39245).hp
    assert all(c.handle != converted.handle for c in match.at(tick=39246).creeps)


@pytest.mark.integration
@pytest.mark.slow
def test_attached_creep_has_no_world_position(feature_parity_replay_path: Path) -> None:
    config = gem.StateConfig.from_layers("heroes", "creeps", movement_hz=5)
    match = gem.parse(feature_parity_replay_path, state=config)

    def victim(tick: int) -> gem.CreepState:
        return next(c for c in match.at(tick=tick).creeps if c.handle == 15484815)

    assert victim(78689).position is not None
    for tick in (78690, 78757):
        held = victim(tick)
        assert held.parent_handle == 6668703
        assert held.position is None and held.position_tick is None
    assert all(c.handle != 15484815 for c in match.at(tick=78758).creeps)
