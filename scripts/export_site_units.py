"""Rebuild both Hero Lab figures from four local replays.

Reference: odota/parser Parse.java, examples/cookbook/unit_{contributions,pushes}.py.
Run with uv run python scripts/export_site_units.py.
"""

from __future__ import annotations

import json
import math
import sys
from pathlib import Path

import pandas as pd

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

import gem  # noqa: E402
from examples.cookbook.unit_contributions import GROUPS, SUMMONS, contribution_table  # noqa: E402
from examples.cookbook.unit_pushes import (  # noqa: E402
    CONFIG,
    building_name,
    owner_position,
    push_table,
)
from gem.catalog.heroes import hero_display  # noqa: E402
from gem.catalog.map import world_to_map_image  # noqa: E402

CASES = {
    "enigma": 9101299342,
    "terrorblade": 9098373280,
    "invoker": 9097868416,
    "chaos_knight": 9101190574,
}


def _point(position: tuple[float, float]) -> list[int]:
    return [round(v) for v in world_to_map_image(*position, width=1000, height=1000)]


def _target(name: str) -> str:
    if name.startswith("npc_dota_hero_"):
        return hero_display(name)
    label = name.removeprefix("npc_dota_").removeprefix("creep_")
    label = label.replace("goodguys", "Radiant").replace("badguys", "Dire")
    label = label.replace("range_rax", "ranged_barracks").replace("melee_rax", "melee_barracks")
    return label.replace("tower", "T").replace("_", " ").title()


def _summary(events: pd.DataFrame) -> list[list]:
    events = events.assign(minute=events.time_s // 60, fight=events.fight.fillna(0))
    keys = ["minute", "metric", "target", "fight", "source"]
    totals = events.groupby(keys).amount.sum().unstack(fill_value=0)
    rows = []
    for (minute, metric, target, fight), row in totals.iterrows():
        label = _target(target)
        real = int(row.get("Hero", 0))
        rows.append([int(minute), metric, label, int(fight), real, int(row.sum()) - real])
    return rows


def _markers(world: gem.GameState, hero: str, slot: int) -> list[list[int]]:
    # Identifier zero is the hero. Keep distinct lives separate even on recycled handles.
    position = owner_position(world, slot)
    markers = [[0, 0, *_point(position)]] if position else []
    group = GROUPS[hero]
    for unit in world.units:
        if not unit.position or unit.owner_player_id != slot:
            continue
        if group == "Illusions":
            if unit.kind != "illusion" or unit.unit_name != hero:
                continue
        elif unit.kind != "summon" or unit.unit_name not in SUMMONS[group]:
            continue
        markers.append([unit.handle, unit.life_start_tick, *_point(unit.position)])
    return markers


def _clip(match: gem.ParsedMatch, hits: pd.DataFrame, events: pd.DataFrame) -> dict:
    first, last = hits.iloc[0], hits.iloc[-1]
    clock = match.game_clock
    assert clock is not None
    name = building_name(first.target)
    building = match.at(tick=int(first.tick)).building(name)
    shared = name.endswith("_tower4")
    position = building.position if building and not shared else None
    if not shared and not position:
        raise ValueError(f"Missing building: {name}")
    # Keep exact hit ticks, with one second of context either side. Do not
    # interpolate across pauses or infer damage from changes in health.
    start = math.floor(first.time_s) - 1
    end = math.ceil(last.time_s) + 1
    ticks = {clock.tick_at(s) for s in range(start, end + 1)}
    ticks.update([int(first.tick) - 1, *hits.tick])
    frames = []
    for tick in sorted(t for t in ticks if t is not None and t <= match.game_end_tick):
        world = match.at(tick=tick)
        b = world.building(name) if not shared else None
        frames.append(
            {
                "t": round(clock.game_time_at(tick) - start, 3),
                "hp": b.health if b else None,
                "glyph": b.glyph_active if b else None,
                "backdoor": b.backdoor_active if b else None,
                "points": _markers(world, first.hero, int(first.player_id)),
            }
        )
    window = events[events.tick.between(first.tick, last.tick) & events.source.eq("Hero")]
    return {
        "target": _target(first.target),
        "building": _point(position) if position else None,
        "start": start,
        "clock": clock.format_tick(int(first.tick)),
        "frames": frames,
        "hits": [
            [
                round(h.time_s - start, 3),
                h.amount,
                math.ceil(h.distance) if pd.notna(h.distance) else h.category,
            ]
            for h in hits.itertuples()
        ],
        "owner": {k: int(v) for k, v in window.groupby("metric").amount.sum().items()},
        "before": None if pd.isna(first.hp_before) else int(first.hp_before),
        "after": None if pd.isna(last.hp_after) else int(last.hp_after),
    }


def main() -> None:
    """Export minute totals and historical push sequences for the four comparisons.

    Raises:
        ValueError: If a replay is incomplete, mismatched or lacks required state.
    """
    contributions, pushes = [], []
    for key, mid in CASES.items():
        hero = f"npc_dota_hero_{key}"
        match = gem.parse(ROOT / f"tests/fixtures/opendota/{mid}.dem", state=CONFIG)
        if match.match_id != mid or match.parse_error or match.truncated_at_tick is not None:
            raise ValueError(f"Incomplete or wrong match: {mid}")
        meta = {"match": mid, "hero": hero_display(hero), "group": GROUPS[hero]}
        events = contribution_table(match).query("hero == @hero")
        contributions.append({**meta, "rows": _summary(events)})
        hits = push_table(match).query("hero == @hero")
        clips = [
            _clip(match, part, events) for _, part in hits.groupby(["target", "push"], sort=False)
        ]
        pushes.append({**meta, "clips": clips})
    for name, data in [("unit-contributions", contributions), ("unit-pushes", pushes)]:
        path = ROOT / f"site/src/data/{name}.json"
        path.write_text(
            json.dumps(data, separators=(",", ":"), allow_nan=False) + "\n", encoding="utf-8"
        )


if __name__ == "__main__":
    main()
