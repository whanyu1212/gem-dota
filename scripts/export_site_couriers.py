"""Export the first ten minutes of the top lane for the courier deaths recipe.

Reference: examples/cookbook/{courier_deaths,lanes}.py, gem.GameState and
odota/parser Parse.java (team counters and game clock, pinned in CLAUDE.md).
Run with uv run python scripts/export_site_couriers.py [8974053011.dem].
"""

from __future__ import annotations

import argparse
import json
import re
import shutil
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

import gem  # noqa: E402
from examples.cookbook import courier_deaths, lanes  # noqa: E402
from gem.catalog.items import item_display  # noqa: E402
from gem.constants import hero_display  # noqa: E402

MATCH = 8974053011
DATA = ROOT / "site/src/data/couriers.json"
FIGURES = ROOT / "site/public/figures"
RAZOR, WYVERN = 5, 9
DEATH, OBSERVED_ALIVE = 33916, 35716
Change = tuple[int, gem.CourierInventory, gem.HeroInventory]


def _courier(world: gem.GameState, owner: int) -> gem.CourierState:
    matches = [c for c in world.couriers if c.owner_player_id == owner]
    if len(matches) != 1:
        raise ValueError(f"No unique courier for slot {owner} at {world.tick}")
    return matches[0]


def _changes(match: gem.ParsedMatch, owner: int, start: int, end: int) -> tuple[int, list[Change]]:
    # Jump back to just before the most recent change on either side. This
    # captures even a one-packet move between the one-second chart samples.
    handle = _courier(match.at(tick=end), owner).handle
    if handle is None:
        raise ValueError(f"Missing courier handle for slot {owner}")
    changes = []
    tick = end
    while tick >= 0:
        world = match.at(tick=tick)
        hero = world.player(owner)
        if tick < start and not hero and not any(c.handle == handle for c in world.couriers):
            break
        courier = _courier(world, owner)
        cargo = courier.inventory
        inventory = hero.inventory if hero else None
        if courier.handle != handle or not cargo or not inventory:
            raise ValueError(f"Missing or mismatched inventory for slot {owner} at {tick}")
        if cargo.unknown_slots or inventory.unknown_slots:
            raise ValueError(f"Partial inventory for slot {owner} at {tick}")
        changed = max(cargo.observed_tick, inventory.observed_tick)
        changes.append((changed, cargo, inventory))
        tick = changed - 1

    return handle, changes[::-1]


def _transfer(previous: set[int], current: set[int], inventory: gem.HeroInventory) -> str:
    # A combination may consume the ingredients and produce a new handle.
    # Only a direct transfer of the very same item counts as a delivery.
    removed = previous - current
    destinations = {i.location for i in inventory.items if i.handle in removed}
    if destinations.intersection({"main", "backpack", "tp"}):
        return "delivery"
    if "stash" in destinations:
        return "stash"
    return "load" if current else "clear"


def _traces(changes: list[Change], clock: gem.GameClock) -> dict[int, list[dict]]:
    tracked = {i.handle for _, cargo, _ in changes for i in cargo.items}
    traces: dict[int, list[dict]] = {h: [] for h in sorted(tracked)}
    for tick, cargo, inventory in changes:
        locations: dict[int, tuple[str, int]] = {
            i.handle: (i.location, i.slot) for i in inventory.items
        }
        for item in cargo.items:
            if item.handle in locations:
                raise ValueError(f"Ambiguous item {item.handle} at {tick}")
            locations[item.handle] = ("courier", item.slot)
        for handle, steps in traces.items():
            location, slot = locations.get(handle, ("unknown", None))
            if not steps and slot is None:
                continue
            if steps and (steps[-1]["location"], steps[-1]["slot"]) == (location, slot):
                continue
            steps.append(
                {"tick": tick, "time": clock.format_tick(tick), "location": location, "slot": slot}
            )
    return traces


def _history(
    match: gem.ParsedMatch, owner: int, start: int, end: int, clock: gem.GameClock
) -> dict:
    handle, changes = _changes(match, owner, start, end)
    inventories = {}
    events = []
    previous: set[int] = set()
    for tick, cargo, inventory in changes:
        if tick != cargo.observed_tick:
            continue
        inventories[tick] = [_item(item) for item in cargo.items]
        current = {item.handle for item in cargo.items}
        if tick >= start:
            events.append({"tick": tick, "kind": _transfer(previous, current, inventory)})
        previous = current
    return {
        "owner": owner,
        "handle": handle,
        "inventories": inventories,
        "events": events,
        "traces": _traces(changes, clock),
    }


def _item(item: gem.CourierItem) -> dict:
    key = (item.name or "").removeprefix("item_")
    if not re.fullmatch(r"[a-z0-9_]+", key):
        raise ValueError(f"Invalid or unresolved courier item {item.handle}")
    return {
        "key": key,
        "slot": item.slot,
        "handle": item.handle,
        "charges": item.charges,
        "secondary": item.secondary_charges,
    }


def _state(world: gem.GameState, data: dict) -> dict:
    owner = data["owner"]
    hero = world.player(owner)
    courier = _courier(world, owner)
    if not hero or not hero.position or courier.handle != data["handle"] or courier.alive is None:
        raise ValueError(f"Incomplete state for slot {owner} at {world.tick}")
    if not courier.inventory or courier.inventory.observed_tick not in data["inventories"]:
        raise ValueError(f"Missing cargo for slot {owner} at {world.tick}")
    return {
        "location": lanes.lane_at(*hero.position),
        "alive": courier.alive,
        "sample": courier.sample_tick,
        "inventory": courier.inventory.observed_tick,
    }


