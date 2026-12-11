"""Did each buyback save the fight or the base, or end in a dieback?

Joins four facts gem records: each player's buybacks (``player.buybacks``:
exact gold cost and reliable/unreliable split), the fights (``match.fights``),
subsequent hero deaths and combat (``match.combat_log``), and allied towers and
barracks lost afterward (``match.towers``, ``match.barracks``). All windows use
the pause-aware game clock (``match.game_clock``).

    python examples/cookbook/buybacks.py replay.dem [more.dem ...]
"""

from __future__ import annotations

import sys
from collections import defaultdict

import pandas as pd

import gem

WINDOW_S = 120  # seconds after a buyback to check allied buildings lost
DIEBACK_S = 120  # dying again within 2 minutes counts as a fast dieback
COOLDOWN_S = 480  # buyback cooldown (8 minutes): any death here has no buyback
TEAMS = {2: "radiant", 3: "dire"}
COLUMNS = [
    "match_id", "buyback", "time", "time_s", "team", "hero", "cost", "cost_exact",
    "reliable_gold", "unreliable_gold", "fight", "fight_winner", "reentered",
    "next_death_s", "dieback", "died_on_cd", "buildings_lost",
]  # fmt: skip


def _hero_death_ticks(match: gem.ParsedMatch) -> dict[str, list[int]]:
    """Sorted non-reincarnating death ticks per hero NPC name."""
    deaths: dict[str, list[int]] = defaultdict(list)
    for entry in match.combat_log:
        if (
            entry.log_type == "DEATH"
            and entry.target_is_hero
            and not entry.target_is_illusion
            and not entry.will_reincarnate
        ):
            deaths[entry.target_name].append(entry.tick)
    for ticks in deaths.values():
        ticks.sort()
    return deaths


def _reentered_fight(
    match: gem.ParsedMatch, hero: str, bb_tick: int, fight: gem.Fight | None
) -> bool:
    """Whether ``hero`` itself (not a summon or illusion) entered hero combat in ``fight``."""
    if fight is None:
        return False
    for entry in match.combat_log:
        if entry.tick <= bb_tick:
            continue
        if entry.tick > fight.end_tick:
            break
        if (
            entry.log_type not in ("DAMAGE", "HEAL", "DEATH")
            or not entry.target_is_hero
            or entry.target_is_illusion
        ):
            continue
        if (
            entry.attacker_name == hero
            and entry.attacker_is_hero
            and not entry.attacker_is_illusion
        ):
            return True
        if entry.target_name == hero:
            return True
    return False


def buyback_table(match: gem.ParsedMatch) -> pd.DataFrame:
    """Return one row per buyback: gold cost, fight context, dieback, and buildings lost.

    Args:
        match: A parsed match.

    Returns:
        A DataFrame with one row per buyback in chronological order.
    """
    clock = match.game_clock
    if clock is None:
        return pd.DataFrame(columns=COLUMNS)

    fights = sorted(match.fights, key=lambda f: f.start_tick)
    fight_numbers = {id(fight): idx for idx, fight in enumerate(fights, start=1)}
    deaths_by_hero = _hero_death_ticks(match)
    building_losses = [(tower.tick, tower.team) for tower in match.towers] + [
        (barracks.tick, barracks.team) for barracks in match.barracks
    ]

    events = sorted(
        ((bb.tick, player, bb) for player in match.players for bb in player.buybacks),
        key=lambda item: (item[0], item[1].player_id),
    )

    rows = []
    for number, (tick, player, bb) in enumerate(events, start=1):
        bb_s = clock.game_time_at(tick)
        if bb_s is None or player.team not in TEAMS:
            continue

        fight = gem.fight_at_tick(match, tick)
        later_deaths = [t for t in deaths_by_hero.get(player.hero_name, []) if t > tick]
        next_death_s: int | None = None
        if later_deaths:
            death_time = clock.game_time_at(later_deaths[0])
            if death_time is not None:
                next_death_s = round(death_time - bb_s)

        lost_count = sum(
            1
            for btick, bteam in building_losses
            if bteam == player.team
            and btick > tick
            and (btime := clock.game_time_at(btick)) is not None
            and btime - bb_s <= WINDOW_S
        )

        rows.append(
            {
                "match_id": match.match_id,
                "buyback": number,
                "time": clock.format_tick(tick),
                "time_s": bb_s,
                "team": TEAMS[player.team],
                "hero": player.hero_name.removeprefix("npc_dota_hero_"),
                "cost": bb.cost,
                "cost_exact": bb.cost_exact,
                "reliable_gold": bb.reliable_gold,
                "unreliable_gold": bb.unreliable_gold,
                "fight": fight_numbers.get(id(fight)) if fight is not None else None,
                "fight_winner": fight.winner if fight is not None else None,
                "reentered": _reentered_fight(match, player.hero_name, tick, fight),
                "next_death_s": next_death_s,
                "dieback": next_death_s is not None and next_death_s <= DIEBACK_S,
                "died_on_cd": next_death_s is not None and next_death_s <= COOLDOWN_S,
                "buildings_lost": lost_count,
            }
        )

    table = pd.DataFrame(rows, columns=COLUMNS)
    for column in ("reliable_gold", "unreliable_gold", "fight", "next_death_s"):
        table[column] = table[column].astype("Int64")
    return table


def buyback_summary(table: pd.DataFrame) -> dict[str, int]:
    """Summarize buyback volume, gold spent, fight outcomes, diebacks, and buildings lost."""
    in_fight = table[table["fight"].notna()]
    decided = in_fight[in_fight["fight_winner"].isin(TEAMS.values())]
    return {
        "buybacks": len(table),
        "total_gold": int(table["cost"].sum()),
        "median_cost": int(round(float(table["cost"].median()))) if len(table) else 0,
        "in_fight": len(in_fight),
        "reentered": int(table["reentered"].sum()),
        "decided_fights": len(decided),
        "won_fight": int((decided["fight_winner"] == decided["team"]).sum()),
        "diebacks": int(table["dieback"].sum()),
        "died_on_cd": int(table["died_on_cd"].sum()),
        "lost_building": int((table["buildings_lost"] > 0).sum()),
    }


def main(paths: list[str]) -> None:
    """Print each replay's buybacks, then the aggregate outcomes across all replays."""
    if not paths:
        raise SystemExit("Usage: python examples/cookbook/buybacks.py replay.dem [more.dem ...]")
    if len(paths) == 1:
        matches = [gem.parse(paths[0])]
    else:
        matches = [result.match for result in gem.parse_many(paths) if result.match is not None]
    tables = [table for table in map(buyback_table, matches) if not table.empty]
    if not tables:
        print("No buybacks in these replays.")
        return
    table = pd.concat(tables, ignore_index=True)
    shown = [
        "match_id", "buyback", "time", "team", "hero", "cost",
        "fight", "fight_winner", "reentered", "next_death_s", "dieback", "buildings_lost",
    ]  # fmt: skip
    print(table[shown].to_string(index=False))

    s = buyback_summary(table)
    print(
        f"\n{s['buybacks']} buybacks ({s['total_gold']:,} gold total, median {s['median_cost']:,}): "
        f"{s['reentered']} re-entered the same fight, buyer's team won {s['won_fight']} of "
        f"{s['decided_fights']} decided fights, {s['diebacks']} died back within {DIEBACK_S} s "
        f"({s['died_on_cd']} within the {COOLDOWN_S // 60}-minute cooldown), and "
        f"{s['lost_building']} still lost an allied building within {WINDOW_S} s."
    )


if __name__ == "__main__":
    main(sys.argv[1:])
