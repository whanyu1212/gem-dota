"""Export the Fight Readiness cookbook figure and its same-match playbacks.

Reference: examples/cookbook/fight_readiness.py and gem.HeroState.
Run with uv run python scripts/export_site_readiness.py [8974053011.dem].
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
from examples.cookbook.fight_readiness import _equipment  # noqa: E402
from gem.catalog.abilities import ability_display  # noqa: E402
from gem.catalog.items import item_display  # noqa: E402
from gem.constants import hero_display  # noqa: E402
from gem.results.state import HeroTimer  # noqa: E402
from scripts import export_site_home_data as home  # noqa: E402

MATCH = 8974053011
DATA = ROOT / "site/src/data/readiness"
ICONS = ROOT / "site/public/figures/readiness"
# Follow the named ultimate when a hero swaps spells. In fights 17 and 18
# Lifestealer has Consume in slot 5 and Infest in slot 6.
ULTIMATES = {
    "dazzle_nothl_projection",
    "abyssal_underlord_dark_portal",
    "ember_spirit_fire_remnant",
    "bounty_hunter_track",
    "life_stealer_infest",
    "razor_eye_of_the_storm",
    "huskar_life_break",
    "dark_seer_wall_of_replica",
    "dark_willow_terrorize",
    "winter_wyvern_winters_curse",
}


def _reading(timer: gem.Cooldown | HeroTimer | None) -> dict:
    if timer is None:
        return {"seconds": None, "tick": None}
    return {"seconds": timer.remaining_s, "tick": timer.observed_tick}


def _spell(timer: gem.Cooldown | None) -> dict:
    return {
        "name": ability_display(timer.name) if timer and timer.name else None,
        **_reading(timer),
    }


def _opening(hero: gem.HeroState) -> dict:
    # Use the recipe's first matching main slot, including its missing readings.
    gear = _equipment(hero)
    spells = [c for c in hero.cooldowns if c.kind == "ability"]
    inv = hero.inventory
    slots: list[str | None] = [None] * 9
    if inv:
        for slot in inv.unknown_slots:
            if 0 <= slot < 9:
                slots[slot] = "?"
        for item in inv.items:
            if item.location in ("main", "backpack"):
                slots[item.slot] = item.name.removeprefix("item_") if item.name else "?"
    return {
        "name": hero_display(hero.hero_name),
        "icon": hero.hero_name.removeprefix("npc_dota_hero_"),
        "team": hero.team,
        "level": hero.level,
        "alive": hero.alive,
        "respawn": _reading(hero.respawn),
        "hp": hero.hp,
        "maxHp": hero.max_hp,
        "mana": round(hero.mana),
        "maxMana": round(hero.max_mana),
        "sample": hero.sample_tick,
        "inventory": inv.observed_tick if inv else None,
        "slots": slots if inv else None,
        "bkb": {"seconds": gear.get("bkb_s"), "tick": gear.get("bkb_tick")},
        "blink": {"seconds": gear.get("blink_s"), "tick": gear.get("blink_tick")},
        "ultimate": _spell(next((c for c in spells if c.name in ULTIMATES), None)),
        "first": _spell(next((c for c in spells if c.slot == 0), None)),
    }


def _copy_icon(folder: str, source: Path, key: str) -> None:
    if not re.fullmatch(r"[a-z0-9_]+", key):
        raise ValueError(f"Invalid {folder} icon key")
    path = source / f"{key}.png"
    if not path.is_file():
        raise FileNotFoundError(f"Missing {path}. Run the hero and item icon fetch scripts.")
    (ICONS / folder).mkdir(parents=True, exist_ok=True)
    shutil.copyfile(path, ICONS / folder / path.name)


def _write(name: str, data: dict) -> None:
    (DATA / name).write_text(json.dumps(data, separators=(",", ":"), allow_nan=False) + "\n")


def main(argv: list[str] | None = None) -> None:
    """Regenerate the opening observations and lazy playback files for the recipe match."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "replay", nargs="?", type=Path, default=ROOT / f"tests/fixtures/opendota/{MATCH}.dem"
    )
    replay = parser.parse_args(argv).replay
    match = gem.parse(replay, state=gem.StateConfig.from_layers("heroes"))
    if match.match_id != MATCH:
        parser.error(f"The recipe uses match {MATCH}, got {match.match_id}")
    fights = sorted(match.fights, key=lambda f: f.start_tick)
    smokes = gem.build_smoke_analysis(match)
    states = home.load_hero_states(replay, (home.playback_window(match, f, smokes) for f in fights))
    DATA.mkdir(parents=True, exist_ok=True)
    openings = []
    heroes: set[str] = set()
    items: set[str] = set()
    for number, fight in enumerate(fights, 1):
        world = match.at(tick=fight.start_tick)
        rows = []
        for player in match.players:
            hero = world.player(player.player_id)
            h = _opening(hero) if hero else None
            rows.append({"id": player.player_id, "hero": h})
            if h:
                heroes.add(h["icon"])
                items.update(k for k in h["slots"] or [] if k and k != "?")
        key = {"match": MATCH, "number": number, "tick": world.tick}
        openings.append({**key, "time": world.game_time_str, "rows": rows})
        playback = home.fight_playback(match, states, fight)
        if not playback:
            raise ValueError(f"Missing playback for fight {number}")
        heroes.update(h["icon"] for h in playback["heroes"])
        _write(
            f"{number}.json", {**key, "box": home.fight_box(match, fight, states), "data": playback}
        )
    for icon in sorted(heroes):
        _copy_icon("heroes", home.HERO_ICONS, icon)
    for icon in sorted(items):
        _copy_icon("items", home.ITEM_ICONS, icon)
    _write("index.json", {"fights": openings, "items": {k: item_display(k) for k in sorted(items)}})


if __name__ == "__main__":
    main()
