"""Test team combat observations at the public query boundary.

References: manta dota_shared_enums.proto, Clarity S2CombatLogEntry.java and OpenDota Parse.java.
"""

from __future__ import annotations

from dataclasses import FrozenInstanceError, fields, replace
from types import SimpleNamespace
from typing import Literal

import pytest

import gem
from gem import VisibilityState as State
from gem.combat.log import CombatLogEntry, CombatLogSource as Source, CombatLogType as Kind

_AXE = gem.HeroVisibilityEvent(2, 5, "npc_dota_hero_axe", 42, 1, State.VISIBLE, State.VISIBLE)
_USE = CombatLogEntry(
    tick=3,
    log_type=Kind.ITEM,
    source=Source.S2_DIRECT,
    visible_radiant=True,
    attacker_name=_AXE.hero_name,
    attacker_is_hero=True,
    attacker_is_hero_present=True,
    attacker_is_illusion_present=True,
    inflictor_name="item_blink",
)


def _match(
    *entries: CombatLogEntry, heroes: tuple[gem.HeroVisibilityEvent, ...] = (_AXE,)
) -> gem.ParsedMatch:
    match = gem.ParsedMatch(
        game_end_tick=10, combat_log=list(entries), hero_visibility_events=list(heroes)
    )
    match._state_index = SimpleNamespace(layers=("heroes",), export_config=(None,))
    return match


def _view(
    match: gem.ParsedMatch, tick: int = 3, side: Literal["radiant", "dire"] = "radiant"
) -> gem.TeamGameState:
    return match.at(tick=tick, perspective=side, include_combat=True)


def test_combat_requires_team_boolean_and_hero_history() -> None:
    with pytest.raises(ValueError, match="include_combat"):
        _match().at(tick=0, include_combat=True)
    for invalid in (None, 0, 1, "yes"):
        with pytest.raises(TypeError, match="include_combat"):
            _match().at(tick=0, perspective="dire", include_combat=invalid)
    with pytest.raises(RuntimeError, match="state"):
        _view(gem.ParsedMatch())
    match = _match()
    match._state_index = SimpleNamespace(layers=("couriers",))
    with pytest.raises(RuntimeError, match="heroes"):
        _view(match)


def test_combat_is_opt_in_and_exposes_only_frozen_observations() -> None:
    match = _match(_USE)
    original = gem.to_json(match)
    empty = _view(_match())
    assert empty.combat_events == empty.known_enemy_items == ()
    view = _view(match)
    (event,) = view.combat_events
    (item,) = view.known_enemy_items
    assert event == gem.TeamCombatEvent(3, "ITEM", 1)
    assert type(event.kind) is str
    assert item == gem.EnemyItemKnowledge(5, "item_blink", 3, 3, 1)
    for row, allowed in [
        (event, {"tick", "kind", "count"}),
        (
            item,
            {
                "matched_player_id",
                "item_name",
                "first_observed_tick",
                "last_observed_tick",
                "observed_uses",
            },
        ),
    ]:
        assert {field.name for field in fields(row)} == set(row.__slots__) == allowed
        assert not hasattr(row, "__dict__")
        with pytest.raises(FrozenInstanceError):
            setattr(row, fields(row)[0].name, None)
    default = match.at(tick=3, perspective="radiant")
    assert default.combat_events is default.known_enemy_items is None
    assert view.visible_entities is None
    both = match.at(tick=3, perspective="radiant", include_combat=True, include_entities=True)
    assert both == replace(view, visible_entities=())
    assert gem.to_json(match) == original


@pytest.mark.parametrize("tick", [-1, True])
def test_invalid_combat_tick_only_affects_the_observing_side_on_opt_in(tick: int) -> None:
    match = _match(replace(_USE, tick=tick))
    assert match.at(tick=3, perspective="radiant").combat_events is None
    assert _view(match, side="dire").combat_events == ()
    with pytest.raises(ValueError, match="tick"):
        _view(match)


def test_only_supported_direct_events_count_at_their_exact_tick() -> None:
    entries = [replace(_USE, log_type=kind) for kind in Kind]
    match = _match(*entries, replace(_USE, log_type=Kind.DAMAGE), replace(_USE, tick=4))
    assert _view(match).combat_events == (
        gem.TeamCombatEvent(3, "ABILITY", 1),
        gem.TeamCombatEvent(3, "DAMAGE", 2),
        gem.TeamCombatEvent(3, "DEATH", 1),
        gem.TeamCombatEvent(3, "HEAL", 1),
        gem.TeamCombatEvent(3, "ITEM", 1),
        gem.TeamCombatEvent(3, "MODIFIER_ADD", 1),
        gem.TeamCombatEvent(3, "MODIFIER_REMOVE", 1),
    )
    assert _view(match).known_enemy_items == (gem.EnemyItemKnowledge(5, "item_blink", 3, 3, 1),)
    assert _view(match, 2).combat_events == _view(match, 5).combat_events == ()


def test_private_payload_other_team_flags_and_future_cannot_change_the_view() -> None:
    hidden = replace(_AXE, player_id=7, entity_index=43, radiant_state=State.HIDDEN)
    original = _match(_USE, heroes=(_AXE, hidden))
    changed = _match(
        replace(_USE, target_name="private", location_x=100, value=99, visible_dire=True),
        *(
            replace(_USE, source=s)
            for s in (Source.UNKNOWN, Source.S1_GAME_EVENT, Source.S2_BULK, "s2_direct")
        ),
        *(replace(_USE, visible_radiant=v, visible_dire=True) for v in (False, None, 1)),
        replace(_USE, log_type="ITEM"),
        replace(_USE, tick=4, inflictor_name="item_tango"),
        heroes=(
            _AXE,
            replace(hidden, hero_name="npc_dota_hero_lina"),
            replace(hidden, tick=4, radiant_state=State.VISIBLE),
        ),
    )
    changed.players = [gem.ParsedPlayer(7, hero_name=_AXE.hero_name, final_items={0: "item_tango"})]
    assert _view(changed, side="dire").combat_events == (gem.TeamCombatEvent(3, "ITEM", 4),)
    assert _view(changed) == _view(original)
    assert _view(original).known_enemy_items == (gem.EnemyItemKnowledge(5, "item_blink", 3, 3, 1),)


