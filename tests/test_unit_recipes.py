"""Exercise the Hero Lab attribution rules and replay-backed figure inputs.

Reference: odota/parser Parse.java (attacker, source and illusion flags).
"""

import json
from dataclasses import replace
from types import SimpleNamespace

import pytest

import gem
from examples.cookbook import unit_contributions, unit_pushes
from examples.cookbook.unit_contributions import COLUMNS, contribution_table
from examples.cookbook.unit_pushes import CONFIG, building_name, push_table
from gem.combat.log import CombatLogEntry, CombatLogType
from gem.state.game_clock import GameClock, GamePause
from scripts.export_site_units import CASES, ROOT, _clip, _summary

TB = "npc_dota_hero_terrorblade"
HIT = CombatLogEntry(
    tick=30,
    log_type=CombatLogType.DAMAGE,
    damage_source_name=TB,
    attacker_name=TB,
    attacker_is_illusion=True,
    attacker_is_illusion_present=True,
    attacker_team=2,
    target_name="npc_dota_badguys_tower1_mid",
    target_team=3,
    value=50,
)


def _match(*entries):
    return gem.ParsedMatch(
        players=[gem.ParsedPlayer(player_id=0, team=2, hero_name=TB)],
        combat_log=list(entries),
        game_clock=GameClock(game_start_tick=0),
    )


@pytest.mark.parametrize("recipe", [unit_contributions, unit_pushes])
def test_recipe_cli_single_and_batch(recipe, monkeypatch, capsys):
    match = _match(HIT)
    world = SimpleNamespace(player=lambda _: None, building=lambda _: None)
    replay = SimpleNamespace(**vars(match), state_layers=CONFIG.layers, at=lambda tick: world)
    state = CONFIG if recipe is unit_pushes else False
    monkeypatch.setattr(gem, "parse", lambda path, **kwargs: replay)

    def batch(paths, **kwargs):
        assert kwargs["state"] == state
        return [
            SimpleNamespace(match=replay),
            SimpleNamespace(match=None, path=paths[1], error="bad replay"),
        ]

    monkeypatch.setattr(gem, "parse_many", batch)
    with pytest.raises(SystemExit, match="Usage"):
        recipe.main([])
    recipe.main(["one.dem"])
    assert "50" in capsys.readouterr().out
    recipe.main(["one.dem", "two.dem"])
    output = capsys.readouterr()
    assert "50" in output.out and "two.dem" in output.err
    replay.combat_log = []
    recipe.main(["empty.dem"])
    assert "no matching" in capsys.readouterr().out


def test_credit_alone_cannot_identify_a_copy():
    match = _match(
        HIT,
        replace(HIT, attacker_is_illusion=False),
        replace(HIT, attacker_name="npc_dota_hero_axe"),
        replace(HIT, attacker_team=3),
        replace(HIT, target_team=2),
        replace(HIT, value=0),
        replace(HIT, attacker_is_illusion_present=False),
    )
    assert list(contribution_table(match).source) == ["Illusions", "Hero"]
    match.players.append(replace(match.players[0], player_id=1))
    table = contribution_table(match)
    assert table.empty and list(table) == COLUMNS


def test_separate_denies_and_exclude_illusion_targets_and_reincarnation():
    kill = replace(
        HIT,
        log_type=CombatLogType.DEATH,
        target_name="npc_dota_hero_axe",
        target_is_hero=True,
        target_is_illusion_present=True,
    )
    siege = replace(HIT, log_type=CombatLogType.DEATH, target_name="npc_dota_badguys_siege")
    match = _match(
        kill,
        replace(kill, target_is_illusion=True),
        replace(kill, will_reincarnate=True),
        siege,
        replace(siege, target_team=2),
    )
    assert contribution_table(match).groupby("metric").amount.sum().to_dict() == {
        "Denies": 1,
        "Kills": 1,
        "Lane": 1,
    }


def test_pushes_use_game_time_and_distinguish_missing_or_dead_owner():
    def world(tick):
        movement = SimpleNamespace(
            position=(1600 if tick == 30 else 1601, 0), sample_age_ticks=6 if tick == 1234 else 0
        )
        hero = SimpleNamespace(
            alive=tick != 1236,
            movement=None if tick == 1236 else movement,
            respawn=None,
            sample_age_ticks=0,
        )
        building = SimpleNamespace(
            position=(0, 0), health=2000 - tick, glyph_active=False, backdoor_active=None
        )
        return SimpleNamespace(player=lambda _: hero, building=lambda _: building)

    match = _match(
        *(replace(HIT, tick=t) for t in (30, 930, 1231, 1234, 1236)),
        replace(HIT, tick=1240, target_name="npc_dota_badguys_tower4"),
    )
    match.game_clock = GameClock(game_start_tick=0, pauses=[GamePause(100, 700)])
    with pytest.raises(ValueError, match="layers"):
        push_table(match)
    replay = SimpleNamespace(**vars(match), state_layers=CONFIG.layers, at=world)
    table = push_table(replay)
    assert list(table.push) == [1, 1, 2, 2, 2, 1]
    assert list(table.category) == ["near", "remote", "remote", "unknown", "dead", "unknown"]
    assert table.iloc[0].hp_before == 1971 and table.iloc[0].hp_after == 1970
    assert table.iloc[-1:].hp_before.isna().all()
    assert building_name("npc_dota_goodguys_range_rax_mid") == "good_rax_range_mid"


