"""Bex & Bogg observations in the frozen state corpus.

References: odota/parser CreateParsedDataBlob.java (casts), dotabuff/manta
modifier.go and clarity Modifiers.java (ActiveModifiers), gem/results/state.py.
"""

from __future__ import annotations

from collections import Counter
from typing import TYPE_CHECKING

import pyarrow.compute as pc

from gem.results.state import ActiveModifier, HeroState
from tests._state_oracle import _record

if TYPE_CHECKING:
    import pyarrow as pa

    import gem
    from gem.combat.log import CombatLogEntry

_BEX = "npc_dota_hero_bex"
_TRACKER = "modifier_bex_madness_tracker"
_UNITS = {
    "npc_dota_bex_cosmic_horror": "normal",
    "npc_dota_bex_cosmic_horror_lesser": "lesser",
    "npc_dota_bex_tendril": "tendril",
}


def _scepter(hero: HeroState, tick: int, counts: Counter[str]) -> None:
    if hero.inventory is None or hero.active_modifiers is None:
        counts["missing_scepter_history"] += 1
        return
    item = any(i.name == "item_ultimate_scepter" for i in hero.inventory.items)
    consumed = "modifier_item_ultimate_scepter_consumed" in {m.name for m in hero.active_modifiers}
    if item == consumed:
        counts["ambiguous_scepter"] += 1
        return
    kind = "item" if item else "consumed"
    counts[kind] += 1
    counts.setdefault(f"first_{kind}_tick", tick)


def _casts(match: gem.ParsedMatch, counts: Counter[str]) -> None:
    bex = next((p for p in match.players if p.hero_name == _BEX), None)
    if bex:
        counts["pick"] = 1
        if bex.aghanims_shard is None:
            counts["unknown_shard"] += 1
        else:
            counts["shard"] = bex.aghanims_shard
    uses: Counter[tuple[str, str]] = Counter()
    for event in match.combat_log:
        name = event.inflictor_name or ""
        if event.log_type != "ABILITY" or not name.startswith("bex_"):
            continue
        if event.attacker_name not in {_BEX, "npc_dota_hero_rubick", "npc_dota_hero_morphling"}:
            counts["unexpected_caster"] += 1
            continue
        caster = event.attacker_name.removeprefix("npc_dota_hero_")
        counts[f"{caster}_{name.removeprefix('bex_')}"] += 1
        if bool(event.target_name) != (name == "bex_eldritch_grasp"):
            counts["unexpected_target"] += 1
        if event.target_name:
            counts["targets"] += 1
        if event.attacker_is_hero:
            uses[event.attacker_name, name] += 1
        if event.attacker_name == _BEX and bex:
            _cast_state(match, bex.player_id, event, counts)

    totals = Counter(
        {
            (player.hero_name, name): value
            for player in match.players
            for name, value in player.ability_uses.items()
            if name.startswith("bex_")
        }
    )
    if uses != totals:
        counts["aggregate_mismatch"] += 1


def _cast_state(
    match: gem.ParsedMatch, pid: int, event: CombatLogEntry, counts: Counter[str]
) -> None:
    name = event.inflictor_name
    hero = match.at(tick=event.tick).player(pid)
    if hero is None:
        counts["missing_caster"] += 1
        return
    if hero.ability_levels.get(name) != event.ability_level:
        counts["level_lag"] += 1
        later = match.at(tick=event.tick + 30).player(pid)
        if later is None or later.ability_levels.get(name) != event.ability_level:
            counts["level_unresolved"] += 1
    if name == "bex_shriek_stop":
        counts.setdefault("first_stop_tick", event.tick)
    if name == "bex_tendril":
        _scepter(hero, event.tick, counts)


def _identity(mod: ActiveModifier) -> tuple[int, int, int]:
    return mod.parent_handle, mod.index, mod.serial_num


def _modifiers(match: gem.ParsedMatch, tables: dict[str, pa.Table], counts: Counter[str]) -> None:
    table = tables["state_modifiers"]
    if not pc.any(pc.starts_with(table["name"], "modifier_bex_")).as_py():
        return
    first: dict[int, int] = {}
    for row in tables["state_heroes"].select(["player_id", "tick"]).to_pylist():
        first.setdefault(row["player_id"], row["tick"])

    # Tracks are reusable. Keep clears and unrelated replacements, even when
    # they carry no Bex name, and compare the prior instance at that tick.
    live: dict[tuple[int, int], ActiveModifier] = {}
    for batch in table.to_batches(max_chunksize=1024):
        for row in batch.to_pylist():
            pid, tick = row["player_id"], row["tick"]
            key = pid, row["track_id"]
            old = live.pop(key, None)
            mod = None
            if row["present"] and (row["name"] or "").startswith("modifier_bex_"):
                mod = _record(ActiveModifier, row)
                live[key] = mod
            if not old and not mod:
                continue
            _transition(match, pid, tick, first[pid], old, mod, counts)


def _transition(
    match: gem.ParsedMatch,
    pid: int,
    tick: int,
    first_tick: int,
    old: ActiveModifier | None,
    mod: ActiveModifier | None,
    counts: Counter[str],
) -> None:
    if tick < first_tick:
        counts["early"] += 1
    hero = match.at(tick=max(tick, first_tick)).player(pid)
    active = hero.active_modifiers if hero else None
    same = old is not None and mod is not None and _identity(old) == _identity(mod)
    if old and not same:
        counts["ends"] += 1
        if old.name == _TRACKER:
            counts["tracker_ends"] += 1
        if active is None or any(_identity(m) == _identity(old) for m in active):
            counts["stale_modifier"] += 1
    if mod and mod.name:
        counts["writes"] += 1
        if not same:
            counts[mod.name.removeprefix("modifier_bex_")] += 1
        if [m for m in active or () if _identity(m) == _identity(mod)] != [mod]:
            counts["modifier_mismatch"] += 1
        if mod.name == _TRACKER:
            _stack(old if same else None, mod.stack_count, counts)


def _stack(previous: ActiveModifier | None, value: int | None, counts: Counter[str]) -> None:
    if value is None:
        return
    counts["stacks"] += 1
    if previous and previous.stack_count is not None and previous.stack_count != value:
        counts["stack_change"] = 1


def measure_bex(match: gem.ParsedMatch, tables: dict[str, pa.Table]) -> dict[str, int]:
    """Collect sparse counters for comparison with the frozen replay fixtures.

    Args:
        match: Complete match with all spectator state layers.
        tables: Validated Parquet history for the same match.

    Returns:
        Match-local observations and query discrepancies, including controls.
    """
    counts: Counter[str] = Counter()
    _casts(match, counts)
    _modifiers(match, tables, counts)
    status = tables["state_unit_status"]
    lives = status.filter(pc.starts_with(status["unit_name"], "npc_dota_bex_"))
    seen = set()
    for row in lives.select(["unit_id", "life_start_tick", "unit_name"]).to_pylist():
        key = row["unit_id"], row["life_start_tick"]
        if key not in seen:
            seen.add(key)
            kind = _UNITS.get(row["unit_name"], "unknown_unit")
            counts[kind] += 1
            if kind == "lesser":
                tick = row["life_start_tick"]
                counts["first_lesser_tick"] = min(tick, counts.get("first_lesser_tick", tick))
    return dict(+counts)
