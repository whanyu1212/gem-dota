"""Historical cookbook examples using public snapshots and real replay queries."""

from __future__ import annotations

import json
from dataclasses import replace
from pathlib import Path

import pandas as pd
import pytest

import gem
from examples.cookbook import bkb_deaths, courier_deaths, fight_cooldowns, fight_readiness
from gem.combat.log import CombatLogEntry, CombatLogType
from gem.extractors.objectives import CourierDeath
from gem.state.game_clock import GameClock, GamePause
from scripts import (
    export_site_bkb,
    export_site_cooldowns,
    export_site_couriers,
    export_site_readiness,
)

AXE = "npc_dota_hero_axe"
BKB = "item_black_king_bar"
SPELL = "enigma_black_hole"
ITEM = gem.InventoryItem(2, 41, BKB, 0, 0)
CD = gem.Cooldown("item", 2, 41, BKB, 0, 90, 90, 9)
HERO = gem.HeroState(
    player_id=0,
    hero_name=AXE,
    team=2,
    level=10,
    xp=0,
    gold=0,
    net_worth=0,
    total_earned_gold=0,
    total_earned_xp=0,
    last_hits=0,
    denies=0,
    hp=640,
    max_hp=1000,
    mana=50,
    max_mana=100,
    position=None,
    life_state=0,
    alive=True,
    radiant_visibility=gem.VisibilityState.VISIBLE,
    dire_visibility=gem.VisibilityState.UNKNOWN,
    ability_levels={},
    sample_tick=81,
    sample_age_ticks=18,
    inventory=gem.HeroInventory(80, 19, (ITEM,), ()),
    cooldowns=(CD,),
)
COURIER = gem.CourierState(
    3, 0, False, None, 90, 10, handle=21, owner_player_id=0, life_state=1, status_tick=100
)
DEATH = CombatLogEntry(tick=100, log_type=CombatLogType.DEATH, target_name=AXE, target_is_hero=True)
USE = CombatLogEntry(
    tick=70,
    log_type=CombatLogType.ITEM,
    attacker_name=AXE,
    attacker_is_hero=True,
    inflictor_name=BKB,
)

RECIPES = [
    (fight_readiness, fight_readiness.readiness_table, "heroes"),
    (fight_cooldowns, fight_cooldowns.cooldown_table, "heroes"),
    (bkb_deaths, bkb_deaths.bkb_death_table, "heroes"),
    (courier_deaths, courier_deaths.courier_death_table, "couriers"),
]


class Replay(gem.ParsedMatch):
    """Supply only the observations the recipe may query."""

    state_layers = frozenset({"heroes", "couriers"})

    def __init__(self, hero=HERO, before=(), after=()):
        super().__init__(players=[gem.ParsedPlayer(player_id=0, team=2, hero_name=AXE)])
        self.fights = [gem.Fight(start_tick=99, end_tick=150, last_death_tick=100, deaths=1)]
        self.combat_log = [DEATH]
        self.courier_deaths = [CourierDeath(100, "killer")]
        self.frames = {
            99: gem.GameState(
                99, 3.3, "00:03", self.state_layers, (hero,) if hero else (), (), (), before
            ),
            100: gem.GameState(100, 3.33, "00:03", self.state_layers, (), (), (), after),
        }

    def at(self, *, tick):
        return self.frames[tick]


def test_readiness_keeps_separate_observation_times_and_missing_players():
    match = Replay()
    match.players.append(gem.ParsedPlayer(player_id=1, team=3, hero_name="npc_dota_hero_lina"))
    first, missing = fight_readiness.readiness_table(match).to_dict("records")
    assert (first["start_tick"], first["sample_tick"], first["inventory_tick"]) == (99, 81, 80)
    assert (first["hp"], first["mana"], first["alive"], first["bkb_s"]) == (640, 50, True, 0)
    assert pd.isna(first["blink_s"])
    assert pd.isna(missing["hp"]) and pd.isna(missing["alive"])
    assert pd.isna(missing["hero"])


def test_readiness_labels_resources_with_the_hero_at_the_opening_tick():
    match = Replay()
    match.players[0].hero_name = "npc_dota_hero_sven"
    match.players[0].team = 3
    row = fight_readiness.readiness_table(match).iloc[0]
    assert (row.hero, row.team, row.hp) == ("axe", "radiant", 640)


