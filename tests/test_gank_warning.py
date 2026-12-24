"""Pre-hit visibility windows using combat-log fields from odota/parser Parse.java."""

from __future__ import annotations

from dataclasses import replace

import pytest

import gem
from examples.cookbook.gank_warning import COLUMNS, gank_warning, main
from gem.combat.log import CombatLogEntry, CombatLogType
from gem.results.models import VisibilityState as State

WINDOW_COLUMNS = [
    "match_id", "death_tick", "victim_id", "attacker_id", "observing_team", "start_tick",
    "first_damage_tick", "visible_ticks", "hidden_ticks", "unknown_ticks", "state_before_hit",
]  # fmt: skip
SIGHTING_COLUMNS = [
    "last_seen_x", "last_seen_y", "observed_tick", "age_ticks", "age_seconds",
    "hidden_since_tick", "hidden_seconds",
]  # fmt: skip

AXE = "npc_dota_hero_axe"
LINA = "npc_dota_hero_lina"
LION = "npc_dota_hero_lion"
HIT = CombatLogEntry(
    tick=860,
    log_type=CombatLogType.DAMAGE,
    target_name=AXE,
    target_is_hero=True,
    attacker_name=LINA,
    attacker_is_hero=True,
    value=50,
)
DEATH = CombatLogEntry(
    tick=1000,
    log_type=CombatLogType.DEATH,
    target_name=AXE,
    target_is_hero=True,
    attacker_name="npc_dota_badguys_tower1_top",
)


def _match(*events: CombatLogEntry) -> gem.ParsedMatch:
    return gem.ParsedMatch(
        match_id=42,
        game_end_tick=1200,
        game_clock=gem.GameClock(game_start_tick=0),
        players=[
            gem.ParsedPlayer(player_id=0, hero_name=AXE, team=2),
            gem.ParsedPlayer(player_id=5, hero_name=LINA, team=3),
            gem.ParsedPlayer(player_id=6, hero_name=LION, team=3),
        ],
        combat_log=list(events),
    )


def _lina(tick: int, state: State) -> gem.HeroVisibilityEvent:
    return gem.HeroVisibilityEvent(tick, 5, LINA, 50, 1, state, State.VISIBLE)


def test_shared_cutoff_excludes_hit_reveal_and_counts_only_unpaused_ticks() -> None:
    match = _match(
        replace(HIT, tick=449),
        HIT,
        replace(HIT, tick=890),
        DEATH,
        replace(HIT, tick=1000, attacker_name=LION),
        DEATH,
    )
    match.game_clock = gem.GameClock(pauses=[gem.GamePause(600, 700)])
    match.hero_visibility_events = [
        _lina(500, State.HIDDEN),
        _lina(635, State.VISIBLE),
        _lina(810, State.HIDDEN),
        _lina(860, State.VISIBLE),
    ]
    table = gank_warning(match)
    assert list(table.columns) == WINDOW_COLUMNS + SIGHTING_COLUMNS
    assert table[WINDOW_COLUMNS].values.tolist() == [
        [42, 1000, 0, 5, 2, 450, 860, 110, 150, 50, "hidden"],
        [42, 1000, 0, 6, 2, 450, 860, 0, 0, 310, "unknown"],
    ]
    assert table[SIGHTING_COLUMNS].isna().all().all()


def test_dire_observer_and_hit_on_tick_of_death() -> None:
    match = _match(
        replace(HIT, tick=1000, target_name=LINA, attacker_name=AXE),
        replace(DEATH, target_name=LINA),
    )
    match.hero_visibility_events = [
        gem.HeroVisibilityEvent(100, 0, AXE, 20, 1, State.HIDDEN, State.VISIBLE)
    ]
    assert gank_warning(match)[WINDOW_COLUMNS].values.tolist() == [
        [42, 1000, 5, 0, 3, 550, 1000, 450, 0, 0, "visible"]
    ]


def test_previous_death_and_reincarnation_limit_later_windows() -> None:
    match = _match(
        replace(HIT, tick=600, attacker_name=LION),
        replace(DEATH, tick=700, will_reincarnate=True),
        replace(DEATH, tick=700),
        HIT,
        DEATH,
        replace(HIT, tick=1030, attacker_name=LION),
        replace(DEATH, tick=1100),
    )
    assert gank_warning(match)[WINDOW_COLUMNS].values.tolist() == [
        [42, 1000, 0, 5, 2, 701, 860, 0, 0, 159, "unknown"],
        [42, 1100, 0, 6, 2, 1001, 1030, 0, 0, 29, "unknown"],
    ]


@pytest.mark.parametrize("first", [550, 580])
def test_zero_game_time_before_hit_has_no_pre_hit_state(first: int) -> None:
    match = _match(replace(HIT, tick=first), replace(DEATH, tick=1100))
    match.game_clock = gem.GameClock(pauses=[gem.GamePause(550, 650)])
    match.hero_visibility_events = [_lina(100, State.VISIBLE)]
    table = gank_warning(match)
    assert table[WINDOW_COLUMNS].values.tolist() == [[42, 1100, 0, 5, 2, 550, first, 0, 0, 0, None]]
    assert table[SIGHTING_COLUMNS].isna().all().all()


