"""Observer-specific combat categories and evidence of enemy item use.

Manta dota/dota_shared_enums.pb.go and Clarity model/s2/S2CombatLogEntry.java
distinguish absent team flags from positive flags. OpenDota Parse.java and
CreateParsedDataBlob.java (handleItemUse) use attacker and inflictor names for
ITEM. Neither a visible event nor a name match proves inventory ownership.
"""

from __future__ import annotations

from bisect import bisect_right
from dataclasses import dataclass

from gem.catalog import HEROES, ITEMS
from gem.combat.log import CombatLogEntry, CombatLogSource, CombatLogType
from gem.results.models import ParsedMatch, VisibilityState

# The event flag grants no general permission to disclose its payload.
_KINDS = frozenset(
    {
        CombatLogType.DAMAGE,
        CombatLogType.HEAL,
        CombatLogType.MODIFIER_ADD,
        CombatLogType.MODIFIER_REMOVE,
        CombatLogType.DEATH,
        CombatLogType.ABILITY,
        CombatLogType.ITEM,
    }
)


@dataclass(frozen=True, slots=True)
class TeamCombatEvent:
    """Anonymous count of one visible combat category at a replay tick.

    Attributes:
        tick: Replay tick at which the direct combat messages arrived.
        kind: Uppercase combat-log category, such as DAMAGE or ITEM.
        count: Number of positively flagged entries of this kind at this tick.
    """

    tick: int
    kind: str
    count: int


@dataclass(frozen=True, slots=True)
class EnemyItemKnowledge:
    """Visible item uses matching one visible enemy hero name through the query.

    Attributes:
        matched_player_id: Logical enemy slot matched by visible hero name at
            use time. Combat messages lack a unique actor handle. A same-name
            copy can be indistinguishable from the canonical hero.
        item_name: Catalogued item identifier including the item_ prefix.
        first_observed_tick: First qualifying use, independent of purchase time.
        last_observed_tick: Most recent qualifying use through this tick.
        observed_uses: Number of qualifying ITEM entries, including repeats.
            This says nothing about current possession, charges or cooldowns.
    """

    matched_player_id: int
    item_name: str
    first_observed_tick: int
    last_observed_tick: int
    observed_uses: int


def _item_name(entry: CombatLogEntry, enemy: int) -> str | None:
    if not (
        entry.attacker_is_hero_present is True
        and entry.attacker_is_hero is True
        and entry.attacker_is_illusion_present is True
        and entry.attacker_is_illusion is False
    ):
        return None
    team = entry.attacker_team
    if team is not None and (type(team) is not int or team != enemy):
        return None
    name = entry.inflictor_name
    if type(name) is not str or not name.startswith("item_") or name[5:] not in ITEMS:
        return None
    return name


def _item_history(
    match: ParsedMatch, team: int, uses: list[CombatLogEntry]
) -> dict[tuple[int, str], list[int]]:
    # Join only against names from the selected team's visible intervals.
    # A final roster or a future reveal would retroactively identify actors.
    heroes = iter(sorted(match.hero_visibility_events, key=lambda e: e.tick))
    event = next(heroes, None)
    visible: list[str | None] = [None] * 10
    history: dict[tuple[int, str], list[int]] = {}
    for entry in sorted(uses, key=lambda e: e.tick):
        item = _item_name(entry, 5 - team)
        actor = entry.attacker_name
        if item is None or type(actor) is not str or actor not in HEROES:
            continue
        while event is not None and event.tick <= entry.tick:
            state = event.radiant_state if team == 2 else event.dire_state
            visible[event.player_id] = (
                event.hero_name
                if state is VisibilityState.VISIBLE and type(event.hero_name) is str
                else None
            )
            event = next(heroes, None)
        if visible.count(actor) != 1:
            continue
        slot = visible.index(actor)
        if slot // 5 + 2 != team:
            history.setdefault((slot, item), []).append(entry.tick)
    return dict(sorted(history.items()))


class _TeamCombatIndex:
    """Keep sparse counts and eligible use ticks, without raw entry references."""

    def __init__(self, match: ParsedMatch, team: int) -> None:
        self._end = match.game_end_tick
        if match.truncated_at_tick is not None:
            self._end = min(self._end, match.truncated_at_tick)
        self._counts: dict[int, dict[str, int]] = {}
        uses = []
        for entry in match.combat_log:
            if entry.source is not CombatLogSource.S2_DIRECT or entry.visible_to(team) is not True:
                continue
            kind = entry.log_type
            if type(kind) is not CombatLogType or kind not in _KINDS:
                continue
            tick = entry.tick
            if type(tick) is not int or tick < 0:
                raise ValueError("combat event tick must be a nonnegative integer")
            if tick > self._end:
                continue
            counts = self._counts.setdefault(tick, {})
            counts[kind.value] = counts.get(kind.value, 0) + 1
            if kind is CombatLogType.ITEM:
                uses.append(entry)
        self._history = _item_history(match, team, uses)

    def at(self, tick: int) -> tuple[tuple[TeamCombatEvent, ...], tuple[EnemyItemKnowledge, ...]]:
        if tick > self._end:
            return (), ()
        counts = self._counts.get(tick, {})
        events = tuple(TeamCombatEvent(tick, k, n) for k, n in sorted(counts.items()))
        items = []
        for (slot, name), ticks in self._history.items():
            n = bisect_right(ticks, tick)
            if n:
                items.append(EnemyItemKnowledge(slot, name, ticks[0], ticks[n - 1], n))
        return events, tuple(items)
