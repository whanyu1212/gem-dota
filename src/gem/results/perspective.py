"""Team observations of heroes, NPCs and combat, independent of spectator snapshots.

Slot numbering follows OpenDota Parse.java. HeroVisibilityIndex handles entity
generations and restricts each sample to the observing team's visible interval.
"""

from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass
from typing import Literal

from gem.analysis.visibility_index import HeroSighting, HeroVisibilityIndex
from gem.results.models import ParsedMatch, VisibilityState
from gem.results.team_combat import EnemyItemKnowledge, TeamCombatEvent, _TeamCombatIndex
from gem.results.team_entities import TeamEntityState, _TeamEntityIndex

_ReadVitals = Callable[
    [int, int, int],
    tuple[
        tuple[int, int] | None,
        tuple[int, int] | None,
        tuple[int, float] | None,
        tuple[int, float] | None,
    ]
    | None,
]


def _percentage(value: float | None, maximum: float | None) -> float | None:
    if maximum is None or maximum <= 0 or value is None or not 0 <= value <= maximum:
        return None
    return 100 * (value / maximum)


@dataclass(frozen=True, slots=True)
class HeroVitals:
    """Latest explicit writes within this enemy's current visible interval.

    Fields are independent. A missing maximum stays unknown even if a spectator
    snapshot contains it. A zero is a real write. No life state is inferred.

    Attributes:
        hp: Observed hit points.
        max_hp: Observed hit point capacity.
        mana: Observed mana.
        max_mana: Observed mana capacity.
        hp_tick: Last explicit HP write.
        max_hp_tick: Last explicit max HP write.
        mana_tick: Last explicit mana write.
        max_mana_tick: Last explicit max mana write.
        hp_age_seconds: Pause-adjusted age, or None without a write or clock.
        max_hp_age_seconds: Pause-adjusted age of max HP, if known.
        mana_age_seconds: Pause-adjusted age of mana, if known.
        max_mana_age_seconds: Pause-adjusted age of max mana, if known.
    """

    hp: int | None
    max_hp: int | None
    mana: float | None
    max_mana: float | None
    hp_tick: int | None
    max_hp_tick: int | None
    mana_tick: int | None
    max_mana_tick: int | None
    hp_age_seconds: float | None
    max_hp_age_seconds: float | None
    mana_age_seconds: float | None
    max_mana_age_seconds: float | None

    @property
    def hp_pct(self) -> float | None:
        """Observed HP percentage (0–100) for a consistent pair with positive capacity."""
        return _percentage(self.hp, self.max_hp)

    @property
    def mana_pct(self) -> float | None:
        """Observed mana percentage (0–100) for a consistent pair with positive capacity."""
        return _percentage(self.mana, self.max_mana)


def _vitals(
    read: _ReadVitals, index: HeroVisibilityIndex, slot: int, tick: int
) -> HeroVitals | None:
    row = read(index.observing_team, slot, tick)
    if row is None:
        return None
    hp, cap, mana, pool = row
    return HeroVitals(
        hp=hp[1] if hp else None,
        max_hp=cap[1] if cap else None,
        mana=mana[1] if mana else None,
        max_mana=pool[1] if pool else None,
        hp_tick=hp[0] if hp else None,
        max_hp_tick=cap[0] if cap else None,
        mana_tick=mana[0] if mana else None,
        max_mana_tick=pool[0] if pool else None,
        hp_age_seconds=index._seconds_since(hp[0], tick) if hp else None,
        max_hp_age_seconds=index._seconds_since(cap[0], tick) if cap else None,
        mana_age_seconds=index._seconds_since(mana[0], tick) if mana else None,
        max_mana_age_seconds=index._seconds_since(pool[0], tick) if pool else None,
    )


@dataclass(frozen=True, slots=True)
class TeamHeroState:
    """One fixed player slot as observed by a single team.

    Attributes:
        player_id: Logical player slot, 0–4 for Radiant and 5–9 for Dire.
        visibility: The observing team's bit, or UNKNOWN without evidence.
        current: Latest eligible position sample from the current visible
            interval. Check its age even while the hero is visible.
        last_seen: While hidden, the last eligible sample before vision was
            lost. UNKNOWN clears memory. Both samples are optional and
            mutually exclusive.
        vitals: Explicit enemy observations when requested and visible, else None.
    """

    player_id: int
    visibility: VisibilityState
    current: HeroSighting | None
    last_seen: HeroSighting | None
    vitals: HeroVitals | None = None


