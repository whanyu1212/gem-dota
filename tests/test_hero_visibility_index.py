"""Team-specific projections of gem-core's canonical visibility events."""

from __future__ import annotations

from pathlib import Path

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


class _Movement:
    """Stand in for the extension boundary with one stationary visible sample."""

    export_config = (5,)
    layers = ("heroes",)

    def hero_observation(
        self, player: int, identity: tuple[int, int], start: int, through: int
    ) -> tuple[int, tuple[float, float]] | None:
        assert player == 9
        if identity != (10, 1):
            return None
        # The second position must never be read for a hidden query.
        for tick, xy in [(15, (99.0, 99.0)), (8, (12.0, 34.0))]:
            if start <= tick <= through:
                return tick, xy
        return None


def _tracked(*events: gem.HeroVisibilityEvent) -> gem.ParsedMatch:
    match = gem.ParsedMatch(game_end_tick=50, hero_visibility_events=list(events))
    match._state_index = _Movement()
    return match


def test_last_seen_freezes_at_exit_and_times_pauses_from_each_boundary() -> None:
    match = _tracked(_event(2, VISIBLE), _event(10, HIDDEN), _event(12, HIDDEN, VISIBLE, serial=2))
    clock = gem.GameClock(
        pauses=[gem.GamePause(2, 4), gem.GamePause(9, 11), gem.GamePause(14, None)]
    )
    match.game_clock = clock
    index = gem.HeroVisibilityIndex(match, observing_team=2)
    clock.pauses.clear()
    match.hero_visibility_events.clear()
    assert index.movement_hz == 5
    assert index.last_seen(player_id=9, tick=7) is None
    assert index.last_seen(player_id=9, tick=8) == gem.HeroSighting(
        (12.0, 34.0), 8, 0, 0.0, None, None
    )
    assert index.last_seen(player_id=9, tick=10) == gem.HeroSighting(
        (12.0, 34.0), 8, 2, 1 / 30, 10, 0.0
    )
    assert index.last_seen(player_id=9, tick=50) == gem.HeroSighting(
        (12.0, 34.0), 8, 42, 4 / 30, 10, 3 / 30
    )
    assert index.last_seen(player_id=9, tick=51) is None


def test_first_exit_remembers_a_hero_visible_from_tick_zero() -> None:
    match = _tracked(_event(0, VISIBLE), _event(10, HIDDEN))
    radiant = gem.HeroVisibilityIndex(match, observing_team=2)
    dire = gem.HeroVisibilityIndex(match, observing_team=3)
    assert radiant.last_seen(player_id=9, tick=15) == gem.HeroSighting(
        (12.0, 34.0), 8, 7, None, 10, None
    )
    assert dire.last_seen(player_id=9, tick=15) is None


def test_missing_clock_keeps_ticks_and_reveal_requires_a_new_sample() -> None:
    match = _tracked(_event(2, VISIBLE), _event(10, HIDDEN), _event(14, VISIBLE))
    index = gem.HeroVisibilityIndex(match, observing_team=2)
    assert index.last_seen(player_id=9, tick=12) == gem.HeroSighting(
        (12.0, 34.0), 8, 4, None, 10, None
    )
    assert index.last_seen(player_id=9, tick=14) is None
    assert index.last_seen(player_id=9, tick=15) == gem.HeroSighting(
        (99.0, 99.0), 15, 0, None, None, None
    )


def test_observations_stop_at_unknown_and_visible_identity_changes() -> None:
    match = _tracked(
        _event(0, HIDDEN),
        _event(4, VISIBLE),
        _event(9, UNKNOWN),
        _event(10, HIDDEN),
        _event(12, VISIBLE),
        _event(15, UNKNOWN),
        _event(15, VISIBLE, serial=2),
        _event(16, HIDDEN, serial=2),
    )
    index = gem.HeroVisibilityIndex(match, observing_team=2)
    assert index.last_seen(player_id=9, tick=8) is not None
    for tick in [0, 9, 10, 14, 15, 16]:
        assert index.last_seen(player_id=9, tick=tick) is None


@pytest.mark.parametrize(
    "config",
    [gem.StateConfig.default(), gem.StateConfig.from_layers("couriers", movement_hz=5)],
)
def test_hero_movement_is_disabled_for_default_and_courier_only_indexes(
    config: gem.StateConfig,
) -> None:
    path = Path(__file__).parent / "fixtures/ti14_finals_g3_xg_vs_falcons_truncated.dem"
    match = gem.parse(path, state=config)
    index = gem.HeroVisibilityIndex(match, observing_team=2)
    assert index.movement_hz is None
    assert index.last_seen(player_id=0, tick=match.game_end_tick) is None


def test_last_seen_is_optional_and_validates_queries_even_when_disabled() -> None:
    index = _index(_event(0, VISIBLE))
    assert index.movement_hz is None
    assert index.last_seen(player_id=9, tick=0) is None
    with pytest.raises(ValueError, match="player_id"):
        index.last_seen(player_id=-1, tick=0)
    with pytest.raises(ValueError, match="tick"):
        index.last_seen(player_id=9, tick=True)


@pytest.mark.integration
@pytest.mark.slow
def test_ringmaster_memory_uses_last_visible_packet_only(
    canonical_movement_match: gem.ParsedMatch,
) -> None:
    match = canonical_movement_match
    dire = gem.HeroVisibilityIndex(match, observing_team=3)
    radiant = gem.HeroVisibilityIndex(match, observing_team=2)
    assert dire.movement_hz == 30
    assert dire.last_seen(player_id=0, tick=27457) == gem.HeroSighting(
        (11708.375, 19951.1875), 27456, 1, 1 / 30, None, None
    )
    assert dire.last_seen(player_id=0, tick=27459) == gem.HeroSighting(
        (11708.375, 19951.1875), 27456, 3, 3 / 30, 27458, 1 / 30
    )
    current = radiant.last_seen(player_id=0, tick=27459)
    assert current is not None and current.observed_tick == 27458
    assert current.position != (11708.375, 19951.1875)
