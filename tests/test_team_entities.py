"""Test anonymous NPC observations at the team query boundary.

References: dotabuff/manta entity.go, Clarity Entities.java and OpenDota Wards.java.
"""

from __future__ import annotations

from dataclasses import FrozenInstanceError, fields, replace
from types import SimpleNamespace
from typing import Literal

import pytest

import gem
from gem import TeamEntityState as Entity, VisibilityState as State

VISIBLE, HIDDEN, UNKNOWN = State.VISIBLE, State.HIDDEN, State.UNKNOWN
_WARD = gem.EntityVisibilityEvent(
    0, 42, 7, "CDOTA_NPC_Observer_Ward", "npc_dota_ward_base", 3, True, VISIBLE, HIDDEN
)


def _match(*events: gem.EntityVisibilityEvent) -> gem.ParsedMatch:
    match = gem.ParsedMatch(game_end_tick=200, entity_visibility_events=list(events))
    match._state_index = SimpleNamespace(layers=("heroes",), export_config=(None,))
    return match


def _rows(
    match: gem.ParsedMatch, tick: int, side: Literal["radiant", "dire"] = "radiant"
) -> tuple[Entity, ...]:
    rows = match.at(tick=tick, perspective=side, include_entities=True).visible_entities
    assert isinstance(rows, tuple)
    return rows


def test_entities_are_opt_in_and_anonymous() -> None:
    match = _match(_WARD)
    original = gem.to_json(match)
    assert _rows(_match(), 0) == ()
    assert _rows(match, 0, "dire") == ()
    (row,) = _rows(match, 0)
    assert row == Entity("observer_ward", 3, 0)
    assert (
        {f.name for f in fields(row)}
        == set(row.__slots__)
        == {"kind", "team", "visible_since_tick"}
    )
    assert not hasattr(row, "__dict__")
    with pytest.raises(FrozenInstanceError):
        row.team = 2
    assert match.at(tick=0, perspective="radiant").visible_entities is None
    assert gem.to_json(match) == original


def test_entities_require_explicit_team_and_boolean() -> None:
    with pytest.raises(ValueError, match="include_entities"):
        _match().at(tick=0, include_entities=True)
    for invalid in (None, 0, 1, "yes"):
        with pytest.raises(TypeError, match="include_entities"):
            _match().at(tick=0, perspective="dire", include_entities=invalid)


def test_invalid_event_ticks_are_checked_only_on_opt_in() -> None:
    class ReplayTick(int):
        pass

    for tick in (-1, True, ReplayTick(4)):
        match = _match(replace(_WARD, tick=tick))
        assert match.at(tick=5, perspective="dire").visible_entities is None
        with pytest.raises(ValueError, match="tick"):
            _rows(match, 5)


@pytest.mark.parametrize(
    ("network_class", "kind"),
    [
        ("CDOTA_BaseNPC_Creep", "creep"),
        ("CDOTA_BaseNPC_Creep_Lane", "lane_creep"),
        ("CDOTA_BaseNPC_Creep_Siege", "siege_creep"),
        ("CDOTA_BaseNPC_Creep_Neutral", "neutral_creep"),
        ("CDOTA_Unit_Courier", "courier"),
        ("CDOTA_NPC_Observer_Ward_TrueSight", "sentry_ward"),
        ("CDOTA_BaseNPC_Tower", "tower"),
        ("CDOTA_BaseNPC_Barracks", "barracks"),
        ("CDOTA_BaseNPC_Fort", "ancient"),
        ("CDOTA_BaseNPC_Watch_Tower", "outpost"),
        ("CDOTA_Unit_Fountain", "fountain"),
        ("CDOTA_Unit_Roshan", "roshan"),
        ("CDOTA_Unit_Miniboss", "tormentor"),
        ("CDOTA_Unit_Hero_Beastmaster_Boar", "summon"),
        ("CDOTA_Unit_Brewmaster_PrimalEarth", "split"),
    ],
)
def test_category_comes_from_network_class_only(network_class: str, kind: str) -> None:
    assert _rows(_match(replace(_WARD, class_name=network_class, team=4)), 0) == (
        Entity(kind, 4, 0),
    )


