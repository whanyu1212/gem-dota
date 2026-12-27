"""Per-hero evidence for the on-demand state corpus.

References: odota/parser Parse.java (draft and player identity), CreateParsedDataBlob.java
(player aggregates), gem/results/state.py and gem/results/perspective.py.
"""

from __future__ import annotations

from collections import Counter
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    import pyarrow as pa

    import gem

CHECKS = 41
ALIASES = {"npc_dota_hero_bex": ("Bex & Bogg", "Bex and Bogg")}
HISTORIES = ("heroes", "abilities", "visibility", "hero_items", "cooldown_sources", "modifiers")
FIELDS = ("position", "hp", "mana", "inventory", "cooldowns", "active_modifiers")
REQUIRED = (*FIELDS, "ability_levels")
COUNTS = (
    "alias_checks",
    "alias_failures",
    "samples",
    "upgrades",
    "casts",
    "damage",
    *REQUIRED,
    "movement",
    "visible",
    "hidden",
    "unknown",
    "current",
    "last_seen",
    "hidden_current",
    *HISTORIES,
)


def _roster(match: gem.ParsedMatch) -> None:
    from gem import catalog

    players = match.players
    if len(players) != 10 or {p.player_id for p in players} != set(range(10)):
        raise ValueError(f"Match {match.match_id} needs ten distinct player slots")
    if Counter(p.team for p in players) != {2: 5, 3: 5}:
        raise ValueError(f"Match {match.match_id} needs five players per team")
    picks = Counter((x.hero_id, x.hero_name, x.team) for x in match.draft if x.is_pick)
    roster = Counter((p.hero_id, p.hero_name, p.team) for p in players)
    if len({p.hero_id for p in players}) != 10 or picks != roster:
        raise ValueError(f"Match {match.match_id} needs ten distinct heroes matching the draft")
    for p in players:
        if (
            p.hero_id <= 0
            or catalog.hero_id(p.hero_name) != p.hero_id
            or catalog.hero_npc_name(p.hero_name) != p.hero_name
        ):
            raise ValueError(f"Match {match.match_id} unknown hero in slot {p.player_id}")


def _sample(match: gem.ParsedMatch, tick: int, counts: dict[str, Counter[str]]) -> None:
    state = match.at(tick=tick)
    views = {
        2: match.at(tick=tick, perspective="dire"),
        3: match.at(tick=tick, perspective="radiant"),
    }
    for player in match.players:
        row = counts[player.hero_name]
        hero = state.player(player.player_id)
        if hero is None or (hero.hero_name, hero.team) != (player.hero_name, player.team):
            raise ValueError(
                f"Match {match.match_id} wrong hero at tick {tick} in slot {player.player_id}"
            )
        for alias in ALIASES.get(player.hero_name, ()):
            row["alias_checks"] += 1
            row["alias_failures"] += int(state.hero(alias) != hero)
        for field in FIELDS:
            row[field] += int(getattr(hero, field) is not None)
        row["ability_levels"] += int(bool(hero.ability_levels))
        row["movement"] += int(hero.movement is not None)
        enemy = views[player.team].player(player.player_id)
        if enemy is None:
            raise ValueError(
                f"Match {match.match_id} missing team view at tick {tick} in slot {player.player_id}"
            )
        expected = hero.dire_visibility if player.team == 2 else hero.radiant_visibility
        if enemy.visibility != expected:
            raise ValueError(
                f"Match {match.match_id} inconsistent visibility at tick {tick} in slot {player.player_id}"
            )
        row[enemy.visibility.value] += 1
        row["current"] += int(enemy.current is not None)
        row["last_seen"] += int(enemy.last_seen is not None)
        row["hidden_current"] += int(
            enemy.visibility.value != "visible" and enemy.current is not None
        )


def measure_heroes(
    match: gem.ParsedMatch, tables: dict[str, pa.Table], horn: int, end: int
) -> dict[str, dict[str, int]]:
    """Collect one evidence row per drafted hero in a complete standard match.

    Args:
        match: Parsed match with hero state and movement enabled.
        tables: Validated state tables for the same replay.
        horn: First replay tick to sample.
        end: Last replay tick to sample.

    Returns:
        Player aggregates, history row counts and sampled observations by NPC key.
    """
    _roster(match)
    counts = {}
    for p in match.players:
        counts[p.hero_name] = Counter(
            samples=len(p.times),
            upgrades=len(p.ability_upgrades_arr),
            casts=sum(p.ability_uses.values()),
            damage=p.hero_damage,
        )
    for name in HISTORIES:
        frequencies = tables["state_" + name]["player_id"].value_counts().to_pylist()
        totals = {x["values"]: x["counts"] for x in frequencies}
        for p in match.players:
            counts[p.hero_name][name] = totals.get(p.player_id, 0)
    for i in range(CHECKS):
        _sample(match, horn + (end - horn) * i // (CHECKS - 1), counts)
    return {hero: {key: row[key] for key in COUNTS} for hero, row in counts.items()}