@pytest.mark.parametrize(
    ("field", "value"),
    [
        ("attacker_is_hero_present", False),
        ("attacker_is_illusion_present", False),
        ("attacker_is_hero_present", 1),
        ("attacker_is_illusion_present", 1),
        ("attacker_is_hero", False),
        ("attacker_is_illusion", True),
        ("attacker_is_hero", 1),
        ("attacker_is_illusion", 0),
        ("attacker_team", 2),
        ("attacker_team", 3.0),
        ("attacker_team", 4),
        ("attacker_name", "Axe"),
        ("attacker_name", "npc_dota_hero_lina"),
        ("inflictor_name", "blink"),
        ("inflictor_name", None),
        ("inflictor_name", "fake_blink"),
        ("inflictor_name", "item_private"),
    ],
)
def test_uncorroborated_item_uses_stay_anonymous(field: str, value: object) -> None:
    use = replace(
        _USE, damage_source_name=_AXE.hero_name, value_name="item_blink", **{field: value}
    )
    view = _view(_match(use))
    assert view.combat_events == (gem.TeamCombatEvent(3, "ITEM", 1),)
    assert view.known_enemy_items == ()


def test_name_must_uniquely_match_a_visible_enemy_from_the_catalog() -> None:
    for heroes in (
        (),
        (replace(_AXE, radiant_state=State.UNKNOWN),),
        (replace(_AXE, player_id=4),),
        (_AXE, replace(_AXE, player_id=9, entity_index=43)),
        (_AXE, replace(_AXE, player_id=4, entity_index=43)),
        (replace(_AXE, hero_name="npc_dota_hero_private"),),
    ):
        use = replace(_USE, attacker_name=heroes[0].hero_name) if heroes else _USE
        assert _view(_match(use, heroes=heroes)).known_enemy_items == ()


def test_history_uses_packet_final_visibility_at_each_use_even_when_queried_backwards() -> None:
    hidden = replace(_AXE, tick=3, radiant_state=State.HIDDEN)
    match = _match(
        *(replace(_USE, tick=t) for t in (8, 6, 5, 5, 4, 3, 1)),
        replace(_USE, tick=4, inflictor_name="item_tango", attacker_team=3),
        heroes=(
            _AXE,
            hidden,
            replace(hidden, tick=4),
            replace(_AXE, tick=4),
            replace(hidden, tick=6),
            replace(_AXE, tick=8, entity_serial=2, hero_name="npc_dota_hero_lina"),
        ),
    )
    tango = gem.EnemyItemKnowledge(5, "item_tango", 4, 4, 1)
    for tick in (10, 8, 6, 5):
        assert _view(match, tick).known_enemy_items == (
            gem.EnemyItemKnowledge(5, "item_blink", 4, 5, 3),
            tango,
        )
    assert _view(match, 4).known_enemy_items == (
        gem.EnemyItemKnowledge(5, "item_blink", 4, 4, 1),
        tango,
    )
    assert _view(match, 3).known_enemy_items == ()


@pytest.mark.parametrize("end", [0, 3, 10])
def test_dire_knowledge_stops_at_inclusive_recording_end(end: int) -> None:
    use = replace(_USE, tick=end, visible_dire=True, visible_radiant=False, attacker_team=2)
    match = _match(use, replace(use, tick=end + 1), heroes=(replace(_AXE, player_id=0, tick=0),))
    if end < match.game_end_tick:
        match.truncated_at_tick = end
    assert _view(match, end, "dire").known_enemy_items == (
        gem.EnemyItemKnowledge(0, "item_blink", end, end, 1),
    )
    past = _view(match, end + 1, "dire")
    assert past.combat_events == past.known_enemy_items == ()


@pytest.mark.integration
@pytest.mark.slow
def test_radiant_remembers_visible_tangos_but_no_hidden_treads_use(
    canonical_movement_match: gem.ParsedMatch,
) -> None:
    match = canonical_movement_match
    assert _view(match, 62692).combat_events == (
        gem.TeamCombatEvent(62692, "ABILITY", 1),
        gem.TeamCombatEvent(62692, "DAMAGE", 1),
        gem.TeamCombatEvent(62692, "MODIFIER_ADD", 2),
    )
    hidden = _view(match, 49388)
    assert hidden.player(5).visibility is State.HIDDEN
    assert gem.TeamCombatEvent(49388, "ITEM", 1) in hidden.combat_events
    assert hidden.known_enemy_items == _view(match, 49387).known_enemy_items
    assert (
        gem.EnemyItemKnowledge(9, "item_tango", 27848, 29176, 2)
        in _view(match, 29176).known_enemy_items
    )
    first = gem.EnemyItemKnowledge(9, "item_tango", 27848, 27848, 1)
    assert _view(match, 28088).known_enemy_items == (
        gem.EnemyItemKnowledge(6, "item_tango", 28088, 28088, 1),
        first,
    )
    assert _view(match, 27848).known_enemy_items == (first,)
    assert _view(match, 27847).known_enemy_items == ()
