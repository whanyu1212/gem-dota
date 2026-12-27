"""Deterministic cases from HY-727. Reference: scripts/_state_bex.py."""

from __future__ import annotations

from dataclasses import asdict, fields, replace
from types import SimpleNamespace as Record

import pyarrow as pa
import pytest

from gem.combat.log import CombatLogEntry, CombatLogType
from gem.results.state import ActiveModifier
from scripts._state_bex import measure_bex


@pytest.fixture
def tables():
    return {
        "state_modifiers": pa.table({"name": ["modifier_other"]}),
        "state_heroes": pa.table({"player_id": [0], "tick": [4052]}),
        "state_unit_status": pa.table(
            {"unit_id": [1], "life_start_tick": [1], "unit_name": ["other"]}
        ),
    }


def _match(states, casts=(), players=()):
    def at(*, tick):
        return Record(player=lambda pid: states[tick, pid])

    return Record(at=at, players=players, combat_log=casts)


def _cast(tick, name, caster="bex", target=""):
    return CombatLogEntry(
        tick,
        CombatLogType.ABILITY,
        attacker_is_hero=True,
        attacker_name="npc_dota_hero_" + caster,
        inflictor_name="bex_" + name,
        target_name=target,
        ability_level=1,
    )


def test_copies_and_stop_are_separate_from_bex_casts_and_radial_effect(tables):
    spells = {"bex_shriek_stop": 1, "bex_eldritch_grasp": 1}
    bex = Record(hero_name="npc_dota_hero_bex", player_id=3, ability_uses=spells, aghanims_shard=0)
    stop = _cast(35292, "shriek_stop")
    casts = [
        _cast(1, "shriek", "rubick"),
        _cast(2, "cosmic_horrors", "morphling"),
        _cast(16672, "eldritch_grasp", target="npc_dota_hero_axe"),
        stop,
        replace(stop, log_type=CombatLogType.DAMAGE),
        replace(_cast(5, "other", "rubick"), inflictor_name="rubick_spell_steal"),
    ]
    rubick = Record(
        hero_name="npc_dota_hero_rubick", ability_uses={"bex_shriek": 1, "rubick_spell_steal": 1}
    )
    morph = Record(hero_name="npc_dota_hero_morphling", ability_uses={"bex_cosmic_horrors": 1})
    states = {
        (16672, 3): Record(ability_levels={}),
        (16702, 3): Record(ability_levels=spells),
        (35292, 3): Record(ability_levels=spells),
    }
    match = _match(states, casts, [bex, rubick, morph])
    assert measure_bex(match, tables) == {
        "pick": 1,
        "bex_shriek_stop": 1,
        "first_stop_tick": 35292,
        "level_lag": 1,
        "rubick_shriek": 1,
        "morphling_cosmic_horrors": 1,
        "bex_eldritch_grasp": 1,
        "targets": 1,
    }
    rubick.ability_uses = {"bex_engorge": 1, "rubick_spell_steal": 1}
    assert measure_bex(match, tables)["aggregate_mismatch"] == 1


def test_tendril_uses_cast_time_scepter_and_counts_distinct_lesser_lives(tables):
    # 9165348656 has both Scepter paths and a reused Lesser Horror handle.
    spells = {"bex_tendril": 1}
    bex = Record(
        hero_name="npc_dota_hero_bex",
        player_id=1,
        ability_uses={"bex_tendril": 2},
        aghanims_shard=1,
    )
    item = Record(name="item_ultimate_scepter")
    consumed = Record(name="modifier_item_ultimate_scepter_consumed")
    states = {
        (31228, 1): Record(
            ability_levels=spells, inventory=Record(items=[item]), active_modifiers=()
        ),
        (54162, 1): Record(
            ability_levels=spells, inventory=Record(items=[]), active_modifiers=[consumed]
        ),
    }
    tables["state_unit_status"] = pa.table(
        {
            "unit_id": [1, 1, 1],
            "life_start_tick": [40062, 36766, 36766],
            "unit_name": ["npc_dota_bex_cosmic_horror_lesser"] * 3,
        }
    )
    match = _match(states, [_cast(31228, "tendril"), _cast(54162, "tendril")], [bex])
    assert measure_bex(match, tables) == {
        "pick": 1,
        "shard": 1,
        "bex_tendril": 2,
        "item": 1,
        "consumed": 1,
        "first_item_tick": 31228,
        "first_consumed_tick": 54162,
        "lesser": 2,
        "first_lesser_tick": 36766,
    }
    states[54162, 1].inventory.items.append(item)
    assert measure_bex(match, tables)["ambiguous_scepter"] == 1
    states[54162, 1].active_modifiers = None
    assert measure_bex(match, tables)["missing_scepter_history"] == 1


