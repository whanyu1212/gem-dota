"""Adapt native collector rows to the Python result assembly inputs.

Reference: crates/gem-py/src/collectors.rs and the matching Python extractors.
"""

from __future__ import annotations

from dataclasses import dataclass
from typing import Any, Protocol, TypedDict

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


class _PlayerRows(TypedDict):
    starting_items: list[_StartingItem]
    scoreboard: dict[int, tuple[int, int, int]]
    kill_ticks: list[_ScoreboardRise]
    death_ticks: list[_ScoreboardRise]
    lane_samples: list[tuple[int, int, float, float, tuple[int, int]]]
    interval_samples: list[IntervalSample]


class _ObjectiveRows(TypedDict):
    tower_kills: list[tuple[int, int, str, str, str, int | None]]
    barracks_kills: list[tuple[int, int, str, str, str, int | None]]
    roshan_kills: list[tuple[int, str, int, list[str], str, int | None]]
    tormentor_kills: list[tuple[int, str, int, int, int | None, list[str]]]
    aegis_events: list[tuple[int, int, str]]
    shrine_kills: list[tuple[int, int]]
    banner_plants: list[tuple[int, int, int, float | None, float | None]]
    courier_deaths: list[tuple[int, str, str]]


class _CollectorRows(Protocol):
    def player_records(self) -> _PlayerRows: ...
    def player_snapshot_len(self, minute: bool) -> int: ...
    def player_snapshots(self, start: int, count: int, minute: bool) -> list[dict[str, Any]]: ...
    def interval_snapshots(
        self,
    ) -> list[
        tuple[
            int, int, int, int, int, int, str, tuple[int, int, int, int, int], _NativeLedger | None
        ]
    ]: ...
    def interval_players(self) -> list[_IntervalPlayerRow]: ...
    def interval_team_slots(self) -> list[tuple[int, int, int]]: ...
    def gold_final(self) -> list[tuple[int, int, int, int, int, _NativeLedger | None]]: ...
    def objectives(self) -> _ObjectiveRows: ...
    def draft(self) -> list[tuple[int, int, int, str, bool, int]]: ...
    def courier(self) -> list[tuple[int, int, int, bool, float | None, float | None]]: ...
    def runes(
        self,
    ) -> list[
        tuple[int, int, float | None, float | None, int | None, RuneOutcome, int | None, int | None]
    ]: ...
    def buybacks(self) -> list[tuple[int, int, int, int, int | None, int | None]]: ...
    def neutral_creeps(self) -> list[tuple[int | None, int, int | None]]: ...
    def camp_stacks(self) -> list[tuple[int, int | None, str | None, int, int]]: ...
    def stack_credits(self) -> list[tuple[int, int, int, int]]: ...
    def hero_visibility(self) -> list[tuple[int, int, str, int, int, str, str]]: ...
    def entity_visibility(
        self,
    ) -> list[tuple[int, int, int, str, str, int | None, bool, str, str]]: ...


@dataclass(slots=True)
class NativePlayerInputs(_PlayerSnapshotSeries):
    """Player data after the native collector has finished."""

    snapshots: list[PlayerStateSnapshot]
    _minute_snaps: list[PlayerStateSnapshot]
    _game_start_tick: int | None
    scoreboard: dict[int, tuple[int, int, int]]
    kill_ticks: list[_ScoreboardRise]
    death_ticks: list[_ScoreboardRise]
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


def _player_snapshots(native: _CollectorRows, minute: bool) -> list[PlayerStateSnapshot]:
    # Limit the number of intermediate PyO3 dictionaries kept alive together.
    batch_size = 256
    return [
        PlayerStateSnapshot(**row)
        for start in range(0, native.player_snapshot_len(minute), batch_size)
        for row in native.player_snapshots(start, batch_size, minute)
    ]


def _ledger(values: _NativeLedger) -> LedgerValues:
    required, optional = values
    return tuple(required), tuple(optional)


