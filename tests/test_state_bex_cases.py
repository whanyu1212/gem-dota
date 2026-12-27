"""Regression checks for the selected HY-728 supplement windows."""

from __future__ import annotations

from types import SimpleNamespace as Record

import pyarrow as pa
import pytest

from gem.combat.log import CombatLogEntry, CombatLogType
from scripts._state_bex_cases import check_cases


def _cast(tick, caster="bex", spell="tendril"):
    return CombatLogEntry(
        tick,
        CombatLogType.ABILITY,
        attacker_name="npc_dota_hero_" + caster,
        inflictor_name="bex_" + spell,
    )


def test_other_replays_need_no_case_data():
    check_cases(Record(match_id=9165310322), {})


@pytest.mark.parametrize(
    ("mid", "caster", "copy", "original"),
    [(9172111224, "rubick", 101038, 101038), (9170978758, "morphling", 95160, 95162)],
)
def test_copied_shrieks_retain_both_casters(mid, caster, copy, original):
    casts = [_cast(copy, caster, "shriek"), _cast(original, "bex", "shriek")]
    match = Record(match_id=mid, combat_log=casts)
    check_cases(match, {})
    casts[0] = _cast(copy, "bex", "shriek")
    with pytest.raises(ValueError) as exc:
        check_cases(match, {})
    assert str(exc.value) == f"Match {mid} tick {copy} bex_shriek casters mismatch"


def test_morphling_shard_checked_at_both_casts():
    casts = [_cast(79930, "morphling", "shriek"), _cast(79954, "morphling", "cosmic_horrors")]
    shard = Record(name="modifier_item_aghanims_shard")
    states = {79930: [shard], 79954: [shard]}

    def at(*, tick):
        return Record(
            hero=lambda name: (
                Record(active_modifiers=states[tick]) if name == "npc_dota_hero_morphling" else None
            )
        )

    match = Record(match_id=9171087191, combat_log=casts, at=at)
    check_cases(match, {})
    states[79954] = []
    with pytest.raises(ValueError, match="79954 .*shard"):
        check_cases(match, {})


def test_transfer_follows_same_lesser_life():
    def lesser(owner):
        return Record(
            unit_name="npc_dota_bex_cosmic_horror_lesser",
            handle=12305175,
            life_start_tick=83654,
            owner_player_id=owner,
        )

    units = {83839: lesser(8), 83840: lesser(4)}
    unrelated = lesser(8)
    unrelated.handle += 1
    match = Record(match_id=9172117183, at=lambda tick: Record(units=[units[tick], unrelated]))
    check_cases(match, {})
    units[83840].owner_player_id = 8
    with pytest.raises(ValueError, match="83840 .*owner"):
        check_cases(match, {})
    units[83840] = lesser(4)
    units[83840].life_start_tick = 83840
    with pytest.raises(ValueError, match="83840 .*owner"):
        check_cases(match, {})


def _tendril(handle, start, owner):
    return Record(
        unit_name="npc_dota_bex_tendril",
        handle=handle,
        life_start_tick=start,
        owner_player_id=owner,
    )


def test_scepter_transition_and_quiet_casts():
    item = Record(name="item_ultimate_scepter")
    consumed = Record(name="modifier_item_ultimate_scepter_consumed")
    held = Record(inventory=Record(items=[item]), active_modifiers=[])
    upgraded = Record(inventory=Record(items=[]), active_modifiers=[consumed])
    states = {92004: held, 95483: held, 95484: upgraded, 101556: upgraded}
    casts = [_cast(t) for t in (71034, 92004, 101556)]
    first = _tendril(3410113, 71034, 3)
    second = _tendril(8506586, 101562, 3)
    lives = {71034: [first], 71693: [first], 101562: [second], 102221: [second]}
    match = Record(
        match_id=9172103960,
        combat_log=casts,
        at=lambda tick: Record(hero=lambda name: states[tick], units=lives.get(tick, [])),
    )
    tables = {
        "state_modifiers": pa.table(
            {"first_observed_tick": [71003], "tick": [71033], "name": ["modifier_bex_tendril_slow"]}
        )
    }
    check_cases(match, tables)
    # The expected owner and handle cannot substitute for a Tendril name.
    other = _tendril(3410113, 71034, 3)
    other.unit_name = "npc_dota_bex_cosmic_horror"
    lives[71034] = [other]
    with pytest.raises(ValueError, match="71034 .*tendril lives"):
        check_cases(match, tables)
    lives[71034] = [first]
    lives[71693] = []
    with pytest.raises(ValueError, match="71693 .*tendril lives"):
        check_cases(match, tables)
    lives[71693] = [first]
    states[95483] = upgraded
    with pytest.raises(ValueError, match="95483 .*consumed"):
        check_cases(match, tables)
    states[95483] = held
    upgraded.inventory.items.append(item)
    with pytest.raises(ValueError, match="101556 Bex Scepter item"):
        check_cases(match, tables)
    upgraded.inventory.items.clear()
    tables["state_modifiers"] = pa.table(
        {"first_observed_tick": [71004], "name": ["modifier_bex_tendril_slow"]}
    )
    with pytest.raises(ValueError, match="71034 Tendril slow"):
        check_cases(match, tables)


