"""Public replay regressions for supported unit lifetimes and ownership."""

from __future__ import annotations

from pathlib import Path

import pytest

import gem


def _unit(match: gem.ParsedMatch, tick: int, handle: int) -> gem.UnitState:
    (unit,) = [u for u in match.at(tick=tick).units if u.handle == handle]
    return unit


@pytest.mark.integration
@pytest.mark.slow
def test_lycan_wolf_changes_owner_without_starting_a_new_life(short_replay_path: Path) -> None:
    match = gem.parse(short_replay_path, state=gem.StateConfig.from_layers("units"))
    handle = 6473955
    after = _unit(match, 49096, handle)
    before = _unit(match, 49095, handle)
    assert isinstance(after, gem.UnitState)
    assert before.kind == after.kind == "summon"
    assert before.unit_name == after.unit_name == "npc_dota_lycan_wolf4"
    assert before.life_start_tick == after.life_start_tick == after.first_seen_tick == 48976
    assert (before.team, before.owner_handle, before.owner_player_id) == (3, 115012, 5)
    assert (after.team, after.owner_handle, after.owner_player_id) == (2, 9553328, 3)
    assert before.summoned_flag is after.summoned_flag is True
    assert before.control_mask == 32 and after.control_mask == 8
    assert not before.dominated and after.dominated
    assert after.player_owner_id == 5
    assert (after.hp, after.max_hp, after.status_tick) == (977, 1000, 49096)
    assert after.position == pytest.approx((10283.03125, 18764.59375))
    assert not match.at(tick=49096).heroes
    assert _unit(match, 50475, handle).owner_player_id == 3
    for tick in (48975, 50476, 50554):
        assert all(u.handle != handle for u in match.at(tick=tick).units)


@pytest.mark.integration
@pytest.mark.slow
def test_chaos_knight_illusion_reuses_handle_after_death(long_replay_path: Path) -> None:
    match = gem.parse(long_replay_path, state=gem.StateConfig.from_layers("units", "heroes"))
    handle = 9717948
    first = _unit(match, 42378, handle)
    second = _unit(match, 46626, handle)
    assert first.kind == second.kind == "illusion"
    assert first.first_seen_tick == second.first_seen_tick == 42378
    assert (first.life_start_tick, first.hp, first.illusion_label) == (42378, 1180, "illusion_0")
    assert (second.life_start_tick, second.hp, second.illusion_label) == (46626, 1380, "illusion_1")
    assert first.illusion_flag is second.illusion_flag is None
    assert first.replicated_hero_handle == second.replicated_hero_handle == 11945348
    assert first.owner_player_id == second.owner_player_id == 2
    assert second.position_tick == 46626
    assert len(match.at(tick=46626).heroes) == 10
    assert _unit(match, 43443, handle).life_start_tick == 42378
    for tick in (42377, 43444, 43488, 46625, 48500):
        assert all(u.handle != handle for u in match.at(tick=tick).units)