def test_cooldowns_filter_by_name_and_kind_and_keep_unknown_values():
    spell = gem.Cooldown("ability", 5, 7, SPELL, 12.25, 100, 96, 3)
    hero = replace(HERO, cooldowns=(CD, spell, replace(spell, name="other", remaining_s=None)))
    row = fight_cooldowns.cooldown_table(Replay(hero)).iloc[0]
    assert (row.ability, row.remaining_s, row.observed_tick) == (SPELL, 12.25, 96)
    other = fight_cooldowns.cooldown_table(Replay(hero), abilities={"other", BKB})
    assert list(other.ability) == ["other"] and pd.isna(other.iloc[0].remaining_s)


@pytest.mark.parametrize(
    "change", [{"remaining_s": None}, {"handle": 8}, {"slot": 4}, {"kind": "item"}]
)
def test_cooldown_export_rejects_missing_or_replaced_slot(change):
    timer = gem.Cooldown("ability", 5, 7, SPELL, 0.001, 100, 96, 3)
    match = Replay(replace(HERO, cooldowns=(timer,)))
    row = fight_cooldowns.cooldown_table(match).to_dict("records")[0]
    assert export_site_cooldowns._reading(match.at(tick=99), row) == 0.001
    other = Replay(replace(HERO, cooldowns=(replace(timer, **change),)))
    with pytest.raises(ValueError, match="enigma_black_hole slot at tick 99"):
        export_site_cooldowns._reading(other.at(tick=99), row)


def test_cooldown_export_requires_an_unpaused_window_and_all_four_spells():
    match = Replay()
    fight = match.fights[0]
    match.game_clock = GameClock(game_start_tick=0, pauses=[GamePause(110, 120)])
    with pytest.raises(ValueError, match="crosses a pause"):
        export_site_cooldowns._window(match, 20, fight, [])
    match.game_clock = GameClock(game_start_tick=0)
    with pytest.raises(ValueError, match="four Dire opening readings"):
        export_site_cooldowns._window(match, 20, fight, [])


def test_cooldown_cast_history_excludes_illusions_and_rejects_opening_cast():
    timer = gem.Cooldown("ability", 5, 7, SPELL, 0, 100, 96, 3)
    match = Replay(replace(HERO, cooldowns=(timer,)))
    clock = GameClock(game_start_tick=0)
    cast = replace(USE, log_type=CombatLogType.ABILITY, inflictor_name=SPELL)
    match.combat_log = [
        cast,
        replace(cast, tick=99, attacker_is_illusion=True),
        replace(cast, tick=110, attacker_name="npc_dota_hero_rubick"),
        replace(cast, tick=150),
        replace(cast, tick=156),
    ]
    row = fight_cooldowns.cooldown_table(match).to_dict("records")[0]
    lane = export_site_cooldowns._lane(match, clock, row, 150)
    assert lane["previous"] == clock.format_tick(70)
    assert lane["next"] == clock.format_tick(150)
    assert lane["casts"] == [150]
    match.combat_log.append(replace(cast, tick=99))
    with pytest.raises(ValueError, match="Ambiguous opening cast"):
        export_site_cooldowns._lane(match, clock, row, 150)


def test_upgraded_blink_requires_a_main_slot_and_matching_timer():
    item = replace(ITEM, name="item_swift_blink")
    hero = replace(
        HERO,
        inventory=replace(HERO.inventory, items=(item,)),
        cooldowns=(replace(CD, name=item.name, remaining_s=4.5),),
    )
    row = fight_readiness.readiness_table(Replay(hero)).iloc[0]
    assert (row.blink_s, row.blink_tick, row.main) == (4.5, 90, (item.name,))
    assert pd.isna(row.bkb_s)


def test_readiness_uses_first_main_slot_but_death_table_keeps_both_copies():
    second = replace(ITEM, slot=4, handle=42)
    timer = replace(CD, slot=4, handle=42, remaining_s=12)
    match = Replay(
        replace(
            HERO, inventory=replace(HERO.inventory, items=(ITEM, second)), cooldowns=(CD, timer)
        )
    )
    assert fight_readiness.readiness_table(match).iloc[0].bkb_s == 0
    assert list(bkb_deaths.bkb_death_table(match).remaining_s) == [0, 12]


@pytest.mark.filterwarnings("error::FutureWarning")
def test_batch_with_missing_item_readings_preserves_timer_and_tick_types():
    match = Replay(replace(HERO, cooldowns=(replace(CD, remaining_s=1.5),)))
    match.combat_log.append(USE)
    unknown = Replay(None)
    table = pd.concat([bkb_deaths.bkb_death_table(m) for m in (match, unknown)])
    assert table.remaining_s.iloc[0] == 1.5 and pd.isna(table.remaining_s.iloc[1])
    assert pd.api.types.is_integer_dtype(table.last_use_tick)


