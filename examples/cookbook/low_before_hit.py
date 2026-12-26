"""Was the enemy visibly at or below 30% HP before a hit?

Supply the observing side, opposing player slot and damage tick independently.
The query reveals no attacker or target identities from the spectator log.
Reference: odota/parser Parse.java for the player slot convention.
"""

from __future__ import annotations

import argparse
from typing import Literal

import gem


def low_before_hit(
    match: gem.ParsedMatch, perspective: Literal["radiant", "dire"], player: int, hit_tick: int
) -> bool | None:
    """Classify the latest observed HP pair one tick before damage, if known."""
    if hit_tick <= 0:
        return None
    view = match.at(tick=hit_tick - 1, perspective=perspective, include_vitals=True)
    hero = view.player(player)
    if hero is None or hero.vitals is None:
        return None
    pct = hero.vitals.hp_pct
    return None if pct is None else pct <= 30


def main() -> None:
    """Print a verdict for one supplied target and damage tick."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("replay")
    parser.add_argument("perspective", choices=["radiant", "dire"])
    parser.add_argument("player", type=int, choices=range(10))
    parser.add_argument("hit_tick", type=int)
    args = parser.parse_args()
    config = gem.StateConfig.from_layers("heroes", capture_vitals=True)
    match = gem.parse(args.replay, state=config)
    result = low_before_hit(match, args.perspective, args.player, args.hit_tick)
    print({True: "At or below 30%", False: "Above 30%", None: "Unknown"}[result])


if __name__ == "__main__":
    main()
