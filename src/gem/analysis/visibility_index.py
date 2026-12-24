"""Index the canonical hero transitions emitted by gem-core's visibility timeline.

Entity identity follows manta/entity.go and Clarity's Entities.java (index and
serial). The team bits describe completed replay packets, independent of ward
geometry, a player's camera, or whether anyone noticed the hero.
"""

from __future__ import annotations

from bisect import bisect_right
from dataclasses import dataclass

from gem.results.models import HeroVisibilityEvent, ParsedMatch, VisibilityState


@dataclass(frozen=True, slots=True)
class HeroVisibilityInterval:
    """One team's visibility of a player hero over a half-open replay interval.

    Attributes:
        start_tick: First included replay tick.
        end_tick: First excluded replay tick.
        state: Visibility throughout the interval, including possible UNKNOWN.
    """

    start_tick: int
    end_tick: int
    state: VisibilityState


def _validate_tick(value: int, name: str) -> None:
    if type(value) is not int or value < 0:
        raise ValueError(f"{name} must be a nonnegative integer")


def _validate_slot(player_id: int) -> None:
    if type(player_id) is not int or not 0 <= player_id < 10:
        raise ValueError("player_id must be an integer from 0 through 9")


@dataclass(frozen=True, slots=True)
class _Timeline:
    ticks: tuple[int, ...]
    states: tuple[VisibilityState, ...]


def _project(events: dict[int, HeroVisibilityEvent], team: int, last_tick: int) -> _Timeline:
    ticks = [0]
    states = [VisibilityState.UNKNOWN]
    previous_identity = None
    for tick in sorted(events):
        event = events[tick]
        state = event.radiant_state if team == 2 else event.dire_state
        # Preserve a visible replacement even when both bits stay set. A hidden
        # replacement or a change in the other team's bit must leave no trace.
        identity = (
            (event.entity_index, event.entity_serial) if state is VisibilityState.VISIBLE else None
        )
        if state == states[-1] and identity == previous_identity:
            continue
        if tick == 0:
            states[0] = state
        else:
            ticks.append(tick)
            states.append(state)
        previous_identity = identity

    if states[-1] is not VisibilityState.UNKNOWN:
        ticks.append(last_tick + 1)
        states.append(VisibilityState.UNKNOWN)
    return _Timeline(tuple(ticks), tuple(states))


class HeroVisibilityIndex:
    """Snapshot the recorded hero visibility of one team for repeated queries.

    Build explicitly after parsing. Only the selected team's state and interval
    boundaries are retained. A clear bit means HIDDEN. Missing evidence, lost
    bindings and ticks past the recording mean UNKNOWN. The last event at a
    tick wins, including a replacement following a terminal UNKNOWN.

    Args:
        match: Parsed replay. The final recorded tick (game_end_tick) is
            inclusive, capped at truncated_at_tick for a partial parse.
        observing_team: Radiant (2) or Dire (3).

    Raises:
        ValueError: If the team, a player slot or an event tick is invalid.
    """

    __slots__ = ("_observing_team", "_timelines")

    def __init__(self, match: ParsedMatch, *, observing_team: int) -> None:
        if type(observing_team) is not int or observing_team not in (2, 3):
            raise ValueError("observing_team must be 2 (Radiant) or 3 (Dire)")
        last_tick = match.game_end_tick
        if match.truncated_at_tick is not None:
            last_tick = min(last_tick, match.truncated_at_tick)

        slots: list[dict[int, HeroVisibilityEvent]] = [{} for _ in range(10)]
        for event in match.hero_visibility_events:
            _validate_slot(event.player_id)
            _validate_tick(event.tick, "event.tick")
            if event.tick <= last_tick:
                slots[event.player_id][event.tick] = event

        self._observing_team = observing_team
        self._timelines = tuple(_project(slot, observing_team, last_tick) for slot in slots)

    @property
    def observing_team(self) -> int:
        """The team whose visibility was indexed, Radiant (2) or Dire (3)."""
        return self._observing_team

    def at(self, *, player_id: int, tick: int) -> VisibilityState:
        """Look up the team's last recorded state through a tick by binary search.

        Args:
            player_id: Player slot from 0 through 9.
            tick: Nonnegative replay tick.

        Returns:
            The recorded visibility or UNKNOWN outside the evidence.

        Raises:
            ValueError: For an invalid slot or tick.
        """
        _validate_slot(player_id)
        _validate_tick(tick, "tick")
        line = self._timelines[player_id]
        return line.states[bisect_right(line.ticks, tick) - 1]

    def intervals(
        self, *, player_id: int, start_tick: int, end_tick: int
    ) -> tuple[HeroVisibilityInterval, ...]:
        """Partition a replay window into intervals clipped to both bounds.

        Paused ticks are included. Adjacent VISIBLE intervals indicate a change
        of hero entity. Changes affecting only the other team are omitted.

        Args:
            player_id: Player slot from 0 through 9.
            start_tick: First included replay tick.
            end_tick: Exclusive upper bound.

        Returns:
            Intervals covering the whole window, or an empty tuple for equal bounds.

        Raises:
            ValueError: For an invalid slot, negative or non-integer tick, or reversed window.
        """
        _validate_slot(player_id)
        _validate_tick(start_tick, "start_tick")
        _validate_tick(end_tick, "end_tick")
        if end_tick < start_tick:
            raise ValueError("end_tick must be at least start_tick")
        line = self._timelines[player_id]
        i = bisect_right(line.ticks, start_tick) - 1
        result = []
        while start_tick < end_tick:
            stop = min(end_tick, line.ticks[i + 1]) if i + 1 < len(line.ticks) else end_tick
            result.append(HeroVisibilityInterval(start_tick, stop, line.states[i]))
            start_tick = stop
            i += 1
        return tuple(result)