def test_bkb_uses_only_prior_activations_and_real_hero_deaths():
    match = Replay()
    match.combat_log = [
        replace(USE, tick=101),
        replace(USE, tick=100),
        replace(USE, tick=85, attacker_is_illusion=True),
        replace(USE, tick=83, attacker_name="other"),
        DEATH,
        USE,
        replace(DEATH, tick=101, will_reincarnate=True),
        replace(DEATH, target_is_illusion=True),
        replace(DEATH, target_name="npc_dota_lone_druid_bear1"),
        replace(DEATH, target_is_hero=False),
    ]
    [row] = bkb_deaths.bkb_death_table(match).to_dict("records")
    assert (row["location"], row["remaining_s"], row["last_use_tick"]) == ("main", 0, 70)
    assert (row["death_tick"], row["query_tick"], row["observed_tick"]) == (100, 99, 90)


def test_same_tick_clone_deaths_share_one_result_and_one_reincarnation_flag():
    match = Replay()
    clone = replace(DEATH, attacker_name=AXE)
    match.combat_log = [clone, DEATH]
    assert len(bkb_deaths.bkb_death_table(match)) == 1
    match.combat_log = [clone, replace(DEATH, will_reincarnate=True)]
    assert bkb_deaths.bkb_death_table(match).empty


@pytest.mark.parametrize(
    "inventory,location",
    [
        (None, "unknown"),
        (gem.HeroInventory(80, 19, (), ()), "absent"),
        (gem.HeroInventory(80, 19, (), (3,)), "unknown"),
        (gem.HeroInventory(80, 19, (replace(ITEM, name=None),), ()), "unknown"),
        (gem.HeroInventory(80, 19, (replace(ITEM, handle=42),), ()), "main"),
        (gem.HeroInventory(80, 19, (replace(ITEM, slot=6),), ()), "backpack"),
    ],
)
def test_missing_or_stale_item_evidence_is_never_zero(inventory, location):
    match = Replay(replace(HERO, inventory=inventory))
    row = bkb_deaths.bkb_death_table(match).iloc[0]
    assert row.location == location and pd.isna(row.remaining_s)
    assert pd.isna(fight_readiness.readiness_table(match).iloc[0].bkb_s)


def test_courier_death_requires_a_unique_live_to_dead_transition():
    alive = replace(COURIER, life_state=0, status_tick=80)
    other = replace(COURIER, handle=22)
    item = gem.CourierItem(1, 7, "item_ward_dispenser", 0, 1)
    dead = replace(COURIER, inventory=gem.CourierInventory(85, 15, (item,), ()))
    match = Replay(before=(alive, other), after=(dead, other))
    row = courier_deaths.courier_death_table(match).iloc[0]
    assert (row.handle, row.owner_player_id, row.inventory_tick) == (21, 0, 85)
    assert (row["item"], row.charges, row.secondary_charges) == (item.name, 0, 1)
    match.courier_deaths *= 2
    ambiguous = courier_deaths.courier_death_table(match)
    assert len(ambiguous) == 2 and ambiguous.handle.isna().all()


def test_multiple_couriers_changing_on_the_same_tick_are_ambiguous():
    after = (COURIER, replace(COURIER, handle=22))
    before = tuple(replace(c, life_state=0, status_tick=85) for c in after)
    row = courier_deaths.courier_death_table(Replay(before=before, after=after)).iloc[0]
    assert row.cargo == "unresolved" and pd.isna(row.handle)


def test_partial_cargo_preserves_unknown_slots_and_unresolved_item_handles():
    item = gem.CourierItem(0, 7, None, None, 0)
    dead = replace(COURIER, inventory=gem.CourierInventory(90, 10, (item,), (1,)))
    match = Replay(before=(replace(COURIER, life_state=0),), after=(dead,))
    row = courier_deaths.courier_death_table(match).iloc[0]
    assert (row.cargo, row.unknown_slots, row.item_handle) == ("partial", (1,), 7)
    assert pd.isna(row["item"]) and pd.isna(row.charges) and row.secondary_charges == 0


@pytest.mark.parametrize(
    "before,after,status",
    [
        ((), (COURIER,), "unresolved"),
        ((replace(COURIER, handle=22, life_state=0),), (COURIER,), "unresolved"),
        ((replace(COURIER, life_state=0),), (COURIER,), "unknown"),
        (
            (replace(COURIER, life_state=0),),
            (replace(COURIER, inventory=gem.CourierInventory(80, 20, (), ())),),
            "empty",
        ),
    ],
)
def test_courier_unknown_and_empty_are_distinct(before, after, status):
    row = courier_deaths.courier_death_table(Replay(before=before, after=after)).iloc[0]
    assert row.cargo == status and pd.isna(row["item"])


