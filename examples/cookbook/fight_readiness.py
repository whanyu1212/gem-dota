"""What resources did each team have at the opening tick of each fight?

Reference: gem.ParsedMatch.at and gem.Fight.start_tick (gem-core post_parse/fights.rs).
Run with python examples/cookbook/fight_readiness.py replay.dem [more.dem ...]
"""

from __future__ import annotations

import sys

import pandas as pd

import gem

COLUMNS = [
    "match_id", "fight", "start", "start_tick", "team", "player_id", "hero", "sample_tick",
    "alive", "hp", "max_hp", "mana", "max_mana", "inventory_tick", "main", "backpack",
    "unknown_slots", "bkb_s", "bkb_tick", "blink_s", "blink_tick",
]  # fmt: skip
BLINKS = {"item_blink", "item_overwhelming_blink", "item_swift_blink", "item_arcane_blink"}


def _equipment(hero: gem.HeroState) -> dict[str, object]:
    inventory = hero.inventory
    if inventory is None:
        return {}
    result: dict[str, object] = {
        "inventory_tick": inventory.observed_tick,
        "unknown_slots": inventory.unknown_slots,
    }
    timers = {(c.slot, c.handle): c for c in hero.cooldowns if c.kind == "item"}
    for area in ("main", "backpack"):
        result[area] = tuple(i.name for i in inventory.items if i.location == area)
    # Inventory items arrive in slot order. Use the first copy even if its timer is missing.
    main = [item for item in inventory.items if item.location == "main"]
    for key, names in (("bkb", {"item_black_king_bar"}), ("blink", BLINKS)):
        item = next((i for i in main if i.name in names), None)
        if item is None:
            continue
        timer = timers.get((item.slot, item.handle))
        if timer:
            result[key + "_s"] = timer.remaining_s
            result[key + "_tick"] = timer.observed_tick
    return result


def readiness_table(match: gem.ParsedMatch) -> pd.DataFrame:
    """Return one row per roster slot per fight, including players away from the fight.

    Args:
        match: Replay parsed with the heroes layer.

    Returns:
        Opening resources and main-slot item readings. Missing samples stay blank.
    """
    if "heroes" not in match.state_layers:
        raise ValueError("Parse with the heroes state layer enabled")
    rows = []
    for number, fight in enumerate(sorted(match.fights, key=lambda f: f.start_tick), 1):
        world = match.at(tick=fight.start_tick)
        for player in match.players:
            row: dict[str, object] = {
                "match_id": match.match_id,
                "fight": number,
                "start": world.game_time_str,
                "start_tick": world.tick,
                "player_id": player.player_id,
            }
            hero = world.player(player.player_id)
            if hero:
                row.update(
                    team={2: "radiant", 3: "dire"}.get(hero.team),
                    hero=hero.hero_name.removeprefix("npc_dota_hero_"),
                    sample_tick=hero.sample_tick,
                    alive=hero.alive,
                    hp=hero.hp,
                    max_hp=hero.max_hp,
                    mana=hero.mana,
                    max_mana=hero.max_mana,
                )
                row.update(_equipment(hero))
            rows.append(row)
    table = pd.DataFrame(rows, columns=COLUMNS)
    for field in ("sample_tick", "inventory_tick", "bkb_tick", "blink_tick"):
        table[field] = table[field].astype("Int64")
    return table


def main(paths: list[str]) -> None:
    """Print the fight readiness table and totals for one or more replays."""
    if not paths:
        raise SystemExit(
            "Usage: python examples/cookbook/fight_readiness.py replay.dem [more.dem ...]"
        )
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
    tables = [t for t in map(readiness_table, matches) if not t.empty]
    if not tables:
        print("No fights in these replays.")
        return
    table = pd.concat(tables, ignore_index=True)
    shown = [
        "match_id",
        "fight",
        "start",
        "team",
        "hero",
        "alive",
        "hp",
        "max_hp",
        "mana",
        "max_mana",
        "bkb_s",
        "blink_s",
    ]
    print(table[shown].to_string(index=False))
    print(f"{len(table)} roster rows, {table.sample_tick.count()} with hero samples.")


if __name__ == "__main__":
    main(sys.argv[1:])
