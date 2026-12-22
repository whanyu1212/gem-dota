"""Who had a main-slot Black King Bar showing zero cooldown just before death?

Reference: odota/parser Parse.java (combat-log fields, pinned in CLAUDE.md) and
gem.HeroState. A reading of zero alone cannot establish whether activation was possible.
Run with python examples/cookbook/bkb_deaths.py replay.dem [more.dem ...]
"""

from __future__ import annotations

import sys
from bisect import bisect_left
from collections import Counter, defaultdict

import pandas as pd

import gem

BKB = "item_black_king_bar"
COLUMNS = [
    "match_id", "death_tick", "time", "hero", "query_tick", "inventory_tick", "location",
    "slot", "handle", "remaining_s", "observed_tick", "last_use_tick", "last_use",
]  # fmt: skip


def _bars(hero: gem.HeroState | None) -> list[dict[str, object]]:
    if hero is None or hero.inventory is None:
        return [{"location": "unknown"}]
    inventory = hero.inventory
    timers = {(c.slot, c.handle): c for c in hero.cooldowns if c.kind == "item"}
    rows: list[dict[str, object]] = []
    for item in inventory.items:
        if item.name != BKB:
            continue
        timer = timers.get((item.slot, item.handle))
        rows.append(
            {
                "inventory_tick": inventory.observed_tick,
                "location": item.location,
                "slot": item.slot,
                "handle": item.handle,
                "remaining_s": timer.remaining_s if timer else None,
                "observed_tick": timer.observed_tick if timer else None,
            }
        )
    if rows:
        return rows
    missing = inventory.unknown_slots or any(i.name is None for i in inventory.items)
    return [
        {"inventory_tick": inventory.observed_tick, "location": "unknown" if missing else "absent"}
    ]


def bkb_death_table(match: gem.ParsedMatch) -> pd.DataFrame:
    """Inspect the tick strictly before each non-reincarnating roster hero death.

    Args:
        match: Replay parsed with the heroes layer.

    Returns:
        One row per BKB, or a single absent or unknown row for that death.
        The last use belongs to the hero and can refer to another copy.
    """
    if "heroes" not in match.state_layers:
        raise ValueError("Parse with the heroes state layer enabled")
    roster = Counter(p.hero_name for p in match.players if p.hero_name)
    uses: dict[str, list[int]] = defaultdict(list)
    deaths = set()
    reincarnations = set()
    for event in match.combat_log:
        if (
            event.log_type == "ITEM"
            and event.inflictor_name == BKB
            and event.attacker_is_hero
            and not event.attacker_is_illusion
        ):
            uses[event.attacker_name].append(event.tick)
        if (
            event.log_type == "DEATH"
            and event.target_is_hero
            and not event.target_is_illusion
            and roster[event.target_name] == 1
        ):
            # Meepo clones can die together. Only one entry may flag reincarnation.
            key = (event.tick, event.target_name)
            deaths.add(key)
            if event.will_reincarnate:
                reincarnations.add(key)
    for ticks in uses.values():
        ticks.sort()

    clock = match.game_clock
    rows = []
    for tick, name in sorted(deaths - reincarnations):
        previous = bisect_left(uses[name], tick)
        last = uses[name][previous - 1] if previous else None
        query = tick - 1 if tick > 0 else None
        hero = match.at(tick=query).hero(name) if query is not None else None
        for bar in _bars(hero):
            rows.append(
                {
                    "match_id": match.match_id,
                    "death_tick": tick,
                    "time": clock.format_tick(tick) if clock else None,
                    "hero": name.removeprefix("npc_dota_hero_"),
                    "query_tick": query,
                    "last_use_tick": last,
                    "last_use": clock.format_tick(last) if clock and last is not None else None,
                    **bar,
                }
            )
    table = pd.DataFrame(rows, columns=COLUMNS)
    for field in (
        "query_tick",
        "inventory_tick",
        "slot",
        "handle",
        "observed_tick",
        "last_use_tick",
    ):
        table[field] = table[field].astype("Int64")
    table["remaining_s"] = table["remaining_s"].astype("Float64")
    return table


def main(paths: list[str]) -> None:
    """Print BKB observations before hero deaths across one or more replays."""
    if not paths:
        raise SystemExit("Usage: python examples/cookbook/bkb_deaths.py replay.dem [more.dem ...]")
    config = gem.StateConfig.from_layers("heroes")
    if len(paths) == 1:
        matches = [gem.parse(paths[0], state=config)]
    else:
        matches = []
        for result in gem.parse_many(paths, state=config):
            if result.match is None:
                print(f"{result.path}: {result.error}", file=sys.stderr)
            else:
                matches.append(result.match)
    tables = [t for t in map(bkb_death_table, matches) if not t.empty]
    if not tables:
        print("No roster hero deaths in these replays.")
        return
    table = pd.concat(tables, ignore_index=True)
    shown = ["match_id", "time", "hero", "location", "remaining_s", "last_use"]
    print(table[shown].to_string(index=False))
    zero = (table.location == "main") & (table.remaining_s == 0)
    print(f"Main-slot BKB readings with zero cooldown before death: {zero.sum()}")


if __name__ == "__main__":
    main(sys.argv[1:])