@pytest.mark.parametrize("recipe,table,layer", RECIPES)
def test_recipe_empty_schema_and_single_and_batch_options(
    recipe, table, layer, monkeypatch, capsys
):
    match = Replay()
    match.fights, match.combat_log, match.courier_deaths = [], [], []
    assert list(table(match).columns) == recipe.COLUMNS
    with pytest.raises(SystemExit, match="Usage"):
        recipe.main([])
    with pytest.raises(ValueError, match=layer):
        table(gem.ParsedMatch())

    def parse(path, *, state):
        assert state.layers == {layer}
        return match

    def batch(paths, *, state):
        return [
            gem.ParseResult(Path(paths[0]), parse(paths[0], state=state), None),
            gem.ParseResult(Path(paths[1]), None, FileNotFoundError("missing")),
        ]

    monkeypatch.setattr(gem, "parse", parse)
    monkeypatch.setattr(gem, "parse_many", batch)
    recipe.main(["ok.dem"])
    match = Replay(replace(HERO, cooldowns=(CD, replace(CD, kind="ability", name=SPELL))))
    recipe.main(["ok.dem", "bad.dem"])
    captured = capsys.readouterr()
    assert "match_id" in captured.out and "bad.dem" in captured.err


@pytest.mark.integration
@pytest.mark.slow
def test_state_recipes_on_full_replay(patch_741_replay_path):
    match = gem.parse(
        patch_741_replay_path, state=gem.StateConfig.from_layers("heroes", "couriers")
    )
    ready = fight_readiness.readiness_table(match)
    assert len(ready) == 10 * len(match.fights)
    assert (ready.sample_tick <= ready.start_tick).all()
    snapshot = json.loads((export_site_readiness.DATA / "index.json").read_text())
    fights = sorted(match.fights, key=lambda f: f.start_tick)
    for opening, fight in zip(snapshot["fights"], fights, strict=True):
        world = match.at(tick=fight.start_tick)
        assert (opening["match"], opening["tick"], opening["time"]) == (
            match.match_id,
            world.tick,
            world.game_time_str,
        )
        for row in opening["rows"]:
            hero = world.player(row["id"])
            assert hero is not None
            assert row["hero"] == export_site_readiness._opening(hero)
    spells = fight_cooldowns.cooldown_table(match)
    assert len(spells) and (spells.observed_tick <= spells.start_tick).all()
    assert export_site_cooldowns.snapshot(match) == json.loads(
        export_site_cooldowns.OUTPUT.read_text()
    )
    bkb = bkb_deaths.bkb_death_table(match).set_index("death_tick")
    assert bkb.loc[77722, "remaining_s"] == 0
    assert bkb.loc[78736, "remaining_s"] == pytest.approx(74.6, abs=0.01)
    assert (
        export_site_bkb._scenario(match)
        == json.loads(export_site_bkb.OUTPUT.read_text())["examples"][0]
    )
    timeline = export_site_couriers._timeline(match)
    assert json.loads(json.dumps(timeline)) == json.loads(
        (export_site_couriers.DATA / "couriers.json").read_text()
    )
    cargo = courier_deaths.courier_death_table(match)
    items = cargo[cargo.death_tick == 33916]
    assert list(items.handle) == [8110598] * 5
    assert list(items["item"]) == [
        "item_smoke_of_deceit",
        "item_magic_stick",
        "item_clarity",
        "item_enchanted_mango",
        "item_ward_dispenser",
    ]


@pytest.mark.parametrize("cargo", [None, gem.CourierInventory(85, 14, (), (2,))])
def test_courier_timeline_rejects_missing_or_partial_inventory(cargo):
    match = Replay(before=(replace(COURIER, inventory=cargo),))
    with pytest.raises(ValueError, match="inventory for slot 0 at 99"):
        export_site_couriers._changes(match, 0, 0, 99)


def test_readiness_figure_keeps_unknown_slots_and_timer_provenance():
    blink = replace(ITEM, slot=6, name="item_blink", handle=52)
    spell = gem.Cooldown("ability", 6, 7, "life_stealer_infest", None, 100, 96, 3)
    hero = replace(
        HERO,
        inventory=gem.HeroInventory(80, 19, (ITEM, blink), (3, 9)),
        cooldowns=(CD, spell, replace(CD, slot=6, name=blink.name, handle=blink.handle)),
    )
    row = export_site_readiness._opening(hero)
    assert row["slots"] == [None, None, "black_king_bar", "?", None, None, "blink", None, None]
    assert row["bkb"] == {"seconds": 0, "tick": 90}
    assert row["blink"] == {"seconds": None, "tick": None}
    assert row["ultimate"] == {"name": "Infest", "seconds": None, "tick": 96}
    assert row["first"] == {"name": None, "seconds": None, "tick": None}
    assert export_site_readiness._opening(replace(hero, inventory=None))["slots"] is None