def _mod(name, tick, serial, stacks=None):
    values = dict.fromkeys(f.name for f in fields(ActiveModifier))
    values.update(
        name="modifier_bex_" + name,
        parent_handle=42,
        index=7,
        serial_num=serial,
        stack_count=stacks,
        first_observed_tick=tick,
        observed_tick=tick,
    )
    return ActiveModifier(**values)


def _history(*mods):
    rows = []
    for mod in mods:
        rows.append(
            dict(player_id=0, track_id=7, tick=mod.observed_tick, present=True, **asdict(mod))
        )
    rows.append(dict(rows[-1], tick=mods[-1].observed_tick + 1, present=False, name=None))
    return pa.Table.from_pylist(rows)


def test_madness_refresh_explicit_zero_omission_and_reset_on_reuse(tables):
    original = _mod("madness_tracker", 40432, 1, 5)
    zero = replace(original, observed_tick=40434, stack_count=0)
    omitted = replace(original, observed_tick=40436, stack_count=None)
    fresh = _mod("madness_tracker", 40438, 2, 1)
    tables["state_modifiers"] = _history(original, zero, omitted, fresh)
    states = {
        (m.observed_tick, 0): Record(active_modifiers=(m,))
        for m in (original, zero, omitted, fresh)
    }
    states[40439, 0] = Record(active_modifiers=())
    match = _match(states)
    assert measure_bex(match, tables) == {
        "madness_tracker": 2,
        "ends": 2,
        "tracker_ends": 2,
        "writes": 4,
        "stacks": 3,
        "stack_change": 1,
    }
    states[40434, 0].active_modifiers = (original, zero)
    assert measure_bex(match, tables)["modifier_mismatch"] == 1
    states[40434, 0].active_modifiers = (zero,)
    states[40436, 0].active_modifiers = (zero,)
    states[40439, 0].active_modifiers = (fresh,)
    result = measure_bex(match, tables)
    assert result["modifier_mismatch"] == result["stale_modifier"] == 1


@pytest.mark.parametrize(
    "name,tick",
    [
        ("madness_intrinsic", 4030),
        ("howling_mass_transform", 37654),
        ("shriek_radial", 37708),
        ("engorge_victim", 44392),
        ("howling_mass_ejection_knockback", 44452),
        ("eldritch_grasp_latch", 44496),
        ("eldritch_grasp_pull", 42712),
    ],
)
def test_distinct_modifier_evidence_and_first_eligible_sample(tables, name, tick):
    mod = _mod(name, tick, 1)
    start = max(4052, tick)
    tables["state_modifiers"] = _history(mod).set_column(2, "tick", pa.array([tick, start + 1]))
    states = {
        (start, 0): Record(active_modifiers=(mod,)),
        (start + 1, 0): Record(active_modifiers=()),
    }
    expected = {name: 1, "writes": 1, "ends": 1}
    if tick < start:
        expected["early"] = 1
    assert measure_bex(_match(states), tables) == expected


def test_incomplete_evidence_does_not_pass_as_a_clean_cast(tables):
    bex = Record(hero_name="npc_dota_hero_bex", player_id=4, ability_uses={}, aghanims_shard=None)
    casts = [_cast(1, "shriek", "axe"), _cast(2, "eldritch_grasp"), _cast(3, "shriek")]
    states = {(2, 4): None, (3, 4): Record(ability_levels={}), (33, 4): Record(ability_levels={})}
    assert measure_bex(_match(states, casts, [bex]), tables) == {
        "pick": 1,
        "unknown_shard": 1,
        "unexpected_caster": 1,
        "unexpected_target": 1,
        "bex_eldritch_grasp": 1,
        "missing_caster": 1,
        "bex_shriek": 1,
        "level_lag": 1,
        "level_unresolved": 1,
        "aggregate_mismatch": 1,
    }


def test_unrelated_replacement_ends_the_track_without_inheriting_stacks(tables):
    first = _mod("madness_tracker", 4052, 1, 10)
    other = replace(_mod("shriek", 4054, 2), name="modifier_other")
    second = _mod("madness_tracker", 4056, 3, 2)
    tables["state_modifiers"] = _history(first, other, second)
    states = {(m.observed_tick, 0): Record(active_modifiers=(m,)) for m in (first, other, second)}
    states[4057, 0] = Record(active_modifiers=())
    assert measure_bex(_match(states), tables) == {
        "madness_tracker": 2,
        "ends": 2,
        "tracker_ends": 2,
        "writes": 2,
        "stacks": 2,
    }


def test_equal_refresh_and_new_serial_are_not_stack_changes(tables):
    start = _mod("madness_tracker", 4052, 1, 8)
    refresh = replace(start, observed_tick=4054)
    fresh = _mod("madness_tracker", 4056, 2, 3)
    tables["state_modifiers"] = _history(start, refresh, fresh)
    states = {(m.observed_tick, 0): Record(active_modifiers=(m,)) for m in (start, refresh, fresh)}
    states[4057, 0] = Record(active_modifiers=())
    assert "stack_change" not in measure_bex(_match(states), tables)