def test_deaths_without_tendril_damage_exclude_self_death():
    deaths = [
        CombatLogEntry(
            89614,
            CombatLogType.DEATH,
            attacker_name="npc_dota_bex_tendril",
            inflictor_name="bex_tendril",
            target_name="npc_dota_creep_goodguys_melee_upgraded",
        )
    ] * 3
    self_death = CombatLogEntry(
        90072,
        CombatLogType.DEATH,
        attacker_name="npc_dota_bex_tendril",
        target_name="npc_dota_bex_tendril",
    )
    earlier = CombatLogEntry(89367, CombatLogType.DAMAGE, inflictor_name="bex_tendril")
    unrelated = CombatLogEntry(89399, CombatLogType.DAMAGE, inflictor_name="bex_shriek")
    events = [_cast(89398), self_death, earlier, unrelated, *deaths]
    unit = _tendril(2541264, 89412, 6)
    match = Record(
        match_id=9170903340,
        combat_log=events,
        at=lambda tick: Record(units=[unit] if 89412 <= tick < 90072 else []),
    )
    tables = {
        "state_modifiers": pa.table(
            {"first_observed_tick": [90163], "name": ["modifier_bex_tendril_slow"]}
        )
    }
    check_cases(match, tables)
    slow = tables["state_modifiers"]
    tables["state_modifiers"] = pa.table(
        {"first_observed_tick": [90162], "name": ["modifier_bex_tendril_slow"]}
    )
    with pytest.raises(ValueError, match="89398 Tendril slow"):
        check_cases(match, tables)
    tables["state_modifiers"] = slow
    events.append(CombatLogEntry(89368, CombatLogType.DAMAGE, attacker_name="npc_dota_bex_tendril"))
    with pytest.raises(ValueError, match="89398 Tendril damage"):
        check_cases(match, tables)
    events[-1] = CombatLogEntry(90162, CombatLogType.DAMAGE, inflictor_name="bex_tendril")
    with pytest.raises(ValueError, match="89398 Tendril damage"):
        check_cases(match, tables)
    del events[-2:]
    with pytest.raises(ValueError, match="89398 Tendril deaths"):
        check_cases(match, tables)


def test_no_cast_windows_track_only_bex_and_include_spawn_boundaries():
    casts = [_cast(77680, "rubick"), _cast(94126), _cast(94170, "rubick"), _cast(62836, "rubick")]
    units = [_tendril(7128417, 94140, 3), _tendril(16253828, 94184, 6)]
    match = Record(match_id=9172101051, combat_log=casts, at=lambda tick: Record(units=units))

    def tables(owner, start=90134):
        return {
            "state_unit_status": pa.table(
                {
                    "unit_name": ["npc_dota_bex_tendril"] * 2,
                    "life_start_tick": [62855, start],
                    "owner_player_id": [3, owner],
                }
            )
        }

    check_cases(match, tables(6))
    units[1].owner_player_id = 3
    with pytest.raises(ValueError, match="94184 .*tendril lives"):
        check_cases(match, tables(6))
    units[1].owner_player_id = 6
    for start in (90108, 90134):
        with pytest.raises(ValueError, match="90116 Bex Tendril starts"):
            check_cases(match, tables(3, start))
    casts.append(_cast(62834))
    with pytest.raises(ValueError, match="62836 Bex Tendril casts"):
        check_cases(match, tables(6))


def test_normal_end_and_two_same_owner_lesser_starts():
    item = Record(name="item_ultimate_scepter")
    consumed = Record(name="modifier_item_ultimate_scepter_consumed")
    previous = Record(inventory=Record(items=[item]), active_modifiers=[])
    later = Record(inventory=Record(items=[]), active_modifiers=[consumed])

    def horror(handle, start, suffix=""):
        return Record(
            unit_name="npc_dota_bex_cosmic_horror" + suffix,
            handle=handle,
            life_start_tick=start,
            owner_player_id=0,
        )

    lives = {
        73157: [horror(3768940, 73078)],
        73158: [],
        73168: [horror(8292001, 73168, "_lesser"), horror(3557942, 73168, "_lesser")],
    }

    def at(*, tick):
        return Record(
            hero=lambda name: previous if tick < 82658 else later, units=lives.get(tick, [])
        )

    match = Record(match_id=9172107141, combat_log=[_cast(80442), _cast(85628)], at=at)
    check_cases(match, {})
    lives[73158] = lives[73157]
    with pytest.raises(ValueError, match="73158 .*horror lives"):
        check_cases(match, {})
    lives[73158] = []
    lives[73168][1].owner_player_id = 1
    with pytest.raises(ValueError, match="73168 .*lesser lives"):
        check_cases(match, {})
