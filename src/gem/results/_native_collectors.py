"""Adapt native collector rows to the Python result assembly inputs.

Reference: crates/gem-py/src/collectors.rs and the matching Python extractors.
"""

from __future__ import annotations

from dataclasses import dataclass
from typing import Any, Protocol

from gem.extractors._snapshots import IntervalSample, PlayerStateSnapshot, _PlayerSnapshotSeries
from gem.extractors.courier import CourierSnapshot
from gem.extractors.draft import DraftEvent
from gem.extractors.gold_ledger import BuybackSpend
from gem.extractors.intervals import _TEAM_COUNTER_FIELDS, IntervalSnapshot, LedgerValues
from gem.extractors.neutral_camps import CampStack, NeutralCreep, StackCredit
from gem.extractors.objectives import (
    AegisEvent,
    BannerPlant,
    BarracksKill,
    CourierDeath,
    RoshanKill,
    ShrineKill,
    TormentorKill,
    TowerKill,
)
from gem.extractors.runes import Rune, RuneOutcome
from gem.results.models import EntityVisibilityEvent, HeroVisibilityEvent, VisibilityState

_StartingItem = tuple[int, int | None, str, str]
_ScoreboardRise = tuple[int, int, int]
_NativeLedger = tuple[list[int], list[int | None]]
_IntervalPlayerRow = tuple[int, int, int, int, int, int, float, int]
_SnapshotChunkSize = 1024
_VisibilityChunkSize = 4096
_VISIBILITY_STATES = (
    VisibilityState.UNKNOWN,
    VisibilityState.HIDDEN,
    VisibilityState.VISIBLE,
)


class _NativeMatchProtocol(Protocol):
    def take_player_records(
        self,
    ) -> tuple[
        dict[int, tuple[int, int, int]],
        list[_ScoreboardRise],
        list[_ScoreboardRise],
        list[_ScoreboardRise],
        list[int] | None,
        list[tuple[int, int, float, float]],
        list[IntervalSample],
        list[_StartingItem],
        list[tuple[int, str, int]],
        list[tuple[int, int | None]],
    ]: ...
    def take_player_snapshots_chunk(self, count: int, minute: bool) -> list[tuple[Any, ...]]: ...
    def take_intervals(
        self,
    ) -> tuple[
        list[
            tuple[
                int,
                int,
                int,
                int,
                int,
                int,
                str,
                tuple[int, int, int, int, int, int | None, int | None, int | None],
                _NativeLedger | None,
            ]
        ],
        list[tuple[int, int, int, int, int, _NativeLedger | None]],
        list[_IntervalPlayerRow],
        list[tuple[int, int, int]],
    ]: ...
    def take_objectives(
        self,
    ) -> tuple[
        list[tuple[int, int, str, str, str, int | None]],
        list[tuple[int, int, str, str, str, int | None]],
        list[tuple[int, str, int, list[str], str, int | None]],
        list[tuple[int, str, int, int, int | None, list[str]]],
        list[tuple[int, int, str]],
        list[tuple[int, int]],
        list[tuple[int, int, int, float | None, float | None]],
        list[tuple[int, str, str]],
    ]: ...
    def take_misc(
        self,
    ) -> tuple[
        list[tuple[int, int, int, bool, float | None, float | None]],
        list[tuple[int, int, int, str, bool, int]],
        list[tuple[int | None, int, int | None]],
        list[tuple[int, int | None, str | None, int, int]],
        list[tuple[int, int, int, int]],
        list[
            tuple[
                int,
                int,
                float | None,
                float | None,
                int | None,
                RuneOutcome,
                int | None,
                int | None,
            ]
        ],
        list[tuple[int, int, int, int, int | None, int | None]],
        list[
            tuple[
                int,
                int,
                str,
                str,
                int,
                float | None,
                float | None,
                int | None,
                int | None,
                str,
                str | None,
                int | None,
            ]
        ],
        list[tuple[int, int, str, str]],
        list[tuple[int, bytes]],
        list[tuple[int, int | None, bytes]],
        list[tuple[int, int]],
    ]: ...
    def take_hero_visibility(
        self, vis_states: tuple[VisibilityState, ...]
    ) -> list[tuple[Any, ...]]: ...
    def take_entity_visibility_chunk(
        self, count: int, vis_states: tuple[VisibilityState, ...]
    ) -> list[tuple[Any, ...]]: ...


