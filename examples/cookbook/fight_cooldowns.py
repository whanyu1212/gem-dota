"""Which selected spells were on cooldown when a fight window opened?

Reference: gem.HeroState.cooldowns and gem.Fight (gem-core post_parse/fights.rs).
Run with python examples/cookbook/fight_cooldowns.py replay.dem [more.dem ...]
"""

from __future__ import annotations

import sys
from collections.abc import Set

import pandas as pd

import gem

SPELLS = frozenset(
    {
        "enigma_black_hole",
        "tidehunter_ravage",
        "faceless_void_chronosphere",
        "magnataur_reverse_polarity",
        "earthshaker_echo_slam",
        "winter_wyvern_winters_curse",
        "silencer_global_silence",
        "doom_bringer_doom",
        "dark_seer_wall_of_replica",
        "razor_eye_of_the_storm",
        "dark_willow_terrorize",
    }
)
COLUMNS = [
    "match_id", "fight", "start", "start_tick", "team", "player_id", "hero", "ability",
    "slot", "handle", "remaining_s", "length_s", "observed_tick", "age_ticks", "fight_winner",
]  # fmt: skip


def cooldown_table(match: gem.ParsedMatch, *, abilities: Set[str] = SPELLS) -> pd.DataFrame:
    """Return the observed spell timers at each fight opening, including zero readings.

    Args:
        match: Replay parsed with the heroes layer.
        abilities: Ability keys to follow. A missing observation produces no row.

    Returns:
        One row per matching ability slot and fight. The winner is retrospective.
    """
    if "heroes" not in match.state_layers:
        raise ValueError("Parse with the heroes state layer enabled")
    rows = []
    for number, fight in enumerate(sorted(match.fights, key=lambda f: f.start_tick), 1):
        world = match.at(tick=fight.start_tick)
        for hero in world.heroes:
            for timer in hero.cooldowns:
                if timer.kind != "ability" or timer.name not in abilities:
                    continue
                rows.append(
                    {
                        "match_id": match.match_id,
                        "fight": number,
                        "start": world.game_time_str,
                        "start_tick": world.tick,
                        "team": {2: "radiant", 3: "dire"}.get(hero.team),
                        "player_id": hero.player_id,
                        "hero": hero.hero_name.removeprefix("npc_dota_hero_"),
                        "ability": timer.name,
                        "slot": timer.slot,
                        "handle": timer.handle,
                        "remaining_s": timer.remaining_s,
                        "length_s": timer.length_s,
                        "observed_tick": timer.observed_tick,
                        "age_ticks": timer.age_ticks,
                        "fight_winner": fight.winner,
                    }
                )
    return pd.DataFrame(rows, columns=COLUMNS).astype(
        {"remaining_s": "Float64", "length_s": "Float64"}
    )


def main(paths: list[str]) -> None:
    """Print the fight cooldowns table and totals for one or more replays."""
    if not paths:
        raise SystemExit(
            "Usage: python examples/cookbook/fight_cooldowns.py replay.dem [more.dem ...]"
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
    tables = [t for t in map(cooldown_table, matches) if not t.empty]
    if not tables:
        print("No matching spell observations in these replays.")
        return
    table = pd.concat(tables, ignore_index=True)
    shown = [
        "match_id",
        "fight",
        "start",
        "hero",
        "ability",
        "remaining_s",
        "observed_tick",
        "fight_winner",
    ]
    print(table[shown].to_string(index=False))
    print(
        f"{table.remaining_s.gt(0).sum()} positive timers out of {table.remaining_s.count()} known readings."
    )


if __name__ == "__main__":
    main(sys.argv[1:])