def _totals(world: gem.GameState, team: list[int]) -> list[int]:
    heroes = [h for h in world.heroes if h.player_id in team]
    if len(heroes) != len(team):
        raise ValueError(f"Missing top lane sample at {world.tick}")
    return [
        sum(h.net_worth for h in heroes),
        sum(h.total_earned_xp for h in heroes),
        sum(h.last_hits for h in heroes),
        sum(h.denies for h in heroes),
    ]


def _kills(match: gem.ParsedMatch, start: int, end: int) -> list[dict]:
    # Keep the recipe's victim-position rule, retaining exact combat-log ticks.
    heroes = {p.hero_name: p for p in match.players}
    kills = []
    for entry in match.combat_log:
        if (
            entry.log_type == "DEATH"
            and start <= entry.tick <= end
            and not entry.target_is_illusion
            and entry.target_name in heroes
            and (entry.damage_source_name or entry.attacker_name) == "npc_dota_hero_razor"
        ):
            spot = gem.position_at_tick(heroes[entry.target_name], entry.tick)
            if spot and lanes.lane_at(*spot) == "top":
                kills.append({"tick": entry.tick, "victim": hero_display(entry.target_name)})

    return kills


def _add_deaths(match: gem.ParsedMatch, start: int, end: int, couriers: list[dict]) -> None:
    deaths = courier_deaths.courier_death_table(match).drop_duplicates("death")
    for death in deaths.itertuples():
        if not start <= death.death_tick <= end:
            continue
        if death.cargo not in ("empty", "loaded"):
            raise ValueError(f"Unresolved courier death at {death.death_tick}")
        for courier in couriers:
            if death.handle == courier["handle"]:
                courier["events"].append(
                    {
                        "tick": death.death_tick,
                        "kind": "death",
                        "killer": hero_display(death.killer),
                    }
                )


def _lanes(match: gem.ParsedMatch) -> tuple[list[int], list[int], list[list[int]]]:
    home = lanes.hero_lanes(match)
    top = set(home.loc[home.lane == "top", "hero"])
    dire = [p.player_id for p in match.players if p.team == 3 and p.hero_name in top]
    radiant = [p.player_id for p in match.players if p.team == 2 and p.hero_name in top]
    if dire != [RAZOR, WYVERN] or radiant != [1, 3]:
        raise ValueError("Unexpected top lane heroes")
    visits = [
        [int(e.time_s), int(e.end_s)]
        for e in lanes.lane_events(match, home).itertuples()
        if e.kind == "visit" and e.lane == "mid" and e.hero == "npc_dota_hero_winter_wyvern"
    ]
    return dire, radiant, visits


def _samples(clock: gem.GameClock) -> dict[int, int]:
    # Use exact second labels for the regular samples. The first tick that
    # reaches a second can be a fraction of a tick beyond it.
    seconds = {}
    for second in range(lanes.COMPARE_S + 1):
        sample = clock.tick_at(second)
        if sample is None:
            raise ValueError(f"No tick for second {second}")
        seconds[sample] = second
    return seconds


def _timeline(match: gem.ParsedMatch) -> dict:
    clock = match.game_clock
    if match.match_id != MATCH or not clock:
        raise ValueError(f"Expected match {MATCH} with a game clock")
    seconds = _samples(clock)
    start, end = min(seconds), max(seconds)
    dire, radiant, visits = _lanes(match)
    kills = _kills(match, start, end)
    couriers = [_history(match, owner, start, end, clock) for owner in dire]
    _add_deaths(match, start, end, couriers)
    ticks: set[int] = {*seconds, DEATH, OBSERVED_ALIVE, *(k["tick"] for k in kills)}
    for courier in couriers:
        courier["events"].sort(key=lambda e: e["tick"])
        ticks.update(e["tick"] for e in courier["events"])
        for steps in courier["traces"].values():
            ticks.update(s["tick"] for s in steps if s["tick"] >= start)
    frames = []
    for tick in sorted(ticks):
        world = match.at(tick=tick)
        if world.game_time_s is None:
            raise ValueError(f"No game time at {tick}")
        frames.append(
            {
                "tick": tick,
                "time": world.game_time_str,
                "s": seconds.get(tick, round(world.game_time_s, 3)),
                "dire": _totals(world, dire),
                "radiant": _totals(world, radiant),
                "states": [_state(world, c) for c in couriers],
            }
        )
    keys = {i["key"] for c in couriers for items in c["inventories"].values() for i in items}
    return {
        "match": MATCH,
        "items": {key: _art(key) for key in sorted(keys)},
        "frames": frames,
        "couriers": couriers,
        "kills": kills,
        "visits": visits,
    }


def _art(key: str) -> dict:
    icon = Path("readiness/items") / f"{key}.png"
    if not (FIGURES / icon).is_file():
        icon = Path("couriers/items") / f"{key}.png"
    return {
        "name": "Ward Dispenser" if key == "ward_dispenser" else item_display(key),
        "icon": icon.as_posix(),
    }


def main(argv: list[str] | None = None) -> None:
    """Regenerate the recipe's timeline and copy any missing item icons."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "replay", nargs="?", type=Path, default=ROOT / f"tests/fixtures/opendota/{MATCH}.dem"
    )
    parser.add_argument("--item-icons", type=Path, default=ROOT / "src/gem/data/item_icons")
    args = parser.parse_args(argv)
    match = gem.parse(args.replay, state=gem.StateConfig.from_layers("heroes", "couriers"))
    data = _timeline(match)
    for item in data["items"].values():
        icon = Path(item["icon"])
        if icon.parts[0] == "couriers":
            (FIGURES / icon).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(args.item_icons / icon.name, FIGURES / icon)
    DATA.write_text(json.dumps(data, separators=(",", ":"), allow_nan=False) + "\n")


if __name__ == "__main__":
    main()
