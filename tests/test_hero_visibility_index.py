"""Team-specific projections of gem-core's canonical visibility events."""

from __future__ import annotations

import pytest

import gem
from gem import HeroVisibilityInterval as Span, VisibilityState as State

VISIBLE, HIDDEN, UNKNOWN = State.VISIBLE, State.HIDDEN, State.UNKNOWN


def _event(
    tick: int,
    radiant: State,
    dire: State = HIDDEN,
    *,
    index: int = 10,
    serial: int = 1,
    slot: int = 9,
) -> gem.HeroVisibilityEvent:
    return gem.HeroVisibilityEvent(tick, slot, "hero", index, serial, radiant, dire)


def _index(*events: gem.HeroVisibilityEvent, team: int = 2) -> gem.HeroVisibilityIndex:
    match = gem.ParsedMatch(game_end_tick=20, hero_visibility_events=list(events))
    return gem.HeroVisibilityIndex(match, observing_team=team)


def test_queries_use_last_record_at_tick_and_clip_to_recording() -> None:
    match = gem.ParsedMatch(
        game_end_tick=20,
        post_game_tick=13,
        hero_visibility_events=[
            _event(12, UNKNOWN),
            _event(4, VISIBLE),
            _event(12, HIDDEN, serial=2),
            _event(8, UNKNOWN),
            _event(21, VISIBLE),
        ],
    )
    index = gem.HeroVisibilityIndex(match, observing_team=2)
    assert index.observing_team == 2
    for tick in range(21):
        assert index.at(player_id=9, tick=tick) is gem.hero_visibility_at(
            match, player_id=9, tick=tick, observing_team=2
        )
    match.hero_visibility_events.clear()
    assert index.intervals(player_id=9, start_tick=2, end_tick=25) == (
        Span(2, 4, UNKNOWN),
        Span(4, 8, VISIBLE),
        Span(8, 12, UNKNOWN),
        Span(12, 21, HIDDEN),
        Span(21, 25, UNKNOWN),
    )
    assert index.at(player_id=9, tick=21) is UNKNOWN
    assert index.intervals(player_id=9, start_tick=5, end_tick=8) == (Span(5, 8, VISIBLE),)
    assert index.intervals(player_id=9, start_tick=8, end_tick=8) == ()
    assert index.intervals(player_id=0, start_tick=0, end_tick=10**12) == (
        Span(0, 10**12, UNKNOWN),
    )


def test_transitions_one_tick_after_start_and_on_final_tick() -> None:
    index = _index(_event(1, HIDDEN), _event(4, UNKNOWN), _event(20, VISIBLE))
    assert index.intervals(player_id=9, start_tick=0, end_tick=22) == (
        Span(0, 1, UNKNOWN),
        Span(1, 4, HIDDEN),
        Span(4, 20, UNKNOWN),
        Span(20, 21, VISIBLE),
        Span(21, 22, UNKNOWN),
    )


def test_other_team_changes_and_hidden_replacements_do_not_create_boundaries() -> None:
    events = (
        _event(0, HIDDEN, VISIBLE),
        _event(2, HIDDEN, HIDDEN),
        _event(4, UNKNOWN, UNKNOWN),
        _event(4, HIDDEN, VISIBLE, serial=2),
    )
    assert _index(*events).intervals(player_id=9, start_tick=0, end_tick=7) == (Span(0, 7, HIDDEN),)
    dire = _index(*events, team=3)
    assert dire.observing_team == 3
    assert dire.intervals(player_id=9, start_tick=0, end_tick=7) == (
        Span(0, 2, VISIBLE),
        Span(2, 4, HIDDEN),
        Span(4, 7, VISIBLE),
    )


@pytest.mark.parametrize(("index", "serial"), [(10, 2), (11, 1)])
def test_visible_identity_change_splits_even_without_a_gap(index: int, serial: int) -> None:
    timeline = _index(
        _event(0, VISIBLE),
        _event(2, VISIBLE, VISIBLE),
        _event(5, UNKNOWN, UNKNOWN),
        _event(5, VISIBLE, index=index, serial=serial),
    )
    assert timeline.intervals(player_id=9, start_tick=0, end_tick=6) == (
        Span(0, 5, VISIBLE),
        Span(5, 6, VISIBLE),
    )


@pytest.mark.parametrize(("end", "cut"), [(10, 5), (5, 10), (5, 5)])
def test_partial_recording_uses_earliest_end(end: int, cut: int) -> None:
    match = gem.ParsedMatch(
        game_end_tick=end,
        truncated_at_tick=cut,
        hero_visibility_events=[_event(0, VISIBLE), _event(6, HIDDEN)],
    )
    index = gem.HeroVisibilityIndex(match, observing_team=2)
    assert index.at(player_id=9, tick=5) is VISIBLE
    assert index.at(player_id=9, tick=6) is UNKNOWN


@pytest.mark.parametrize("team", [1, 4, True, 2.0, "2"])
def test_reject_invalid_team(team: int) -> None:
    with pytest.raises(ValueError, match="observing_team"):
        _index(team=team)


@pytest.mark.parametrize("slot", [-1, 10, True, 1.0])
def test_reject_invalid_slot(slot: int) -> None:
    index = _index()
    with pytest.raises(ValueError, match="player_id"):
        index.at(player_id=slot, tick=0)
    with pytest.raises(ValueError, match="player_id"):
        index.intervals(player_id=slot, start_tick=0, end_tick=0)
    with pytest.raises(ValueError, match="player_id"):
        _index(_event(0, HIDDEN, slot=slot))


@pytest.mark.parametrize("tick", [-1, False, 0.5])
def test_reject_invalid_tick(tick: int) -> None:
    index = _index()
    with pytest.raises(ValueError, match="tick"):
        index.at(player_id=0, tick=tick)
    with pytest.raises(ValueError, match="start_tick"):
        index.intervals(player_id=0, start_tick=tick, end_tick=1)
    with pytest.raises(ValueError, match="end_tick"):
        index.intervals(player_id=0, start_tick=0, end_tick=tick)
    with pytest.raises(ValueError, match="event.tick"):
        _index(_event(tick, UNKNOWN))


def test_reject_reversed_window() -> None:
    with pytest.raises(ValueError, match="end_tick"):
        _index().intervals(player_id=0, start_tick=1, end_tick=0)


@pytest.mark.integration
@pytest.mark.slow
def test_ringmaster_briefly_visible_to_dire(canonical_parsed_match: gem.ParsedMatch) -> None:
    match = canonical_parsed_match
    assert match.match_id == 9097870389
    dire = gem.HeroVisibilityIndex(match, observing_team=3)
    radiant = gem.HeroVisibilityIndex(match, observing_team=2)
    assert dire.intervals(player_id=0, start_tick=27452, end_tick=27460) == (
        Span(27452, 27454, HIDDEN),
        Span(27454, 27458, VISIBLE),
        Span(27458, 27460, HIDDEN),
    )
    assert radiant.intervals(player_id=0, start_tick=27452, end_tick=27460) == (
        Span(27452, 27460, VISIBLE),
    )