@dataclass(slots=True)
class NativePlayerInputs(_PlayerSnapshotSeries):
    """Player data after the native collector has finished."""

    snapshots: list[PlayerStateSnapshot]
    _minute_snaps: list[PlayerStateSnapshot]
    _game_start_tick: int | None
    scoreboard: dict[int, tuple[int, int, int]]
    kill_ticks: list[_ScoreboardRise]
    death_ticks: list[_ScoreboardRise]
    assist_ticks: list[_ScoreboardRise]
    _resource_index_by_id: dict[int, int]
    lane_samples: list[tuple[int, int, float, float]]
    interval_samples: list[IntervalSample]


@dataclass(slots=True)
class NativeIntervalInputs:
    """Native interval snapshots and terminal team data used during assembly."""

    all_snapshots: list[IntervalSnapshot]
    final_ledgers: dict[int, tuple[int, int, LedgerValues]]
    _players: list[_IntervalPlayerRow]
    _team_slots: dict[tuple[int, int], int]

    def player_for_team_slot(self, team: int, team_slot: int) -> int | None:
        """Look up the logical player in the final team data mapping."""
        return self._team_slots.get((team, team_slot))

    def team_counters(self, player_id: int) -> dict[str, int]:
        """Return the player's terminal team-data counters."""
        return dict(zip(_TEAM_COUNTER_FIELDS, self._players[player_id][:6], strict=True))

    def player_resource_scalars(self, player_id: int) -> dict[str, float]:
        """Return the player's terminal PlayerResource scalars."""
        *_, teamfight_participation, firstblood_claimed = self._players[player_id]
        return {
            "teamfight_participation": teamfight_participation,
            "firstblood_claimed": firstblood_claimed,
        }


@dataclass(slots=True)
class NativeObjectiveInputs:
    """Native objective events in their original per-type order."""

    tower_kills: list[TowerKill]
    barracks_kills: list[BarracksKill]
    roshan_kills: list[RoshanKill]
    tormentor_kills: list[TormentorKill]
    aegis_events: list[AegisEvent]
    shrine_kills: list[ShrineKill]
    banner_plants: list[BannerPlant]
    courier_deaths: list[CourierDeath]


@dataclass(slots=True)
class NativeCourierInputs:
    """Courier samples ready for result assembly."""

    snapshots: list[CourierSnapshot]


@dataclass(slots=True)
class NativeDraftInputs:
    """Finalized picks and bans ready for result assembly."""

    draft_events: list[DraftEvent]


@dataclass(slots=True)
class NativeCampInputs:
    """Neutral creep, stack candidate, and team credit records."""

    creeps: list[NeutralCreep]
    candidates: list[CampStack]
    credits: list[StackCredit]

    def finalize(self) -> tuple[list[NeutralCreep], list[CampStack]]:
        """Return the native creep and stack records for credit attribution."""
        return self.creeps, self.candidates


@dataclass(slots=True)
class NativeInputs:
    """Native collector output expressed using the existing Python event types."""

    player_ext: NativePlayerInputs
    interval_ext: NativeIntervalInputs
    obj_ext: NativeObjectiveInputs
    courier_ext: NativeCourierInputs
    draft_ext: NativeDraftInputs
    neutral_camp_ext: NativeCampInputs
    runes: list[Rune]
    buyback_spends: list[BuybackSpend]
    hero_visibility_events: list[HeroVisibilityEvent]
    entity_visibility_events: list[EntityVisibilityEvent]
    starting_items: list[_StartingItem]
    combat_name_updates: list[tuple[int, str, int]]
    starting_item_order: list[tuple[int, int | None]]
    ward_events: list[tuple[Any, ...]]
    chat: list[tuple[int, int, str, str]]
    neutral_items: list[tuple[int, bytes]]
    chat_events: list[tuple[int, int | None, bytes]]
    smoke_game_times: list[tuple[int, int]]


def _player_snapshots(native: _NativeMatchProtocol, minute: bool) -> list[PlayerStateSnapshot]:
    snapshots: list[PlayerStateSnapshot] = []
    while chunk := native.take_player_snapshots_chunk(_SnapshotChunkSize, minute):
        snapshots.extend(PlayerStateSnapshot(*row) for row in chunk)
    return snapshots


def _ledger(values: _NativeLedger) -> LedgerValues:
    required, optional = values
    return tuple(required), tuple(optional)


