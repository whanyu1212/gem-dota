"""Tick-level HY-728 observations beyond the whole-match Bex counters.

References: pinned odota Parse.java (combat fields), Clarity CombatLog.java
(event ticks), Manta modifier.go and gem.results.state (live state).
"""

from __future__ import annotations

from typing import TYPE_CHECKING

import pyarrow.compute as pc

if TYPE_CHECKING:
    import pyarrow as pa

    import gem

_BEX = "npc_dota_hero_bex"
_RUBICK = "npc_dota_hero_rubick"
_MORPH = "npc_dota_hero_morphling"
_TENDRIL = "npc_dota_bex_tendril"
_CONSUMED = "modifier_item_ultimate_scepter_consumed"

# Last cast with the item, first consumed modifier observation, next cast.
_SCEPTER = {
    9172103960: (92004, 95484, 101556),
    9172107141: (80442, 82658, 85628),
    9172108689: (88054, 91234, 96442),
}


def _expect(
    match: gem.ParsedMatch, tick: int, label: str, actual: object, expected: object
) -> None:
    if actual != expected:
        # Worker stderr reaches the controller. Keep replay payloads on the VM.
        raise ValueError(f"Match {match.match_id} tick {tick} {label} mismatch")


def _casts(match: gem.ParsedMatch, tick: int, spell: str, *casters: str) -> None:
    observed = sorted(
        e.attacker_name
        for e in match.combat_log
        if e.tick == tick and e.log_type == "ABILITY" and e.inflictor_name == spell
    )
    _expect(match, tick, f"{spell} casters", observed, sorted(casters))


def _modifier(match: gem.ParsedMatch, tick: int, caster: str, name: str, present: bool) -> None:
    hero = match.at(tick=tick).hero(caster)
    mods = hero.active_modifiers if hero else None
    observed = None if mods is None else any(m.name == name for m in mods)
    _expect(match, tick, f"{caster} {name}", observed, present)


def _scepter(match: gem.ParsedMatch, before: int, change: int, after: int) -> None:
    for tick, item in ((before, True), (after, False)):
        _casts(match, tick, "bex_tendril", _BEX)
        hero = match.at(tick=tick).hero(_BEX)
        inventory = hero.inventory if hero else None
        held = (
            None
            if inventory is None
            else any(i.name == "item_ultimate_scepter" for i in inventory.items)
        )
        _expect(match, tick, "Bex Scepter item", held, item)
        _modifier(match, tick, _BEX, _CONSUMED, not item)
    _modifier(match, change - 1, _BEX, _CONSUMED, False)
    _modifier(match, change, _BEX, _CONSUMED, True)


def _lives(
    match: gem.ParsedMatch,
    tick: int,
    name: str,
    expected: list[tuple[int, int, int]],
) -> None:
    observed = sorted(
        (u.handle, u.life_start_tick, u.owner_player_id)
        for u in match.at(tick=tick).units
        if u.unit_name == name
    )
    _expect(match, tick, f"{name} lives", observed, expected)


def _isolated(
    match: gem.ParsedMatch,
    modifiers: pa.Table,
    cast: int,
    start: int,
    end: int,
    handle: int,
    owner: int,
    deaths: int,
) -> None:
    # The screen used a padded observation window. A quiet window cannot prove a miss.
    _casts(match, cast, "bex_tendril", _BEX)
    for tick in (start, end - 1, end):
        _lives(match, tick, _TENDRIL, [] if tick == end else [(handle, start, owner)])
    first, last = cast - 30, end + 90
    events = [
        e
        for e in match.combat_log
        if first <= e.tick <= last
        and (e.attacker_name == _TENDRIL or e.inflictor_name == "bex_tendril")
    ]
    _expect(match, cast, "Tendril damage", [e.tick for e in events if e.log_type == "DAMAGE"], [])
    kills = [e for e in events if e.log_type == "DEATH" and e.target_name != _TENDRIL]
    _expect(match, cast, "Tendril deaths", len(kills), deaths)
    tick = pc.field("first_observed_tick")
    slows = modifiers.filter(
        (pc.field("name") == "modifier_bex_tendril_slow") & (tick >= first) & (tick <= last)
    )
    _expect(match, cast, "Tendril slow starts", slows["first_observed_tick"].to_pylist(), [])