@pytest.mark.parametrize(
    ("alive", "age", "movement", "timer", "expected"),
    [
        pytest.param(True, 3, None, gem.HeroTimer(900, 12, 30, 0), "dead", id="death"),
        pytest.param(False, 3, (1700, 0), gem.HeroTimer(-1, 0, 30, 0), "remote", id="respawn"),
        pytest.param(False, 3, (100, 0), gem.HeroTimer(900, 0, 30, 0), "near", id="buyback"),
        pytest.param(False, 3, None, gem.HeroTimer(900, 0, 30, 0), "unknown", id="zero-timer"),
        pytest.param(False, 6, None, None, "unknown", id="stale-death"),
    ],
)
def test_push_categories_between_hero_samples(alive, age, movement, timer, expected):
    hero = SimpleNamespace(
        alive=alive,
        sample_tick=HIT.tick - age,
        sample_age_ticks=age,
        respawn=timer,
        movement=SimpleNamespace(position=movement, sample_age_ticks=0) if movement else None,
    )
    building = SimpleNamespace(
        position=(0, 0), health=2000, glyph_active=False, backdoor_active=False
    )
    world = SimpleNamespace(player=lambda _: hero, building=lambda _: building)
    match = _match(HIT, replace(HIT, target_name="npc_dota_badguys_tower4"))
    replay = SimpleNamespace(**vars(match), state_layers=CONFIG.layers, at=lambda tick: world)
    assert list(push_table(replay).category) == [
        expected,
        "dead" if expected == "dead" else "unknown",
    ]


@pytest.mark.integration
@pytest.mark.slow
def test_owner_readings_at_death_respawn_and_buyback(patch_741_replay_path):
    match = gem.parse(patch_741_replay_path, state=CONFIG)
    death = match.at(tick=26436)
    assert death.player(4).alive and unit_pushes._owner_dead(death.player(4))
    assert unit_pushes.owner_position(death, 4) is None
    for tick, slot in [(26800, 4), (56576, 3)]:
        world = match.at(tick=tick)
        hero = world.player(slot)
        assert not hero.alive and hero.movement is not None
        assert unit_pushes.owner_position(world, slot) == hero.movement.position
        assert not unit_pushes._owner_dead(hero)


@pytest.mark.slow
@pytest.mark.integration
@pytest.mark.parametrize(
    ("hero", "expected"),
    [
        ("enigma", (458, 568, 5450, 4158, 1493, 0)),
        ("terrorblade", (224, 389, 5736, 1901, 221, 0)),
        ("invoker", (116, 360, 6289, 4715, 1570, 864)),
        ("chaos_knight", (110, 502, 18311, 6549, 2180, 2327)),
    ],
)
def test_replay_baselines(hero, expected):
    path = ROOT / f"tests/fixtures/opendota/{CASES[hero]}.dem"
    if not path.is_file():
        pytest.skip(f"Missing {path.name}")
    match = gem.parse(path, state=CONFIG)
    assert match.parse_error is None and match.truncated_at_tick is None
    events = contribution_table(match)
    events = events[events.hero == f"npc_dota_hero_{hero}"]
    farm = events[events.metric.isin(["Lane", "Other neutrals", "Ancients"])]
    units = events[events.source != "Hero"].groupby("metric").amount.sum()
    hits = push_table(match)
    towers = hits[(hits.hero == f"npc_dota_hero_{hero}") & (hits.metric == "Towers")]
    totals = towers.groupby("category").amount.sum()
    assert (
        len(farm[farm.source != "Hero"]),
        len(farm),
        units["Hero damage"],
        units["Towers"],
        totals["remote"],
        totals.get("unknown", 0),
    ) == expected
    data = ROOT / "site/src/data"
    index = list(CASES).index(hero)
    assert (
        _summary(events)
        == json.loads((data / "unit-contributions.json").read_text())[index]["rows"]
    )
    selected = hits[hits.hero == f"npc_dota_hero_{hero}"]
    clips = [
        _clip(match, part, events) for _, part in selected.groupby(["target", "push"], sort=False)
    ]
    assert clips == json.loads((data / "unit-pushes.json").read_text())[index]["clips"]
