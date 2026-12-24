"""Index the canonical hero transitions emitted by gem-core's visibility timeline.

Entity identity follows manta/entity.go and Clarity's Entities.java (index and
serial). The team bits describe completed replay packets, independent of ward
geometry, a player's camera, or whether anyone noticed the hero.
"""

from __future__ import annotations

from bisect import bisect_right
from dataclasses import dataclass, replace

from gem.results.models import HeroVisibilityEvent, ParsedMatch, VisibilityState
from gem.state.game_clock import TICKS_PER_SECOND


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


@dataclass(frozen=True, slots=True)
class HeroSighting:
    """One team's latest eligible observation of a canonical hero.

    Attributes:
        position: World (x, y) at the observed packet, without extrapolation.
        observed_tick: Visible packet tick when this position was sampled.
        age_ticks: Replay ticks from the observation to the query, including pauses.
        age_seconds: Elapsed game seconds, or None without a clock.
        hidden_since_tick: First tick of the current hidden interval, if hidden.
        hidden_seconds: Game seconds since that transition, or None while
            visible or without a clock.
    """

    position: tuple[float, float]
    observed_tick: int
    age_ticks: int
    age_seconds: float | None
    hidden_since_tick: int | None
    hidden_seconds: float | None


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
    identities: tuple[tuple[int, int] | None, ...]


def _project(events: dict[int, HeroVisibilityEvent], team: int, last_tick: int) -> _Timeline:
    ticks = [0]
    states = [VisibilityState.UNKNOWN]
    identities: list[tuple[int, int] | None] = [None]
    for tick in sorted(events):
        event = events[tick]
        state = event.radiant_state if team == 2 else event.dire_state
        # Preserve a visible replacement even when both bits stay set. A hidden
        # replacement or a change in the other team's bit must leave no trace.
        identity = (
            (event.entity_index, event.entity_serial) if state is VisibilityState.VISIBLE else None
        )
        if state == states[-1] and identity == identities[-1]:
            continue
        if tick == 0:
            states[0] = state
            identities[0] = identity
        else:
            ticks.append(tick)
            states.append(state)
            identities.append(identity)

    if states[-1] is not VisibilityState.UNKNOWN:
        ticks.append(last_tick + 1)
        states.append(VisibilityState.UNKNOWN)
        identities.append(None)
    return _Timeline(tuple(ticks), tuple(states), tuple(identities))


class HeroVisibilityIndex:
    """Snapshot the recorded hero visibility of one team for repeated queries.

    Build explicitly after parsing. The projection records visible bindings
    and the selected team's boundaries. With hero movement enabled it also
    retains a reference to the immutable native index for lazy lookups.
    A clear bit means HIDDEN. Missing evidence, lost
    bindings and ticks past the recording mean UNKNOWN. The last event at a
    tick wins, including a replacement following a terminal UNKNOWN.

    Args:
        match: Parsed replay. The final recorded tick (game_end_tick) is
            inclusive, capped at truncated_at_tick for a partial parse.
        observing_team: Radiant (2) or Dire (3).

    Raises:
        ValueError: If the team, a player slot or an event tick is invalid.
    """

    __slots__ = ("_clock", "_movement_hz", "_observing_team", "_sample", "_timelines")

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

        native = match._state_index
        self._movement_hz: int | None = (
            native.export_config[0] if native is not None and "heroes" in native.layers else None
        )
        self._sample = native.hero_observation if self._movement_hz is not None else None
        clock = match.game_clock
        self._clock = replace(clock, pauses=list(clock.pauses)) if clock is not None else None
        self._observing_team = observing_team
        self._timelines = tuple(_project(slot, observing_team, last_tick) for slot in slots)

    @property
    def observing_team(self) -> int:
        """The team whose visibility was indexed, Radiant (2) or Dire (3)."""
        return self._observing_team

    @property
    def movement_hz(self) -> int | None:
        """Requested hero movement sample rate, or None when positions are disabled."""
        return self._movement_hz

    def _seconds_since(self, start: int | None, tick: int) -> float | None:
        if self._clock is None or start is None:
            return None
        paused = self._clock.paused_ticks_before
        return (tick - start - (paused(tick) - paused(start))) / TICKS_PER_SECOND

    def last_seen(self, *, player_id: int, tick: int) -> HeroSighting | None:
        """Read a visible sample or remember the last one before losing vision.

        While hidden, look only through the tick before the loss of vision.
        Changes in hidden movement, life or identity cannot update this memory.
        A new visible interval needs its own living sample. Unknown visibility
        breaks continuity. Use the heroes layer with movement_hz=30 for the
        highest available packet resolution.

        Args:
            player_id: Player slot from 0 through 9.
            tick: Nonnegative replay tick at which to evaluate observation age.

        Returns:
            An observation with its age, or None when hero movement is disabled,
            visibility is unknown, or no eligible living sample exists at the
            visible cutoff. No fallback to spectator snapshots or future samples.

        Raises:
            ValueError: For an invalid slot or tick.
        """
        _validate_slot(player_id)
        _validate_tick(tick, "tick")
        if self._sample is None:
            return None
        line = self._timelines[player_id]
        i = bisect_right(line.ticks, tick) - 1
        hidden_since = None
        through = tick
        if line.states[i] is VisibilityState.HIDDEN:
            if i == 0:
                return None
            hidden_since = line.ticks[i]
            through = hidden_since - 1
            i -= 1
        identity = line.identities[i]
        if identity is None:
            return None
        sample = self._sample(player_id, identity, line.ticks[i], through)
        if sample is None:
            return None
        observed, position = sample
        return HeroSighting(
            position=position,
            observed_tick=observed,
            age_ticks=tick - observed,
            age_seconds=self._seconds_since(observed, tick),
            hidden_since_tick=hidden_since,
            hidden_seconds=self._seconds_since(hidden_since, tick),
        )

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
