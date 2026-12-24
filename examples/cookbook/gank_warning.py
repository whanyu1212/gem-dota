"""Did they see the gank coming?

Measure team visibility of attackers' canonical heroes before the first logged
hit. A death window can include unrelated fights or damage over time. The log
names heroes, so even a unique roster match cannot distinguish a clone from
the canonical hero. Neither a gank nor anyone's attention is established.

Reference: odota/parser Parse.java (combat-log names and flags, pinned in CLAUDE.md).
Run with python examples/cookbook/gank_warning.py replay.dem [more.dem ...]
"""

from __future__ import annotations

import sys
from bisect import bisect_left
from collections import Counter, defaultdict

import pandas as pd

import gem
from gem.state.game_clock import TICKS_PER_SECOND

WINDOW_TICKS = 15 * TICKS_PER_SECOND
SIGHTING_DTYPES = {
    "last_seen_x": "Float64",
    "last_seen_y": "Float64",
    "observed_tick": "Int64",
    "age_ticks": "Int64",
    "age_seconds": "Float64",
    "hidden_since_tick": "Int64",
    "hidden_seconds": "Float64",
}
COLUMNS = [
    "match_id", "death_tick", "victim_id", "attacker_id", "observing_team", "start_tick",
    "first_damage_tick", "visible_ticks", "hidden_ticks", "unknown_ticks", "state_before_hit",
    *SIGHTING_DTYPES,
]  # fmt: skip


def _sighting_fields(sighting: gem.HeroSighting | None) -> tuple[float | int | None, ...]:
    if sighting is None:
        return (None,) * len(SIGHTING_DTYPES)
    return (
        *sighting.position,
        sighting.observed_tick,
        sighting.age_ticks,
        sighting.age_seconds,
        sighting.hidden_since_tick,
        sighting.hidden_seconds,
    )


def _combat(
    match: gem.ParsedMatch,
) -> tuple[dict[tuple[int, int], bool], dict[int, list[tuple[int, int]]]]:
    names = Counter(p.hero_name for p in match.players if p.hero_name)
    roster = {
        p.hero_name: p
        for p in match.players
        if names[p.hero_name] == 1 and p.team in (2, 3) and 0 <= p.player_id < 10
    }
    reincarnates: dict[tuple[int, int], bool] = {}
    hits: dict[int, list[tuple[int, int]]] = defaultdict(list)
    for event in match.combat_log:
        if not event.target_is_hero or event.target_is_illusion:
            continue
        victim = roster.get(event.target_name)
        if victim is None or event.target_team not in (None, victim.team):
            continue
        if event.log_type == "DEATH":
            # Clones can die together, with reincarnation flagged on just one entry.
            key = event.tick, victim.player_id
            reincarnates[key] = event.will_reincarnate or reincarnates.get(key, False)
        elif event.log_type == "DAMAGE" and event.value > 0:
            # Use the named attacker, never an owner credited for a summon's damage.
            attacker = roster.get(event.attacker_name)
            if (
                attacker is not None
                and event.attacker_is_hero
                and not event.attacker_is_illusion
                and attacker.team != victim.team
                and event.attacker_team in (None, attacker.team)
            ):
                hits[victim.player_id].append((event.tick, attacker.player_id))
    return reincarnates, hits


def gank_warning(match: gem.ParsedMatch) -> pd.DataFrame:
    """Measure what the victim's team could see before enemy hero damage.

    Args:
        match: A parsed replay. Enable hero movement for last-seen positions.

    Returns:
        One row per distinct enemy hero damaging the victim in the last 15
        game seconds through a non-reincarnating death of any cause. Clip the
        start to replay tick zero and after the previous death or reincarnation
        trigger. Count unpaused ticks strictly before the first qualifying hit
        by any attacker. Query state and observation age at the preceding
        replay tick only if game time elapsed. A sighting may predate the
        window. Missing visibility is unknown and missing sightings are blank.
        A missing clock or no qualifying hits yields an empty table.
    """
    clock = match.game_clock
    if clock is None:
        return pd.DataFrame(columns=COLUMNS).astype(SIGHTING_DTYPES)

    def active(tick: int) -> int:
        return tick - clock.paused_ticks_before(tick)

    deaths, hits = _combat(match)
    teams = {p.player_id: p.team for p in match.players}
    visibility = {team: gem.HeroVisibilityIndex(match, observing_team=team) for team in (2, 3)}
    previous: dict[int, int] = {}
    rows = []
    for (death, victim), reincarnates in sorted(deaths.items()):
        earliest = previous.get(victim, -1) + 1
        previous[victim] = death
        if reincarnates:
            continue
        # Find the earliest replay tick at the cutoff, even if it falls on a pause.
        start = bisect_left(range(death), active(death) - WINDOW_TICKS, lo=earliest, key=active)
        damage = [(tick, pid) for tick, pid in hits[victim] if start <= tick <= death]
        if not damage:
            continue
        first = min(tick for tick, _ in damage)
        index = visibility[teams[victim]]
        for attacker in sorted({pid for _, pid in damage}):
            ticks: Counter[gem.VisibilityState] = Counter()
            before = None
            sighting = None
            if active(start) < active(first):
                for span in index.intervals(player_id=attacker, start_tick=start, end_tick=first):
                    ticks[span.state] += active(span.end_tick) - active(span.start_tick)
                before = index.at(player_id=attacker, tick=first - 1).value
                sighting = index.last_seen(player_id=attacker, tick=first - 1)
            rows.append(
                (
                    match.match_id,
                    death,
                    victim,
                    attacker,
                    teams[victim],
                    start,
                    first,
                    ticks[gem.VisibilityState.VISIBLE],
                    ticks[gem.VisibilityState.HIDDEN],
                    ticks[gem.VisibilityState.UNKNOWN],
                    before,
                    *_sighting_fields(sighting),
                )
            )
    return pd.DataFrame(rows, columns=COLUMNS).astype(SIGHTING_DTYPES)


def main(paths: list[str]) -> None:
    """Print the pre-hit visibility table for each supplied replay path."""
    if not paths:
        raise SystemExit(
            "Usage: python examples/cookbook/gank_warning.py replay.dem [more.dem ...]"
        )
    config = gem.StateConfig.from_layers("heroes", movement_hz=30)
    for path in paths:
        table = gank_warning(gem.parse(path, state=config))
        print(table.to_string(index=False) if not table.empty else "No qualifying death windows.")


if __name__ == "__main__":
    main(sys.argv[1:])