def _interval_inputs(native: _CollectorRows) -> NativeIntervalInputs:
    snapshots = [
        IntervalSnapshot(
            tick,
            time_s,
            player_id,
            player_slot,
            team,
            team_slot,
            hero_name,
            *metrics,
            _ledger(ledger) if ledger is not None else None,
        )
        for tick, time_s, player_id, player_slot, team, team_slot, hero_name, metrics, ledger in (
            native.interval_snapshots()
        )
    ]
    final_ledgers = {
        player_id: (tick, time_s, _ledger(ledger))
        for tick, time_s, player_id, _, _, ledger in native.gold_final()
        if ledger is not None
    }
    team_slots: dict[tuple[int, int], int] = {}
    for team, team_slot, player_id in native.interval_team_slots():
        team_slots.setdefault((team, team_slot), player_id)
    return NativeIntervalInputs(snapshots, final_ledgers, native.interval_players(), team_slots)


def collect_native_inputs(native: _CollectorRows, game_start_tick: int | None) -> NativeInputs:
    """Convert native collector output for the shared match assembler.

    Args:
        native: Records from the completed native replay.
        game_start_tick: The observed game-start tick for minute series fallback.

    Returns:
        Typed player, interval, objective and event inputs for assembly.
    """
    players = native.player_records()
    objectives = native.objectives()
    return NativeInputs(
        player_ext=NativePlayerInputs(
            snapshots=_player_snapshots(native, minute=False),
            _minute_snaps=_player_snapshots(native, minute=True),
            _game_start_tick=game_start_tick,
            scoreboard=players["scoreboard"],
            kill_ticks=players["kill_ticks"],
            death_ticks=players["death_ticks"],
            lane_samples=[
                (pid, seconds, x, y) for pid, seconds, x, y, _ in players["lane_samples"]
            ],
            interval_samples=players["interval_samples"],
        ),
        interval_ext=_interval_inputs(native),
        obj_ext=NativeObjectiveInputs(
            tower_kills=[TowerKill(*row) for row in objectives["tower_kills"]],
            barracks_kills=[BarracksKill(*row) for row in objectives["barracks_kills"]],
            roshan_kills=[RoshanKill(*row) for row in objectives["roshan_kills"]],
            tormentor_kills=[TormentorKill(*row) for row in objectives["tormentor_kills"]],
            aegis_events=[AegisEvent(*row) for row in objectives["aegis_events"]],
            shrine_kills=[ShrineKill(*row) for row in objectives["shrine_kills"]],
            banner_plants=[BannerPlant(*row) for row in objectives["banner_plants"]],
            courier_deaths=[CourierDeath(*row) for row in objectives["courier_deaths"]],
        ),
        courier_ext=NativeCourierInputs([CourierSnapshot(*row) for row in native.courier()]),
        draft_ext=NativeDraftInputs([DraftEvent(*row) for row in native.draft()]),
        neutral_camp_ext=NativeCampInputs(
            creeps=[NeutralCreep(*row) for row in native.neutral_creeps()],
            candidates=[CampStack(*row) for row in native.camp_stacks()],
            credits=[StackCredit(*row) for row in native.stack_credits()],
        ),
        runes=[Rune(*row) for row in native.runes()],
        buyback_spends=[BuybackSpend(*row) for row in native.buybacks()],
        hero_visibility_events=[
            HeroVisibilityEvent(
                tick, pid, hero_name, index, serial, VisibilityState(radiant), VisibilityState(dire)
            )
            for tick, pid, hero_name, index, serial, radiant, dire in native.hero_visibility()
        ],
        entity_visibility_events=[
            EntityVisibilityEvent(
                tick,
                index,
                serial,
                cls,
                name,
                team,
                active,
                VisibilityState(radiant),
                VisibilityState(dire),
            )
            for tick, index, serial, cls, name, team, active, radiant, dire in native.entity_visibility()
        ],
        starting_items=players["starting_items"],
    )
