"""How much did a hero do through summons and illusions?

Reference: pinned odota/parser Parse.java (sourcename, attackername and illusion flags).
Run with python examples/cookbook/unit_contributions.py replay.dem [more.dem ...]
"""

from __future__ import annotations

import re
import sys
from collections import Counter
from collections.abc import Iterator

import pandas as pd

import gem
from gem.catalog.units import is_ancient, is_lane_creep, is_neutral
from gem.combat.log import CombatLogEntry

# Scope each comparison explicitly. A hero credit alone does not identify the attacker.
GROUPS = {
    "npc_dota_hero_enigma": "Eidolons",
    "npc_dota_hero_terrorblade": "Illusions",
    "npc_dota_hero_invoker": "Forged Spirits",
    "npc_dota_hero_chaos_knight": "Illusions",
}
SUMMONS = {
    "Eidolons": {f"npc_dota_{tier}eidolon" for tier in ("", "lesser_", "greater_", "dire_")},
    "Forged Spirits": {"npc_dota_invoker_forged_spirit"},
}
COLUMNS = [
    "match_id", "player_id", "hero", "source", "tick", "time_s", "fight", "metric", "target", "amount",
]  # fmt: skip


def _source(e: CombatLogEntry, hero: str) -> str | None:
    group = GROUPS[hero]
    if e.attacker_name == hero and e.attacker_is_illusion_present:
        if not e.attacker_is_illusion:
            return "Hero"
        if group == "Illusions":
            return group
    if e.attacker_name in SUMMONS.get(group, ()) and not e.attacker_is_illusion:
        return group
    return None


def _metric(e: CombatLogEntry, team: int) -> str | None:
    death = e.log_type == "DEATH"
    target = e.target_name
    if death and (is_lane_creep(target) or target.endswith("_siege")):
        if e.target_team == team:
            return "Denies"
        if e.target_team == 5 - team:
            return "Lane"
    if death and is_neutral(target) and e.target_team == 4:
        return "Ancients" if is_ancient(target) else "Other neutrals"
    if e.target_team != 5 - team:
        return None
    if e.target_is_hero and e.target_is_illusion_present and not e.target_is_illusion:
        return None if death and e.will_reincarnate else ("Kills" if death else "Hero damage")
    if not death:
        side = "badguys" if team == 2 else "goodguys"
        if re.fullmatch(rf"npc_dota_{side}_tower(?:[123]_(?:top|mid|bot)|4)", target):
            return "Towers"
        if re.fullmatch(rf"npc_dota_{side}_(?:melee|range)_rax_(?:top|mid|bot)", target):
            return "Barracks"
    return None


def contribution_table(match: gem.ParsedMatch) -> pd.DataFrame:
    """Separate real heroes and the selected unit groups, one row per combat event.

    Args:
        match: Parsed replay with a game clock and team-attributed combat log.

    Returns:
        Counts or positive damage by source, tick, fight and target. Fight numbers
        start at one. Outside fights the number is missing.

    Raises:
        ValueError: If the clock or game start is unavailable.
    """
    clock = match.game_clock
    if clock is None:
        raise ValueError("A game clock is required")
    names = Counter(p.hero_name for p in match.players)
    players = {
        p.hero_name: p
        for p in match.players
        if p.hero_name in GROUPS and names[p.hero_name] == 1 and p.team in (2, 3)
    }
    fights = {f.start_tick: i for i, f in enumerate(match.fights, 1)}
    rows = []
    for e in match.combat_log:
        if e.log_type != "DEATH" and not (e.log_type == "DAMAGE" and e.value > 0):
            continue
        player = players.get(e.damage_source_name)
        if player is None or e.attacker_team != player.team:
            continue
        source = _source(e, player.hero_name)
        metric = _metric(e, player.team)
        if not source or not metric:
            continue
        seconds = clock.game_time_at(e.tick)
        if seconds is None:
            raise ValueError("Missing game start")
        fight = gem.fight_at_tick(match, e.tick)
        rows.append(
            (
                match.match_id,
                player.player_id,
                player.hero_name,
                source,
                e.tick,
                seconds,
                fights[fight.start_tick] if fight else None,
                metric,
                e.target_name,
                1 if e.log_type == "DEATH" else e.value,
            )
        )
    return (
        pd.DataFrame(rows, columns=COLUMNS)
        .astype({"fight": "Int64"})
        .sort_values("tick", kind="stable")
    )


def replays(paths: list[str], state: gem.StateConfig | bool = False) -> Iterator[gem.ParsedMatch]:
    """Parse one replay or a batch, reporting batch failures on stderr.

    Args:
        paths: One or more replay paths.
        state: Historical layers to collect, or False to disable them.

    Yields:
        Successfully parsed matches in completion order.
    """
    if len(paths) == 1:
        yield gem.parse(paths[0], state=state)
    else:
        for result in gem.parse_many(paths, state=state):
            if result.match is None:
                print(f"{result.path}: {result.error}", file=sys.stderr)
            else:
                yield result.match


def main(paths: list[str]) -> None:
    """Print contributions by match, hero and source.

    Args:
        paths: Replay paths supplied on the command line.

    Raises:
        SystemExit: If no paths were supplied.
    """
    if not paths:
        raise SystemExit(
            "Usage: python examples/cookbook/unit_contributions.py replay.dem [more.dem ...]"
        )
    for match in replays(paths):
        table = contribution_table(match)
        if table.empty:
            print(f"{match.match_id}: no matching contributions")
            continue
        totals = table.groupby(["match_id", "hero", "source", "metric"]).amount.sum()
        print(totals.unstack(fill_value=0).to_string())


if __name__ == "__main__":
    main(sys.argv[1:])