@dataclass(frozen=True, slots=True)
class TeamGameState:
    """What one team could observe at a replay tick.

    Attributes:
        tick: Resolved replay tick.
        perspective: Observing side, "radiant" or "dire".
        heroes: Ten fixed player slots, including unknown slots. Neither
            roster membership nor hidden activity changes the shape.
        visible_entities: Anonymous visible non-hero observations when requested,
            otherwise None. An empty tuple means no supported observations.
            Identical rows can represent distinct entities.
        combat_events: Visible combat counts at this exact tick, or None
            when combat is disabled. Event visibility does not reveal actors.
        known_enemy_items: Historical evidence from visible item uses through
            this tick, or None when combat is disabled.
    """

    tick: int
    perspective: Literal["radiant", "dire"]
    heroes: tuple[TeamHeroState, ...]
    visible_entities: tuple[TeamEntityState, ...] | None = None
    combat_events: tuple[TeamCombatEvent, ...] | None = None
    known_enemy_items: tuple[EnemyItemKnowledge, ...] | None = None

    @property
    def observing_team(self) -> int:
        """Return the replay team number, 2 for Radiant or 3 for Dire."""
        return 2 if self.perspective == "radiant" else 3

    def player(self, player_id: int) -> TeamHeroState | None:
        """Look up an integer player slot from 0 through 9, or None for an invalid slot."""
        if type(player_id) is not int or not 0 <= player_id < len(self.heroes):
            return None
        return self.heroes[player_id]

    @property
    def allies(self) -> tuple[TeamHeroState, ...]:
        """Return the five allied slots under the same visibility rules."""
        return self.heroes[:5] if self.observing_team == 2 else self.heroes[5:]

    @property
    def enemies(self) -> tuple[TeamHeroState, ...]:
        """Return the five opposing slots regardless of visibility."""
        return self.heroes[5:] if self.observing_team == 2 else self.heroes[:5]

    @property
    def visible_enemies(self) -> tuple[TeamHeroState, ...]:
        """Return visible enemies, including those without position samples."""
        return tuple(h for h in self.enemies if h.visibility is VisibilityState.VISIBLE)

    @property
    def last_seen_enemies(self) -> tuple[TeamHeroState, ...]:
        """Return hidden enemies with a remembered position."""
        return tuple(h for h in self.enemies if h.last_seen is not None)


def _hero_rows(
    index: HeroVisibilityIndex, tick: int, read: _ReadVitals | None
) -> tuple[TeamHeroState, ...]:
    # Construct only these values. Never retain a match, index or spectator row.
    heroes = []
    for slot in range(10):
        visibility = index.at(player_id=slot, tick=tick)
        sighting = index.last_seen(player_id=slot, tick=tick)
        heroes.append(
            TeamHeroState(
                player_id=slot,
                visibility=visibility,
                current=sighting if visibility is VisibilityState.VISIBLE else None,
                last_seen=sighting if visibility is VisibilityState.HIDDEN else None,
                vitals=_vitals(read, index, slot, tick)
                if read is not None
                and visibility is VisibilityState.VISIBLE
                and 2 + slot // 5 != index.observing_team
                else None,
            )
        )
    return tuple(heroes)


def _team_view(
    match: ParsedMatch,
    perspective: Literal["radiant", "dire"],
    tick: int,
    *,
    include_entities: bool,
    include_combat: bool,
    include_vitals: bool,
) -> TeamGameState:
    team = 2 if perspective == "radiant" else 3
    index = match._team_visibility.get(team)
    if index is None:
        index = HeroVisibilityIndex(match, observing_team=team)
        match._team_visibility[team] = index

    entities = None
    if include_entities:
        npc_index = match._team_entities.get(team)
        if npc_index is None:
            npc_index = _TeamEntityIndex(match, team)
            match._team_entities[team] = npc_index
        entities = npc_index.at(tick)

    events = items = None
    if include_combat:
        combat_index = match._team_combat.get(team)
        if combat_index is None:
            combat_index = _TeamCombatIndex(match, team)
            match._team_combat[team] = combat_index
        events, items = combat_index.at(tick)

    return TeamGameState(
        tick=tick,
        perspective=perspective,
        heroes=_hero_rows(index, tick, match._state_index.enemy_vitals if include_vitals else None),
        visible_entities=entities,
        combat_events=events,
        known_enemy_items=items,
    )
