"""Export the three BKB at Death comparisons from local replays.

Reference: examples/cookbook/bkb_deaths.py, gem.HeroState and odota/parser
Parse.java (combat log names and damage values, pinned in CLAUDE.md).
Run with uv run python scripts/export_site_bkb.py.
"""

from __future__ import annotations

import json
import re
import shutil
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

import gem  # noqa: E402
from examples.cookbook.bkb_deaths import BKB, bkb_death_table  # noqa: E402
from gem.catalog.items import item_display  # noqa: E402
from gem.combat.log import CombatLogEntry  # noqa: E402
from gem.constants import hero_display  # noqa: E402
from gem.state.game_clock import TICKS_PER_SECOND, GameClock  # noqa: E402

OUTPUT = ROOT / "site/src/data/bkb.json"
FIGURES = ROOT / "site/public/figures"
HERO = "npc_dota_hero_"
EMBER = 8974053011
BLACK_HOLE = 9101299342
SPEAR = 9101190574
DEATHS = {
    EMBER: [(77722, "ember_spirit"), (78736, "ember_spirit")],
    BLACK_HOLE: [(140832, "kunkka"), (140878, "chaos_knight"), (140986, "earthshaker")],
    SPEAR: [(104872, "earth_spirit")],
}


def _damage(match: gem.ParsedMatch, clock: GameClock, target: str, tick: int) -> dict:
    # Include both endpoints, including damage in the death packet. Use unpaused
    # ticks to avoid rounding the five-second boundary or losing hits across a pause.
    start = tick - clock.paused_ticks_before(tick) - 5 * TICKS_PER_SECOND
    totals: Counter[str] = Counter()
    for e in match.combat_log:
        if e.log_type != "DAMAGE" or e.target_name != target or e.target_is_illusion:
            continue
        if e.tick <= tick and e.tick - clock.paused_ticks_before(e.tick) >= start:
            totals[e.damage_type] += e.value
    return {
        "physical": totals.pop("physical", 0),
        "magical": totals.pop("magical", 0),
        "pure": totals.pop("pure", 0),
        "other": sum(totals.values()),
    }


def _event(match: gem.ParsedMatch, tick: int, kind: str, name: str) -> CombatLogEntry:
    entries = [
        e
        for e in match.combat_log
        if e.tick == tick
        and e.log_type == kind
        and (e.target_name if kind == "DEATH" else e.inflictor_name) == name
        and not e.target_is_illusion
        and not e.attacker_is_illusion
    ]
    if len(entries) != 1:
        raise ValueError(f"Expected one {kind} for {name} at {tick} in {match.match_id}")
    return entries[0]


def _slots(state: gem.HeroState | None, hero: str, tick: int) -> list[str | None]:
    if not state or not state.inventory or state.inventory.unknown_slots:
        raise ValueError(f"Incomplete inventory for {hero} at {tick}")
    slots: list[str | None] = [None] * 6
    for item in state.inventory.items:
        if item.location == "main":
            if not item.name:
                raise ValueError(f"Unknown item on {hero} at {tick}")
            slots[item.slot] = item.name.removeprefix("item_")
    return slots


def _snapshot(
    match: gem.ParsedMatch, clock: GameClock, rows: list[dict], tick: int, hero: str
) -> dict:
    selected = [r for r in rows if r["death_tick"] == tick and r["hero"] == hero]
    if len(selected) != 1 or selected[0]["location"] != "main":
        raise ValueError(f"Expected a single main-slot BKB for {hero} at {tick}")
    row = selected[0]
    if row["remaining_s"] is None or row["observed_tick"] is None:
        raise ValueError(f"No cooldown for {hero} at {tick}")
    state = match.at(tick=row["query_tick"]).hero(HERO + hero)
    slots = _slots(state, hero, tick)
    death = _event(match, tick, "DEATH", HERO + hero)
    return {
        "hero": hero,
        "death": tick,
        "time": row["time"],
        "query": row["query_tick"],
        "inventory": row["inventory_tick"],
        "slots": slots,
        "slot": row["slot"],
        "handle": row["handle"],
        "seconds": row["remaining_s"],
        "observed": row["observed_tick"],
        "lastUse": row["last_use"],
        "lastUseTick": row["last_use_tick"],
        "killer": death.attacker_name.removeprefix(HERO),
        "finalHit": death.value,
        "damage": _damage(match, clock, HERO + hero, tick),
    }


