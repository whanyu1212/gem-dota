"""Sparse, observer-specific NPC visibility at completed packet boundaries.

Identity follows dotabuff/manta entity.go and Clarity Entities.java. Ward
classes follow OpenDota Parse.java. Categories use gem-core's collectors for
buildings, units, couriers, wards and objectives. The spectator's EntityNames
table, field histories and lifecycle details stay outside the returned data.
"""

from __future__ import annotations

from bisect import bisect_right
from collections.abc import Iterator
from dataclasses import dataclass
from itertools import groupby

from gem.results.models import EntityVisibilityEvent, ParsedMatch, VisibilityState

# Exact network classes only. In particular, a generic NPC, an ability helper
# or a hero-shaped copy must never disclose a hidden caster or the real hero.
_KINDS = {
    "CDOTA_BaseNPC_Creep": "creep",
    "CDOTA_BaseNPC_Creep_Lane": "lane_creep",
    "CDOTA_BaseNPC_Creep_Siege": "siege_creep",
    "CDOTA_BaseNPC_Creep_Neutral": "neutral_creep",
    "CDOTA_Unit_Courier": "courier",
    "CDOTA_NPC_Observer_Ward": "observer_ward",
    "CDOTA_NPC_Observer_Ward_TrueSight": "sentry_ward",
    "CDOTA_BaseNPC_Tower": "tower",
    "CDOTA_BaseNPC_Barracks": "barracks",
    "CDOTA_BaseNPC_Fort": "ancient",
    "CDOTA_BaseNPC_Watch_Tower": "outpost",
    "CDOTA_Unit_Fountain": "fountain",
    "CDOTA_Unit_Roshan": "roshan",
    "CDOTA_Unit_Miniboss": "tormentor",
    "CDOTA_Unit_Hero_Beastmaster_Boar": "summon",
    "CDOTA_Unit_Hero_Beastmaster_Hawk": "summon",
    "CDOTA_Unit_Hero_Beastmaster_Thunderhide": "summon",
    "CDOTA_BaseNPC_Invoker_Forged_Spirit": "summon",
    "CDOTA_BaseNPC_Warlock_Golem": "summon",
    "CODTA_Unit_Warlock_Imp": "summon",
    "CDOTA_Unit_Brewmaster_PrimalEarth": "split",
    "CDOTA_Unit_Brewmaster_PrimalStorm": "split",
    "CDOTA_Unit_Brewmaster_PrimalFire": "split",
}


@dataclass(frozen=True, slots=True)
class TeamEntityState:
    """One currently visible non-hero NPC, anonymous even across reveals.

    Attributes:
        kind: Supported network class category. This does not establish the
            unit's owner, life state or abilities.
        team: Observed affiliation (2 Radiant, 3 Dire, 4 neutral), otherwise None.
        visible_since_tick: First tick of this uninterrupted visible interval
            for the same entity and category. This can predate a team change.
    """

    kind: str
    team: int | None
    visible_since_tick: int


def _observation(
    event: EntityVisibilityEvent, tick: int, observing_team: int, previous: TeamEntityState | None
) -> TeamEntityState | None:
    state = event.radiant_state if observing_team == 2 else event.dire_state
    if not event.active or state is not VisibilityState.VISIBLE:
        return None
    kind = _KINDS.get(event.class_name)
    if kind is None:
        return None
    team = event.team if type(event.team) is int and event.team in (2, 3, 4) else None
    if previous is not None and previous.kind == kind:
        if previous.team == team:
            return previous
        return TeamEntityState(kind, team, previous.visible_since_tick)
    return TeamEntityState(kind, team, tick)


def _packet_events(
    events: list[EntityVisibilityEvent], end: int
) -> Iterator[tuple[int, EntityVisibilityEvent]]:
    def event_tick(event: EntityVisibilityEvent) -> int:
        if type(event.tick) is not int or event.tick < 0:
            raise ValueError("event.tick must be a nonnegative integer")
        return event.tick

    for tick, group in groupby(sorted(events, key=event_tick), key=lambda e: e.tick):
        if tick > end:
            break
        # Collapse same-tick changes before deciding whether an interval ended.
        final = {(e.entity_index, e.entity_serial): e for e in group}
        # Use one tick object for the whole packet. Otherwise, equal integers
        # from the native bridge could distinguish simultaneous observations.
        for event in final.values():
            yield tick, event


# Keep one small map per block of visible changes instead of a copy per tick.
_BLOCK = 64


class _TeamEntityIndex:
    """Build one side on demand. Resolve random ticks with at most 63 edits."""

    def __init__(self, match: ParsedMatch, observing_team: int) -> None:
        self._end = match.game_end_tick
        if match.truncated_at_tick is not None:
            self._end = min(self._end, match.truncated_at_tick)
        self._observing_team = observing_team
        self._summons = getattr(match._state_index, "visible_summons", None)
        self._ticks: list[int] = []
        self._edits: list[tuple[int, TeamEntityState | None]] = []
        self._blocks: list[dict[int, TeamEntityState]] = [{}]
        visible: dict[int, TeamEntityState] = {}
        serials: dict[int, int] = {}

        for tick, event in _packet_events(match.entity_visibility_events, self._end):
            slot, serial = event.entity_index, event.entity_serial
            # A terminal for the outgoing serial can sort after its replacement.
            same = serials.get(slot) == serial
            if not same and not event.active:
                continue
            before = visible.get(slot)
            after = _observation(event, tick, observing_team, before if same else None)
            if before is after:
                continue
            if after is None:
                del visible[slot]
                del serials[slot]
            else:
                visible[slot] = after
                serials[slot] = serial
            self._edits.append((slot, after))
            self._ticks.append(tick)
            if len(self._edits) % _BLOCK == 0:
                self._blocks.append(visible.copy())

    def at(self, tick: int) -> tuple[TeamEntityState, ...]:
        if tick > self._end:
            return ()
        stop = bisect_right(self._ticks, tick)
        block = stop // _BLOCK
        visible = self._blocks[block].copy()
        for slot, row in self._edits[block * _BLOCK : stop]:
            if row is None:
                del visible[slot]
            else:
                visible[slot] = row
        rows = list(visible.values())
        # Horror and Additive classes alone cannot establish a live summon.
        # Only merge already anonymous, visibility-gated packet observations.
        if self._summons is not None:
            rows.extend(
                TeamEntityState("summon", team, since)
                for team, since in self._summons(self._observing_team, tick)
            )
        # Neither handle allocation nor insertion order may affect the result.
        rows.sort(key=lambda r: (r.kind, r.team or 0, r.visible_since_tick))
        # A cached object would let callers track which of two equal rows
        # survived using Python identity, even without an explicit handle.
        # Intern equal ticks per query so native and cached rows cannot be
        # distinguished by the identity of their Python integer objects.
        ticks = {r.visible_since_tick: r.visible_since_tick + 0 for r in rows}
        return tuple(TeamEntityState(r.kind, r.team, ticks[r.visible_since_tick]) for r in rows)