def _no_cast(match: gem.ParsedMatch, units: pa.Table, start: int, end: int) -> None:
    # Phase and order evidence came from a separate raw probe. Only check the
    # absence of a nearby Bex cast and owned Tendril start in the parsed data.
    casts = [
        e.tick
        for e in match.combat_log
        if abs(e.tick - end) <= 2
        and e.log_type == "ABILITY"
        and e.attacker_name == _BEX
        and e.inflictor_name == "bex_tendril"
    ]
    _expect(match, end, "Bex Tendril casts", casts, [])
    life = pc.field("life_start_tick")
    starts = units.filter(
        (pc.field("unit_name") == _TENDRIL)
        & (pc.field("owner_player_id") == 3)
        & (life >= start - 2)
        & (life <= end + 18)
    )
    _expect(match, end, "Bex Tendril starts", starts["life_start_tick"].to_pylist(), [])


def _horrors(match: gem.ParsedMatch) -> None:
    # Same-owner timing only. The replay does not identify a parent.
    normal = "npc_dota_bex_cosmic_horror"
    _lives(match, 73157, normal, [(3768940, 73078, 0)])
    _lives(match, 73158, normal, [])
    _lives(match, 73168, normal + "_lesser", [(3557942, 73168, 0), (8292001, 73168, 0)])


def check_cases(match: gem.ParsedMatch, tables: dict[str, pa.Table]) -> None:
    """Check selected HY-728 observations beyond aggregate counts.

    Args:
        match: Complete replay parsed with all spectator state layers.
        tables: Validated state tables for this match.

    Raises:
        ValueError: A selected observation differs from the screened replay.
    """
    mid = match.match_id
    if mid in _SCEPTER:
        _scepter(match, *_SCEPTER[mid])
    if mid == 9172111224:
        _casts(match, 101038, "bex_shriek", _BEX, _RUBICK)
    elif mid == 9170978758:
        _casts(match, 95160, "bex_shriek", _MORPH)
        _casts(match, 95162, "bex_shriek", _BEX)
    elif mid == 9171087191:
        for tick, spell in ((79930, "bex_shriek"), (79954, "bex_cosmic_horrors")):
            _casts(match, tick, spell, _MORPH)
            _modifier(match, tick, _MORPH, "modifier_item_aghanims_shard", True)
    elif mid == 9172107141:
        _horrors(match)
    elif mid == 9172117183:
        # The full handle spans many lives. This one changes owner in place.
        for tick, owner in ((83839, 8), (83840, 4)):
            owners = [
                u.owner_player_id
                for u in match.at(tick=tick).units
                if u.handle == 12305175
                and u.life_start_tick == 83654
                and u.unit_name == "npc_dota_bex_cosmic_horror_lesser"
            ]
            _expect(match, tick, "Lesser Horror 12305175 owner", owners, [owner])
    elif mid == 9172101051:
        _casts(match, 77680, "bex_tendril", _RUBICK)
        _casts(match, 94126, "bex_tendril", _BEX)
        _casts(match, 94170, "bex_tendril", _RUBICK)
        _lives(match, 94184, _TENDRIL, [(7128417, 94140, 3), (16253828, 94184, 6)])
        _no_cast(match, tables["state_unit_status"], 62828, 62836)
        _no_cast(match, tables["state_unit_status"], 90110, 90116)
    elif mid == 9172103960:
        _isolated(match, tables["state_modifiers"], 71034, 71034, 71694, 3410113, owner=3, deaths=0)
        _isolated(
            match, tables["state_modifiers"], 101556, 101562, 102222, 8506586, owner=3, deaths=0
        )
    elif mid == 9170903340:
        _isolated(match, tables["state_modifiers"], 89398, 89412, 90072, 2541264, owner=6, deaths=3)
