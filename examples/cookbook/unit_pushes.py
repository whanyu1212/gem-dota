"""Where was the real hero when their units hit buildings?

Reference: pinned odota/parser Parse.java and gem.GameState.building.
Run with python examples/cookbook/unit_pushes.py replay.dem [more.dem ...]
"""

from __future__ import annotations

import math
import sys
from pathlib import Path

import pandas as pd

import gem

if not __package__:
    sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

from examples.cookbook.unit_contributions import contribution_table, replays  # noqa: E402

CONFIG = gem.StateConfig.from_layers("heroes", "buildings", "units", movement_hz=15)
GAP_S = 10
MAX_AGE_TICKS = 5


def building_name(target: str) -> str:
    """Translate a combat-log tower or barracks name to the map entity name."""
    if "_rax_" in target:
        side, kind, _, lane = target.removeprefix("npc_dota_").split("_")
        return f"{side.removesuffix('guys')}_rax_{kind}_{lane}"
    return target.removeprefix("npc_")


def owner_position(world: gem.GameState, player_id: int) -> tuple[float, float] | None:
    """Return a recent movement sample for a living owner, if available."""
    hero = world.player(player_id)
    if hero and hero.alive and hero.movement and hero.movement.sample_age_ticks <= MAX_AGE_TICKS:
        return hero.movement.position
    return None


def push_table(match: gem.ParsedMatch, distance: float = 1600) -> pd.DataFrame:
    """Group unit building hits into pushes and measure separation at each hit.

    Args:
        match: Replay parsed with CONFIG.
        distance: Strict lower bound in world units for a remote hit.

    Returns:
        One row per hit with a per-player push number, owner distance, observed
        protection and health, and a separate category for dead or unknown owners.
    """
    if not CONFIG.layers <= match.state_layers:
        raise ValueError("Parse with the heroes, units and buildings layers enabled")
    if not math.isfinite(distance) or distance < 0:
        raise ValueError("Distance must be finite and nonnegative")
    events = contribution_table(match)
    hits = events[events.metric.isin(["Towers", "Barracks"]) & events.source.ne("Hero")].copy()
    pushes: dict[tuple[int, str], tuple[float, int]] = {}
    readings = []
    for hit in hits.itertuples():
        key = (hit.player_id, hit.target)
        previous, number = pushes.get(key, (-math.inf, 0))
        if hit.time_s - previous > GAP_S + 1e-6:
            number += 1
        pushes[key] = (hit.time_s, number)
        now = match.at(tick=hit.tick)
        hero = now.player(hit.player_id)
        pos = owner_position(now, hit.player_id)
        name = building_name(hit.target)
        # The combat log shares a name between both tier-four towers.
        building = None if name.endswith("_tower4") else now.building(name)
        before = match.at(tick=hit.tick - 1).building(name) if building and hit.tick else None
        category = "unknown"
        separation = None
        if hero and not hero.alive:
            category = "dead"
        elif pos and building and building.position:
            separation = math.dist(pos, building.position)
            category = "remote" if separation > distance else "near"
        readings.append(
            (
                number,
                separation,
                category,
                before.health if before else None,
                building.health if building else None,
                building.glyph_active if building else None,
                building.backdoor_active if building else None,
            )
        )
    columns = ["push", "distance", "category", "hp_before", "hp_after", "glyph", "backdoor"]
    return hits.join(pd.DataFrame(readings, columns=columns, index=hits.index))


def main(paths: list[str]) -> None:
    """Print unit damage by building, sequence and separation category."""
    if not paths:
        raise SystemExit("Usage: python examples/cookbook/unit_pushes.py replay.dem [more.dem ...]")
    for match in replays(paths, CONFIG):
        hits = push_table(match)
        if hits.empty:
            print(f"{match.match_id}: no matching pushes")
            continue
        totals = hits.groupby(["match_id", "hero", "target", "push", "category"]).amount.sum()
        print(totals.unstack(fill_value=0).to_string())


if __name__ == "__main__":
    main(sys.argv[1:])