def test_readiness_export_pairs_the_opening_with_its_playback(tmp_path, monkeypatch):
    export = export_site_readiness
    match = Replay()
    monkeypatch.setattr(gem, "parse", lambda path, *, state: match)
    monkeypatch.setattr(export, "DATA", tmp_path / "data")
    monkeypatch.setattr(export, "ICONS", tmp_path / "icons")
    monkeypatch.setattr(export.home, "HERO_ICONS", tmp_path)
    monkeypatch.setattr(export.home, "ITEM_ICONS", tmp_path)
    monkeypatch.setattr(export.home, "load_hero_states", lambda path, spans: {})
    with pytest.raises(SystemExit):
        export.main(["wrong.dem"])
    assert not export.DATA.exists()
    match.match_id = export.MATCH
    for key in ("axe", "black_king_bar"):
        (tmp_path / f"{key}.png").write_bytes(b"icon")
    export.main(["match.dem"])
    snapshot = json.loads((export.DATA / "index.json").read_text())
    (opening,) = snapshot["fights"]
    clip = json.loads((export.DATA / "1.json").read_text())
    for key, value in (("match", export.MATCH), ("tick", 99), ("number", 1)):
        assert opening[key] == clip[key] == value
    assert clip["data"]["heroes"][0]["hero"] == "Axe"
    assert snapshot["items"] == {"black_king_bar": "Black King Bar"}
    assert (export.ICONS / "items/black_king_bar.png").read_bytes() == b"icon"


def test_bkb_damage_counts_both_endpoints_across_a_pause():
    match = Replay()
    clock = GameClock(game_start_tick=0, pauses=[GamePause(200, 260)])
    hit = replace(DEATH, log_type=CombatLogType.DAMAGE, damage_type="physical", value=10)
    match.combat_log = [
        replace(hit, tick=89),
        replace(hit, tick=90),
        replace(hit, tick=99, target_is_illusion=True),
        replace(hit, tick=120, target_name="npc_dota_hero_lina"),
        replace(hit, tick=121, attacker_is_illusion=True, damage_type="pure", value=7),
        replace(hit, tick=265, damage_type="magical", value=12),
        replace(hit, tick=270, attacker_name=AXE, damage_type="others", value=3),
        replace(hit, tick=300, value=2),
        replace(DEATH, tick=300, value=2),
        replace(hit, tick=301),
    ]
    assert export_site_bkb._damage(match, clock, AXE, 300) == {
        "physical": 12,
        "magical": 12,
        "pure": 7,
        "other": 3,
    }


@pytest.mark.parametrize(
    ("hero", "reason"),
    [
        (replace(HERO, cooldowns=()), "No cooldown"),
        (replace(HERO, inventory=gem.HeroInventory(90, 9, (ITEM,), (3,))), "Incomplete inventory"),
        (replace(HERO, inventory=None), "single main-slot BKB"),
    ],
)
def test_bkb_export_rejects_unresolved_examples(hero, reason):
    match = Replay(hero)
    rows = bkb_deaths.bkb_death_table(match).to_dict("records")
    with pytest.raises(ValueError, match=reason):
        export_site_bkb._snapshot(match, GameClock(game_start_tick=0), rows, 100, "axe")


def test_bkb_export_reuses_art_and_rejects_unsafe_keys(tmp_path, monkeypatch):
    monkeypatch.setattr(export_site_bkb, "ROOT", tmp_path)
    monkeypatch.setattr(export_site_bkb, "FIGURES", tmp_path / "figures")
    existing = tmp_path / "figures/readiness/items/black_king_bar.png"
    existing.parent.mkdir(parents=True)
    existing.write_bytes(b"existing")
    source = tmp_path / "src/gem/data/hero_icons/axe.png"
    source.parent.mkdir(parents=True)
    source.write_bytes(b"axe")
    assert (
        export_site_bkb._icon("items", "black_king_bar")["icon"]
        == "readiness/items/black_king_bar.png"
    )
    copied = export_site_bkb._icon("heroes", "axe")
    assert (export_site_bkb.FIGURES / copied["icon"]).read_bytes() == b"axe"
    with pytest.raises(ValueError, match="Invalid items key"):
        export_site_bkb._icon("items", "../axe")
