"""Export the three Fight Cooldowns windows from match 8974053011.

Reference: examples/cookbook/fight_cooldowns.py, gem.HeroState.cooldowns and
odota/parser Parse.java (combat log names, damage and illusion flags).
Run with uv run python scripts/export_site_cooldowns.py.
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

import gem  # noqa: E402
from examples.cookbook.fight_cooldowns import cooldown_table  # noqa: E402
from gem.catalog.abilities import ability_display  # noqa: E402
from gem.combat.log import CombatLogEntry  # noqa: E402
from gem.constants import hero_display  # noqa: E402
from gem.state.game_clock import TICKS_PER_SECOND, GameClock  # noqa: E402

MATCH = 8974053011
OUTPUT = ROOT / "site/src/data/cooldowns.json"
HERO = "npc_dota_hero_"
SPELLS = (
    "razor_eye_of_the_storm",
    "dark_seer_wall_of_replica",
    "dark_willow_terrorize",
    "winter_wyvern_winters_curse",
)


def _reading(world: gem.GameState, row: dict) -> float:
    hero = world.player(row["player_id"])
    if hero and hero.hero_name == HERO + row["hero"]:
        for timer in hero.cooldowns:
            if (
                timer.kind == "ability"
                and timer.slot == row["slot"]
                and timer.handle == row["handle"]
                and timer.name == row["ability"]
                and timer.remaining_s is not None
            ):
                # The display has tenths precision. Do not round a positive tail to zero.
                value = timer.remaining_s
                return value if 0 < value < 0.05 else round(value, 1)
    raise ValueError(f"Missing or changed {row['ability']} slot at tick {world.tick}")


def _lane(match: gem.ParsedMatch, clock: GameClock, row: dict, end: int) -> dict:
    start = row["start_tick"]
    casts = sorted(
        e.tick
        for e in match.combat_log
        if e.log_type == "ABILITY"
        and e.inflictor_name == row["ability"]
        and e.attacker_name == HERO + row["hero"]
        and not e.attacker_is_illusion
    )
    if start in casts:
        raise ValueError(f"Ambiguous opening cast of {row['ability']} at {start}")
    before = [t for t in casts if t < start]
    after = [t for t in casts if t > start]
    return {
        "hero": hero_display(HERO + row["hero"]),
        "icon": row["hero"],
        "spell": ability_display(row["ability"]),
        "observed": row["observed_tick"],
        "previous": clock.format_tick(before[-1]) if before else None,
        "next": clock.format_tick(after[0]) if after else None,
        "casts": [t for t in after if t <= end],
        "changes": [],
    }


def _timeline(
    match: gem.ParsedMatch, clock: GameClock, fight: gem.Fight, rows: list[dict]
) -> tuple[list[dict], list[dict]]:
    start, end = fight.start_tick, fight.end_tick
    lanes = [_lane(match, clock, row, end) for row in rows]
    times: list[dict] = []
    for tick in range(start, end + 1):
        world = match.at(tick=tick)
        if not times or times[-1]["time"] != world.game_time_str:
            times.append({"tick": tick, "time": world.game_time_str})
        for lane, row in zip(lanes, rows, strict=True):
            value = _reading(world, row)
            changes = lane["changes"]
            if not changes or changes[-1][1] != value:
                changes.append([tick, value])
    return lanes, times


def _storm_damage(events: list[CombatLogEntry]) -> int:
    return sum(
        e.value
        for e in events
        if e.log_type == "DAMAGE"
        and e.inflictor_name == "razor_eye_of_the_storm"
        and e.attacker_name == HERO + "razor"
        and not e.attacker_is_illusion
        and e.target_is_hero
        and not e.target_is_illusion
    )


def _window(match: gem.ParsedMatch, number: int, fight: gem.Fight, rows: list[dict]) -> dict:
    start, end = fight.start_tick, fight.end_tick
    clock = match.game_clock
    if clock is None:
        raise ValueError("Fight playback requires a game clock")
    # Playback advances by replay tick. Only use that scale in unpaused clips.
    if clock.paused_ticks_before(start) != clock.paused_ticks_before(end):
        raise ValueError(f"Fight {number} crosses a pause")
    rows.sort(key=lambda row: SPELLS.index(row["ability"]))
    if tuple(row["ability"] for row in rows) != SPELLS or any(
        row["team"] != "dire" or row["start_tick"] != start for row in rows
    ):
        raise ValueError(f"Expected the four Dire opening readings in fight {number}")
    lanes, times = _timeline(match, clock, fight, rows)
    events = [e for e in match.combat_log if start <= e.tick <= end]
    deaths = [
        {"tick": e.tick, "hero": hero_display(e.target_name)}
        for e in events
        if e.log_type == "DEATH"
        and e.target_is_hero
        and not e.target_is_illusion
        and not e.will_reincarnate
    ]
    if not deaths or len(deaths) != fight.deaths or deaths[0]["tick"] != fight.first_death_tick:
        raise ValueError(f"Unexpected death grouping in fight {number}")
    return {
        "number": number,
        "start": start,
        "end": end,
        "clock": times,
        "radiant": fight.radiant_kills,
        "dire": fight.dire_kills,
        "lanes": lanes,
        "deaths": deaths,
        "stormDamage": _storm_damage(events),
    }


def snapshot(match: gem.ParsedMatch) -> dict:
    """Collect the recipe rows and timestamped changes for this match's three examples."""
    if match.match_id != MATCH:
        raise ValueError(f"Expected replay {MATCH}, got {match.match_id}")
    fights = sorted(match.fights, key=lambda f: f.start_tick)
    table = cooldown_table(match, abilities=set(SPELLS))
    windows = [
        _window(match, n, fights[n - 1], table[table.fight == n].to_dict("records"))
        for n in (20, 26, 30)
    ]
    return {"match": MATCH, "ticksPerSecond": TICKS_PER_SECOND, "windows": windows}


if __name__ == "__main__":
    path = ROOT / f"tests/fixtures/opendota/{MATCH}.dem"
    data = snapshot(gem.parse(path, state=gem.StateConfig.from_layers("heroes")))
    OUTPUT.write_text(json.dumps(data, separators=(",", ":"), allow_nan=False) + "\n")