def _interval_inputs(native: _NativeMatchProtocol) -> NativeIntervalInputs:
    raw_snapshots, raw_gold_final, interval_players, raw_team_slots = native.take_intervals()
    snapshots = [
        IntervalSnapshot(
            tick,
            time_s,
            player_id,
            player_slot,
            team,
            team_slot,
            hero_name,
            *metrics[:5],
            _ledger(ledger) if ledger is not None else None,
            *metrics[5:],
        )
        for tick, time_s, player_id, player_slot, team, team_slot, hero_name, metrics, ledger in (
            raw_snapshots
        )
    ]
    final_ledgers = {
        player_id: (tick, time_s, _ledger(ledger))
        for tick, time_s, player_id, _, _, ledger in raw_gold_final
        if ledger is not None
    }
    team_slots: dict[tuple[int, int], int] = {}
    for team, team_slot, player_id in raw_team_slots:
        team_slots.setdefault((team, team_slot), player_id)
    return NativeIntervalInputs(snapshots, final_ledgers, interval_players, team_slots)


def collect_native_inputs(
    native: _NativeMatchProtocol, game_start_tick: int | None
) -> NativeInputs:
    """Drain native collector records into the Python result assembly inputs.

    Args:
        native: Draining ``NativeMatch`` from the completed native parse.
        game_start_tick: The observed game-start tick for minute series fallback.

    Returns:
        Typed player, interval, objective and event inputs for assembly.
    """
    (
        scoreboard,
        kill_ticks,
        death_ticks,
        assist_ticks,
        resource_indices,
        lane_samples,
        interval_samples,
        starting_items,
        combat_name_updates,
        starting_item_order,
    ) = native.take_player_records()
    (
        tower_kills,
        barracks_kills,
        roshan_kills,
        tormentor_kills,
        aegis_events,
        shrine_kills,
        banner_plants,
        courier_deaths,
    ) = native.take_objectives()
    (
        courier,
        draft,
        neutral_creeps,
        camp_stacks,
        stack_credits,
        runes,
        buybacks,
        ward_events,
        chat,
        neutral_items,
        chat_events,
        smoke_game_times,
    ) = native.take_misc()
    hero_visibility_events = [
        HeroVisibilityEvent(*row) for row in native.take_hero_visibility(_VISIBILITY_STATES)
    ]
    entity_visibility_events: list[EntityVisibilityEvent] = []
    while vis_chunk := native.take_entity_visibility_chunk(
        _VisibilityChunkSize, _VISIBILITY_STATES
    ):
        entity_visibility_events.extend(EntityVisibilityEvent(*row) for row in vis_chunk)

    return NativeInputs(
        player_ext=NativePlayerInputs(
            snapshots=_player_snapshots(native, minute=False),
            _minute_snaps=_player_snapshots(native, minute=True),
            _game_start_tick=game_start_tick,
            scoreboard=scoreboard,
            kill_ticks=kill_ticks,
            death_ticks=death_ticks,
            assist_ticks=assist_ticks,
            _resource_index_by_id=(
                dict(enumerate(resource_indices)) if resource_indices is not None else {}
            ),
            lane_samples=lane_samples,
            interval_samples=interval_samples,
        ),
        interval_ext=_interval_inputs(native),
        obj_ext=NativeObjectiveInputs(
            tower_kills=[TowerKill(*row) for row in tower_kills],
            barracks_kills=[BarracksKill(*row) for row in barracks_kills],
            roshan_kills=[RoshanKill(*row) for row in roshan_kills],
            tormentor_kills=[TormentorKill(*row) for row in tormentor_kills],
            aegis_events=[AegisEvent(*row) for row in aegis_events],
            shrine_kills=[ShrineKill(*row) for row in shrine_kills],
            banner_plants=[BannerPlant(*row) for row in banner_plants],
            courier_deaths=[CourierDeath(*row) for row in courier_deaths],
        ),
        courier_ext=NativeCourierInputs([CourierSnapshot(*row) for row in courier]),
        draft_ext=NativeDraftInputs([DraftEvent(*row) for row in draft]),
        neutral_camp_ext=NativeCampInputs(
            creeps=[NeutralCreep(*row) for row in neutral_creeps],
            candidates=[CampStack(*row) for row in camp_stacks],
            credits=[StackCredit(*row) for row in stack_credits],
        ),
        runes=[Rune(*row) for row in runes],
        buyback_spends=[BuybackSpend(*row) for row in buybacks],
        hero_visibility_events=hero_visibility_events,
        entity_visibility_events=entity_visibility_events,
        starting_items=starting_items,
        combat_name_updates=combat_name_updates,
        starting_item_order=starting_item_order,
        ward_events=ward_events,
        chat=chat,
        neutral_items=neutral_items,
        chat_events=chat_events,
        smoke_game_times=smoke_game_times,
    )
