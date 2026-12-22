"""What was each courier carrying when it died?

Reference: gem.CourierState and gem.ParsedMatch.courier_deaths. The combat log
names the killer but gives no courier handle. Require a unique transition.
Run with python examples/cookbook/courier_deaths.py replay.dem [more.dem ...]
"""

from __future__ import annotations

import sys
from collections import Counter

import pandas as pd

import gem

COLUMNS = [
    "match_id", "death", "death_tick", "time", "killer", "handle", "owner_player_id",
    "cargo", "inventory_tick", "unknown_slots", "slot", "item_handle", "item", "charges",
    "secondary_charges",
]  # fmt: skip


def _dying_courier(match: gem.ParsedMatch, tick: int) -> gem.CourierState | None:
    if tick == 0:
        return None
    live = {c.handle for c in match.at(tick=tick - 1).couriers if c.alive and c.handle is not None}
    deaths = [
        c
        for c in match.at(tick=tick).couriers
        if c.handle in live and c.alive is False and c.status_tick == tick
    ]
    return deaths[0] if len(deaths) == 1 else None


def courier_death_table(match: gem.ParsedMatch) -> pd.DataFrame:
    """Join each courier death to its packet-end cargo using the full courier handle.

    Args:
        match: Replay parsed with the couriers layer.

    Returns:
        One row per occupied slot, with one placeholder row for deaths without
        observed items. Unknown slots can coexist with observed cargo.
    """
    if "couriers" not in match.state_layers:
        raise ValueError("Parse with the couriers state layer enabled")
    counts = Counter(d.tick for d in match.courier_deaths)
    rows = []
    for number, death in enumerate(sorted(match.courier_deaths, key=lambda d: d.tick), 1):
        tick = death.tick
        courier = _dying_courier(match, tick) if counts[tick] == 1 else None
        row: dict[str, object] = {
            "match_id": match.match_id,
            "death": number,
            "death_tick": tick,
            "time": match.game_clock.format_tick(tick) if match.game_clock else None,
            "killer": death.killer_source or death.killer,
            "handle": courier.handle if courier else None,
            "owner_player_id": courier.owner_player_id if courier else None,
        }
        if courier is None or courier.inventory is None:
            rows.append({**row, "cargo": "unresolved" if courier is None else "unknown"})
            continue
        inventory = courier.inventory
        row.update(inventory_tick=inventory.observed_tick, unknown_slots=inventory.unknown_slots)
        if not inventory.items:
            rows.append({**row, "cargo": "unknown" if inventory.unknown_slots else "empty"})
        for item in inventory.items:
            rows.append(
                {
                    **row,
                    "cargo": "partial" if inventory.unknown_slots else "loaded",
                    "slot": item.slot,
                    "item_handle": item.handle,
                    "item": item.name,
                    "charges": item.charges,
                    "secondary_charges": item.secondary_charges,
                }
            )
    table = pd.DataFrame(rows, columns=COLUMNS)
    for field in (
        "handle",
        "owner_player_id",
        "inventory_tick",
        "slot",
        "item_handle",
        "charges",
        "secondary_charges",
    ):
        table[field] = table[field].astype("Int64")
    return table


def main(paths: list[str]) -> None:
    """Print the courier deaths table and totals for one or more replays."""
    if not paths:
        raise SystemExit(
            "Usage: python examples/cookbook/courier_deaths.py replay.dem [more.dem ...]"
        )
    config = gem.StateConfig.from_layers("couriers")
    if len(paths) == 1:
        matches = [gem.parse(paths[0], state=config)]
    else:
        matches = []
        for result in gem.parse_many(paths, state=config):
            if result.match is None:
                print(f"{result.path}: {result.error}", file=sys.stderr)
            else:
                matches.append(result.match)
    tables = [t for t in map(courier_death_table, matches) if not t.empty]
    if not tables:
        print("No courier deaths in these replays.")
        return
    table = pd.concat(tables, ignore_index=True)
    shown = [
        "match_id",
        "death",
        "time",
        "killer",
        "handle",
        "owner_player_id",
        "cargo",
        "slot",
        "item",
        "charges",
        "secondary_charges",
    ]
    print(table[shown].to_string(index=False))
    print(f"{table.item_handle.count()} occupied slots observed across courier deaths.")


if __name__ == "__main__":
    main(sys.argv[1:])