def test_hidden_activity_other_team_bits_and_future_do_not_affect_view() -> None:
    reveal = replace(_WARD, tick=5)
    original = _match(reveal)
    changed = _match(
        replace(_WARD, radiant_state=HIDDEN, dire_state=VISIBLE, team=2),
        reveal,
        replace(_WARD, tick=6, npc_name="private", dire_state=VISIBLE),
        replace(_WARD, tick=6, entity_index=10, class_name="CDOTA_BaseNPC"),
        replace(_WARD, tick=6, entity_index=11, class_name="CDOTA_Unit_Hero_Axe"),
        replace(_WARD, tick=6, entity_index=12, class_name="CDOTA_NPC_Observer_Ward_Fake"),
        replace(_WARD, tick=7, entity_index=13, radiant_state=UNKNOWN),
        replace(_WARD, tick=8, entity_index=14, radiant_state=HIDDEN, team=2),
        replace(_WARD, tick=10, active=False),
    )
    assert _rows(changed, 10) == ()
    for tick in (0, 4, 5, 9):
        expected = original.at(tick=tick, perspective="radiant", include_entities=True)
        assert changed.at(tick=tick, perspective="radiant", include_entities=True) == expected


def test_public_order_and_multiplicity_do_not_depend_on_handles() -> None:
    events = [
        _WARD,
        replace(_WARD, tick=1, entity_index=7, team=None),
        replace(_WARD, tick=1, entity_index=8, team=99),
        replace(_WARD, tick=2, entity_index=9, team=2),
        replace(_WARD, tick=3, entity_index=2),
        replace(_WARD, tick=4, entity_index=10, class_name="CDOTA_Unit_Courier"),
    ]
    expected = (
        Entity("courier", 3, 4),
        Entity("observer_ward", None, 1),
        Entity("observer_ward", None, 1),
        Entity("observer_ward", 2, 2),
        Entity("observer_ward", 3, 0),
        Entity("observer_ward", 3, 3),
    )
    assert _rows(_match(*events), 4) == expected
    remapped = [replace(e, entity_index=100 - e.entity_index) for e in events]
    assert _rows(_match(*remapped), 4) == expected


def test_identical_observations_cannot_be_tracked_by_object_identity() -> None:
    # Real event ticks above the small-int cache may be independently allocated.
    match = _match(
        replace(_WARD, tick=int("1000")),
        replace(_WARD, tick=int("1000"), entity_index=43),
        replace(_WARD, tick=1001, radiant_state=HIDDEN),
    )
    match.game_end_tick = 1001
    a, b = _rows(match, 1000)
    (remaining,) = _rows(match, 1001)
    assert a == b == remaining
    assert remaining is not a and remaining is not b
    assert a.visible_since_tick is b.visible_since_tick


def test_packet_final_state_and_serial_reuse() -> None:
    new = replace(_WARD, tick=3, entity_serial=1)
    match = _match(
        _WARD,
        replace(_WARD, tick=1, radiant_state=HIDDEN),
        replace(_WARD, tick=1, team=2),
        new,
        replace(_WARD, tick=3, active=False),
        replace(_WARD, tick=4, active=False),
        replace(new, tick=5, class_name="CDOTA_Unit_Courier"),
        replace(new, tick=6, class_name="CDOTA_BaseNPC"),
    )
    assert _rows(match, 1) == (Entity("observer_ward", 2, 0),)
    assert _rows(match, 3) == _rows(match, 4) == (Entity("observer_ward", 3, 3),)
    assert _rows(match, 5) == (Entity("courier", 3, 5),)
    assert _rows(match, 6) == ()


def test_hidden_replacement_without_terminal_clears_previous_observation() -> None:
    new = replace(_WARD, tick=2, entity_serial=8, radiant_state=HIDDEN)
    match = _match(_WARD, new, replace(new, tick=3, radiant_state=VISIBLE))
    assert _rows(match, 2) == ()
    assert _rows(match, 3) == (Entity("observer_ward", 3, 3),)


