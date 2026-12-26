"""Check per-player opportunities in scripts/_state_heroes.py."""

from __future__ import annotations

from dataclasses import replace
from types import SimpleNamespace

import pyarrow as pa
import pytest

import gem
from gem.extractors.draft import DraftEvent
from gem.results.models import VisibilityState
from scripts._state_heroes import CHECKS, HISTORIES, measure_heroes


@pytest.fixture
def match():
    # Rubick casts the same spell as Bex. A ban is not a pick.
    match = gem.ParsedMatch(match_id=9165334780)
    names = [
        "axe",
        "antimage",
        "bex",
        "tidehunter",
        "lina",
        "rubick",
        "sven",
        "razor",
        "pudge",
        "tiny",
    ]
    for p, name in zip(match.players, names, strict=True):
        p.hero_name = "npc_dota_hero_" + name
        p.hero_id = gem.catalog.hero_id(p.hero_name)
        p.team = 2 if p.player_id < 5 else 3
        match.draft.append(DraftEvent(1, p.player_id, p.hero_id, p.hero_name, True, p.team))
    match.draft.append(replace(match.draft[0], is_pick=False))
    match.players[2].ability_uses = {"bex_cosmic_horrors": 3}
    match.players[5].ability_uses = {"bex_cosmic_horrors": 1}
    return match


def test_hero_counts_follow_slots_and_observing_side(match, monkeypatch):
    ticks = []

    def at(self, *, tick, perspective="spectator"):
        if perspective == "spectator":
            ticks.append(tick)

        def player(slot):
            p = self.players[slot]
            seen = VisibilityState.VISIBLE if slot == 1 else VisibilityState.HIDDEN
            if perspective == "spectator":
                return SimpleNamespace(
                    hero_name=p.hero_name,
                    team=p.team,
                    radiant_visibility=seen if p.team == 3 else VisibilityState.VISIBLE,
                    dire_visibility=seen if p.team == 2 else VisibilityState.VISIBLE,
                    position=(0, 0),
                    hp=0,
                    mana=0,
                    inventory=(),
                    cooldowns=(),
                    active_modifiers=(),
                    ability_levels={"example": 1},
                    movement=None,
                )
            assert perspective == ("dire" if p.team == 2 else "radiant")
            return SimpleNamespace(
                visibility=seen,
                current=(0, 0) if slot in (1, 5) else None,
                last_seen=None if slot == 1 else (0, 0),
            )

        return SimpleNamespace(
            player=player, hero=lambda alias: player(gem.find_player(self, alias).player_id)
        )

    monkeypatch.setattr(gem.ParsedMatch, "at", at)
    tables = {"state_" + name: pa.table({"player_id": [2, 5, 2]}) for name in HISTORIES}
    rows = measure_heroes(match, tables, 100, 500)
    assert ticks == list(range(100, 501, 10))
    bex = rows["npc_dota_hero_bex"]
    assert bex["alias_checks"] == 82 and bex["alias_failures"] == 0
    assert bex["casts"] == 3
    assert rows["npc_dota_hero_rubick"]["casts"] == 1
    assert rows["npc_dota_hero_axe"]["casts"] == 0
    assert rows["npc_dota_hero_axe"]["heroes"] == 0
    assert rows["npc_dota_hero_antimage"]["current"] == CHECKS
    assert rows["npc_dota_hero_antimage"]["hidden_current"] == 0
    assert rows["npc_dota_hero_rubick"]["hidden_current"] == CHECKS
    assert bex["heroes"] == bex["modifiers"] == 2
    assert bex["hidden"] == bex["last_seen"] == CHECKS
    assert bex["movement"] == bex["hidden_current"] == 0
    assert bex["hp"] == bex["mana"] == bex["active_modifiers"] == CHECKS


@pytest.mark.parametrize("problem", ["slot", "ban", "catalog", "team"])
def test_invalid_roster_fails_before_sampling(match, problem):
    bex = match.players[2]
    if problem == "slot":
        bex.player_id = 5
    elif problem == "ban":
        match.draft[2] = replace(match.draft[2], is_pick=False)
    elif problem == "team":
        bex.team = 3
    else:
        bex.hero_id = 999
        match.draft[2] = replace(match.draft[2], hero_id=999)
    with pytest.raises(ValueError, match="Match 9165334780"):
        measure_heroes(match, {}, 100, 500)


@pytest.mark.parametrize("problem", ["wrong hero", "missing team view", "inconsistent visibility"])
def test_sample_rejects_wrong_identity_or_visibility(match, monkeypatch, problem):
    hero = SimpleNamespace(
        hero_name="npc_dota_hero_axe",
        team=2,
        position=None,
        hp=0,
        mana=0,
        inventory=None,
        cooldowns=None,
        active_modifiers=None,
        ability_levels={},
        movement=None,
        dire_visibility=VisibilityState.HIDDEN,
    )

    def at(self, *, tick, perspective="spectator"):
        if perspective == "spectator":
            value = None if problem == "wrong hero" else hero
        else:
            value = (
                None
                if problem == "missing team view"
                else SimpleNamespace(visibility=VisibilityState.VISIBLE)
            )
        return SimpleNamespace(player=lambda slot: value)

    monkeypatch.setattr(gem.ParsedMatch, "at", at)
    tables = {"state_" + name: pa.table({"player_id": [0]}) for name in HISTORIES}
    with pytest.raises(ValueError, match=f"{problem} at tick 100 in slot 0"):
        measure_heroes(match, tables, 100, 500)


def test_unresolved_id_is_invalid_even_if_catalog_and_draft_agree(match, monkeypatch):
    bex = match.players[2]
    monkeypatch.setitem(gem.catalog.HEROES[bex.hero_name], "id", 0)
    bex.hero_id = 0
    match.draft[2] = replace(match.draft[2], hero_id=0)
    with pytest.raises(ValueError, match="unknown hero in slot 2"):
        measure_heroes(match, {}, 100, 500)