def _moments(match: gem.ParsedMatch, snapshots: list[dict]) -> list[int]:
    first = snapshots[0]
    if match.match_id == EMBER:
        buybacks = [
            b
            for p in match.players
            if p.hero_name == HERO + first["hero"]
            for b in p.buybacks
            if first["death"] < b.tick < snapshots[1]["death"]
        ]
        if len(buybacks) != 1:
            raise ValueError("Expected one Ember buyback between deaths")
        use = _event(match, snapshots[1]["lastUseTick"], "ITEM", BKB)
        end = _event(match, 78391, "MODIFIER_REMOVE", "modifier_black_king_bar_immune")
        if first["handle"] != snapshots[1]["handle"] or end.target_name != use.attacker_name:
            raise ValueError("Ember BKB identity changed")
        return [first["death"], buybacks[0].tick, use.tick, end.tick, snapshots[1]["death"]]
    if match.match_id == BLACK_HOLE:
        return [
            _event(match, 140680, "ABILITY", "enigma_black_hole").tick,
            _event(match, 140782, "ITEM", "item_refresher").tick,
            _event(match, 140804, "ABILITY", "enigma_black_hole").tick,
            snapshots[2]["lastUseTick"],
            snapshots[2]["death"],
        ]
    return [
        first["observed"],
        _event(match, 104734, "MODIFIER_ADD", "modifier_sheepstick_debuff").tick,
        _event(match, 104798, "MODIFIER_ADD", "modifier_mars_spear_stun").tick,
        _event(match, 104818, "MODIFIER_REMOVE", "modifier_sheepstick_debuff").tick,
        _event(match, first["death"], "MODIFIER_REMOVE", "modifier_mars_spear_stun").tick,
    ]


def _scenario(match: gem.ParsedMatch) -> dict:
    clock = match.game_clock
    if not clock or match.match_id not in DEATHS:
        raise ValueError(f"Missing clock or unexpected match {match.match_id}")
    rows = bkb_death_table(match).to_dict("records")
    deaths = [_snapshot(match, clock, rows, t, h) for t, h in DEATHS[match.match_id]]
    moments = [
        {"tick": t, "time": clock.format_tick(t), "seconds": clock.game_time_at(t)}
        for t in _moments(match, deaths)
    ]
    return {"match": match.match_id, "deaths": deaths, "moments": moments}


def _icon(group: str, key: str) -> dict:
    if not re.fullmatch(r"[a-z0-9_]+", key):
        raise ValueError(f"Invalid {group} key {key!r}")
    name = hero_display(HERO + key) if group == "heroes" else item_display(key)
    for folder in ("readiness", "couriers"):
        icon = Path(folder) / group / f"{key}.png"
        if (FIGURES / icon).is_file():
            break
    else:
        icon = Path("bkb") / group / f"{key}.png"
        source = "hero_icons" if group == "heroes" else "item_icons"
        (FIGURES / icon).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(ROOT / "src/gem/data" / source / icon.name, FIGURES / icon)
    return {"name": name, "icon": icon.as_posix()}


def main() -> None:
    """Write the selected snapshots, combat events and local artwork."""
    examples = []
    for match_id in DEATHS:
        path = ROOT / f"tests/fixtures/opendota/{match_id}.dem"
        match = gem.parse(path, state=gem.StateConfig.from_layers("heroes"))
        if match.match_id != match_id:
            raise ValueError(f"Expected match {match_id}, got {match.match_id}")
        examples.append(_scenario(match))
        del match

    heroes = {"enigma", "mars"}
    items = {"refresher"}
    for example in examples:
        for row in example["deaths"]:
            heroes.update([row["hero"], row["killer"]])
            items.update(key for key in row["slots"] if key)
    data = {
        "examples": examples,
        "heroes": {key: _icon("heroes", key) for key in sorted(heroes)},
        "items": {key: _icon("items", key) for key in sorted(items)},
    }
    OUTPUT.write_text(json.dumps(data, separators=(",", ":"), allow_nan=False) + "\n")


if __name__ == "__main__":
    main()