@pytest.mark.parametrize("end", [0, 65, 200])
def test_reveals_and_random_access_across_recording_boundaries(end: int) -> None:
    events = [
        replace(_WARD, tick=t, radiant_state=(VISIBLE, HIDDEN, VISIBLE, UNKNOWN)[t % 4])
        for t in range(201)
    ]
    tower = replace(_WARD, entity_index=43, class_name="CDOTA_BaseNPC_Tower")
    match = _match(tower, *reversed(events))
    if end < match.game_end_tick:
        match.truncated_at_tick = end
    assert _rows(match, end + 1) == ()
    for tick in range(end, -1, -1):
        wards = (Entity("observer_ward", 3, tick),) if tick % 2 == 0 else ()
        assert _rows(match, tick) == (*wards, Entity("tower", 3, 0))


@pytest.mark.integration
@pytest.mark.slow
def test_dire_ward_revealed_briefly_to_radiant(canonical_movement_match: gem.ParsedMatch) -> None:
    match = canonical_movement_match

    def dire_wards(tick: int, side: Literal["radiant", "dire"]) -> list[int]:
        return [
            row.visible_since_tick
            for row in _rows(match, tick, side)
            if row.kind == "observer_ward" and row.team == 3
        ]

    assert dire_wards(37053, "radiant") == []
    assert dire_wards(37054, "radiant") == [37054]
    assert dire_wards(37099, "radiant") == [37054]
    assert dire_wards(37100, "radiant") == []
    assert dire_wards(37100, "dire") == [26254, 36614]
    assert dire_wards(37114, "dire") == [36614, 37106]


@pytest.mark.parametrize("side,team", [("radiant", 2), ("dire", 3)])
def test_bex_requires_live_packet_evidence_and_stays_anonymous(
    side: Literal["radiant", "dire"], team: int
) -> None:
    # Neither the shared network class nor a spectator name proves a live summon.
    raw = [
        replace(
            _WARD,
            entity_index=i,
            class_name=network,
            npc_name=name,
            dire_state=VISIBLE,
        )
        for i, (network, name) in enumerate(
            [
                ("CDOTA_Unit_Bex_CosmicHorror", "npc_dota_bex_cosmic_horror_lesser"),
                ("CDOTA_BaseNPC_Additive", "npc_dota_bex_tendril"),
                ("CDOTA_BaseNPC_Additive", "npc_dota_invisible_vision_source"),
            ]
        )
    ]
    match = _match(*raw)
    assert _rows(match, 10, side) == ()

    seen = []

    def visible_summons(observer: int, tick: int) -> list[tuple[int, int]]:
        seen.append((observer, tick))
        return [(2, 5), (3, 8)] if tick == 10 else []

    match = _match(
        *raw, replace(_WARD, class_name="CDOTA_BaseNPC_Warlock_Golem", tick=8, dire_state=VISIBLE)
    )
    match._state_index.visible_summons = visible_summons
    assert match.at(tick=10, perspective=side).visible_entities is None
    assert not seen
    assert _rows(match, 10, side) == (
        Entity("summon", 2, 5),
        Entity("summon", 3, 8),
        Entity("summon", 3, 8),
    )
    assert seen == [(team, 10)]
    assert _rows(match, 9, side) == (Entity("summon", 3, 8),)
    assert _rows(match, 201, side) == ()
    assert seen[-1] == (team, 9)


def test_native_and_class_based_summons_cannot_be_told_apart_by_identity() -> None:
    match = _match(replace(_WARD, class_name="CDOTA_BaseNPC_Warlock_Golem", tick=int("1000")))
    match.game_end_tick = 1100
    match._state_index.visible_summons = lambda _team, t: [(3, int("1000"))] if t == 1000 else []
    one, two = _rows(match, 1000)
    (later,) = _rows(match, 1001)
    assert one == two == later
    assert one.kind is two.kind
    assert one.visible_since_tick is two.visible_since_tick
    assert later.visible_since_tick is not one.visible_since_tick