def test_only_direct_real_enemy_hero_damage_counts() -> None:
    match = _match(
        replace(HIT, attacker_name="npc_dota_warlock_golem_1", damage_source_name=LINA),
        replace(HIT, attacker_is_hero=False),
        replace(HIT, attacker_is_illusion=True),
        replace(HIT, target_is_illusion=True),
        replace(HIT, target_is_hero=False),
        replace(HIT, attacker_name=AXE),
        replace(HIT, attacker_team=2),
        replace(HIT, target_team=3),
        replace(HIT, value=0),
        replace(HIT, tick=549),
        replace(HIT, tick=1001),
        DEATH,
    )
    assert gank_warning(match).empty


@pytest.mark.parametrize("name", [AXE, LINA])
def test_ambiguous_hero_names_are_skipped(name: str) -> None:
    match = _match(HIT, DEATH)
    match.players.append(gem.ParsedPlayer(player_id=7, hero_name=name, team=3))
    assert gank_warning(match).empty


def test_illusion_deaths_and_missing_clock_yield_empty_tables() -> None:
    assert gank_warning(_match(HIT, replace(DEATH, target_is_illusion=True))).empty
    match = _match(HIT, DEATH)
    match.game_clock = None
    table = gank_warning(match)
    assert table.empty and list(table.columns) == COLUMNS
    assert table[SIGHTING_COLUMNS].dtypes.astype(str).tolist() == [
        "Float64",
        "Float64",
        "Int64",
        "Int64",
        "Float64",
        "Int64",
        "Float64",
    ]


def test_one_damage_counts_and_invalid_roster_slots_are_ignored() -> None:
    match = _match(replace(HIT, value=1), DEATH)
    assert gank_warning(match).attacker_id.tolist() == [5]
    match.players[1].player_id = 10
    assert gank_warning(match).empty


def test_cli_prints_results_and_empty_windows(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    matches = {"hit.dem": _match(HIT, DEATH), "empty.dem": _match(DEATH)}

    def parse(path: str, *, state: gem.StateConfig) -> gem.ParsedMatch:
        assert state == gem.StateConfig.from_layers("heroes", movement_hz=30)
        return matches[path]

    monkeypatch.setattr(gem, "parse", parse)
    main(["hit.dem", "empty.dem"])
    output = capsys.readouterr().out
    assert output.splitlines()[0].split() == COLUMNS
    fields = output.splitlines()[1].split()
    assert " ".join(fields[: len(WINDOW_COLUMNS)]) == "42 1000 0 5 2 550 860 0 0 310 unknown"
    assert fields[len(WINDOW_COLUMNS) :] == ["<NA>"] * len(SIGHTING_COLUMNS)
    assert output.endswith("No qualifying death windows.\n")


def test_gank_warning_requires_replay_paths() -> None:
    with pytest.raises(SystemExit, match="Usage: python examples/cookbook/gank_warning.py"):
        main([])


def test_early_death_clips_window_to_recording_start() -> None:
    match = _match(replace(HIT, tick=32), replace(DEATH, tick=42))
    match.hero_visibility_events = [_lina(0, State.HIDDEN)]
    assert gank_warning(match)[WINDOW_COLUMNS].values.tolist() == [
        [42, 42, 0, 5, 2, 0, 32, 0, 32, 0, "hidden"]
    ]


@pytest.mark.integration
@pytest.mark.slow
def test_cold_snap_reveal_on_first_hit_is_excluded(canonical_parsed_match: gem.ParsedMatch) -> None:
    # Invoker first appears to Radiant on the tick of Cold Snap damage.
    match = canonical_parsed_match
    assert gem.hero_visibility_at(match, player_id=6, observing_team=2, tick=62692) == State.VISIBLE
    table = gank_warning(match)
    rows = table[table.death_tick == 62858]
    assert rows[WINDOW_COLUMNS].values.tolist() == [
        [9097870389, 62858, 1, 6, 2, 62408, 62692, 0, 284, 0, "hidden"],
        [9097870389, 62858, 1, 8, 2, 62408, 62692, 114, 170, 0, "hidden"],
    ]
    assert rows[SIGHTING_COLUMNS].isna().all().all()


@pytest.mark.integration
@pytest.mark.slow
def test_last_seen_can_predate_window_but_excludes_cold_snap_reveal(
    canonical_movement_match: gem.ParsedMatch,
) -> None:
    table = gank_warning(canonical_movement_match)
    rows = table[table.death_tick == 62858]
    assert rows.attacker_id.tolist() == [6, 8]
    # Both ages end at 62691. Each last visible packet precedes the hidden bit by two ticks.
    assert rows[SIGHTING_COLUMNS].values.tolist() == [
        [
            10657.96875,
            20406.25,
            62362,
            329,
            pytest.approx(329 / 30),
            62364,
            pytest.approx(327 / 30),
        ],
        [
            11280.03125,
            19275.28125,
            62520,
            171,
            pytest.approx(171 / 30),
            62522,
            pytest.approx(169 / 30),
        ],
    ]
