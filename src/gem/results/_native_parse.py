"""Feed native replay records into the shared Python result assembly."""

from __future__ import annotations

import logging
import os
from collections import defaultdict
from dataclasses import dataclass, field
from errno import ENOENT
from pathlib import Path
from typing import TYPE_CHECKING, Any

from gem.binary.stream import _MAGIC_S2
from gem.catalog.map import load_neutral_camp_centers
from gem.combat.aggregator import _CombatAggregator
from gem.combat.log import CombatLogEntry, CombatLogSource, CombatLogType
from gem.errors import ReplayDataError, TruncatedReplayError
from gem.extractors.draft import _HERO_ID_TO_NPC
from gem.extractors.smoke_vision import SmokeExtractor, VisionModifierExtractor
from gem.extractors.wards import WardEvent
from gem.proto.dota_gcmessages_common_pb2 import CMsgDOTAMatch
from gem.proto.dota_match_metadata_pb2 import CDOTAMatchMetadataFile
from gem.proto.dota_usermessages_pb2 import CDOTAUserMsg_ChatEvent, CDOTAUserMsg_FoundNeutralItem
from gem.replays._messages import neutral_item_found_event
from gem.results._native_collectors import NativeInputs, collect_native_inputs
from gem.results.assembly import _ChatEventTime, build_parsed_match
from gem.results.models import ChatEntry, NeutralItemFoundEvent, ParsedMatch
from gem.state.game_clock import GameClock, GamePause

if TYPE_CHECKING:
    from collections.abc import Callable

logger = logging.getLogger(__name__)

_COMBAT_LOG_TYPES = (
    CombatLogType.DAMAGE,
    CombatLogType.HEAL,
    CombatLogType.MODIFIER_ADD,
    CombatLogType.MODIFIER_REMOVE,
    CombatLogType.DEATH,
    CombatLogType.ABILITY,
    CombatLogType.ITEM,
    CombatLogType.GOLD,
    CombatLogType.XP,
    CombatLogType.PURCHASE,
    CombatLogType.BUYBACK,
    CombatLogType.MULTIKILL,
    CombatLogType.KILLSTREAK,
    CombatLogType.NEUTRAL_CAMP_STACK,
    CombatLogType.PICKUP_RUNE,
    CombatLogType.UNKNOWN,
)

_COMBAT_LOG_SOURCES = (
    CombatLogSource.S1_GAME_EVENT,
    CombatLogSource.S2_DIRECT,
    CombatLogSource.S2_BULK,
    CombatLogSource.UNKNOWN,
)


@dataclass(slots=True)
class NativeReplayState:
    """Terminal replay facts and callback source for Python post-processing."""

    tick: int
    match_id: int
    game_mode: int
    leagueid: int
    radiant_win: bool | None
    post_game_tick: int | None
    duration_s: int | None
    opendota_start_s: int | None
    combat_log_start_s: int | None
    combat_log_time_s: int | None
    game_clock: GameClock
    match_details: CMsgDOTAMatch | None
    match_metadata: CDOTAMatchMetadataFile | None
    parse_error: ReplayDataError | None
    truncated_at_tick: int | None
    game_time_s: int | None = None
    entity_manager: None = None
    callbacks: list[Callable[[CombatLogEntry], None]] = field(default_factory=list)

    @property
    def game_start_tick(self) -> int | None:
        return self.game_clock.game_start_tick

    def on_combat_log_entry(self, callback: Callable[[CombatLogEntry], None]) -> None:
        self.callbacks.append(callback)


class _CombatHeroNames(dict[str, int]):
    def _hero_to_pid(self, npc_name: str) -> int | None:
        player_id = self.get(npc_name)
        return self.get(npc_name.lower()) if player_id is None else player_id


def _replay_state(
    header: tuple[Any, ...], path: str | Path
) -> tuple[NativeReplayState, tuple[Any, Any]]:
    progress, terminal, clock_state, combat_clock, error_diag, summaries, roster = header
    tick, _, message, truncated_at = progress
    match_id, mode, league, win, post_game, od_start, duration = terminal
    start_tick, start_time, net_offset, pauses = clock_state
    combat_start, combat_end = combat_clock
    kind, magic, stream_error = error_diag
    details, metadata = summaries
    error: ReplayDataError | None = None
    if message is not None:
        if kind == "truncated":
            error = TruncatedReplayError(message)
        elif kind == "empty":
            error = ReplayDataError(f"empty replay file: {path}")
        elif magic is not None:
            error = ReplayDataError(f"unexpected magic: expected {_MAGIC_S2!r}, got {magic!r}")
        else:
            error = ReplayDataError(stream_error or message)
    state = NativeReplayState(
        tick=tick,
        match_id=match_id,
        game_mode=mode,
        leagueid=league,
        radiant_win=win,
        post_game_tick=post_game,
        duration_s=duration,
        opendota_start_s=od_start,
        combat_log_start_s=combat_start,
        combat_log_time_s=combat_end,
        game_clock=GameClock(
            game_start_tick=start_tick,
            game_start_time_s=start_time,
            net_tick_offset=net_offset,
            pauses=[GamePause(*pause) for pause in pauses],
        ),
        match_details=CMsgDOTAMatch.FromString(details) if details is not None else None,
        match_metadata=CDOTAMatchMetadataFile.FromString(metadata)
        if metadata is not None
        else None,
        parse_error=error,
        truncated_at_tick=truncated_at,
    )
    return state, roster


def _combat_entries(
    native: Any,
    state: NativeReplayState,
    inputs: NativeInputs,
) -> tuple[_CombatAggregator, list[CombatLogEntry]]:
    names = _CombatHeroNames()
    aggregator = _CombatAggregator(names)
    all_entries = []
    updates: dict[int, list[tuple[str, int]]] = defaultdict(list)
    for index, hero, player in inputs.combat_name_updates:
        updates[index].append((hero, player))
    items: dict[int, list[tuple[int | None, tuple[int, int | None, str, str]]]] = defaultdict(list)
    for (index, player_id), item in zip(
        inputs.starting_item_order, inputs.starting_items, strict=True
    ):
        items[index].append((player_id, item))
    smoke_times = dict(inputs.smoke_game_times)

    index = 0
    while chunk := native.take_combat_log_chunk(2048, _COMBAT_LOG_TYPES, _COMBAT_LOG_SOURCES):
        for row in chunk:
            for player_id, item in items.get(index, ()):
                all_entries.append(_starting_item(aggregator, player_id, item))
            if index in updates:
                names.update(updates[index])
            entry = CombatLogEntry(*row)
            aggregator.on_entry(entry)
            all_entries.append(entry)
            state.game_time_s = smoke_times.get(index)
            for callback in state.callbacks:
                callback(entry)
            index += 1

    all_entries.extend(
        _starting_item(aggregator, player_id, item) for player_id, item in items[index]
    )
    names.update(updates[index])
    return aggregator, all_entries


def _starting_item(
    aggregator: _CombatAggregator,
    player_id: int | None,
    item: tuple[int, int | None, str, str],
) -> CombatLogEntry:
    tick, game_time_s, hero, name = item
    entry = CombatLogEntry(
        tick=tick,
        game_time_s=game_time_s,
        log_type=CombatLogType.PURCHASE,
        target_name=hero,
        value_name=name,
    )
    if player_id is not None:
        aggregator._agg(player_id).purchase_log.append(entry)
    return entry


def _chat_event(tick: int, raw_s: int | None, data: bytes) -> _ChatEventTime:
    event = CDOTAUserMsg_ChatEvent.FromString(data)
    return _ChatEventTime(
        event.type, event.playerid_1, event.value, tick, raw_s, player_id_2=event.playerid_2
    )


def _neutral_item(tick: int, data: bytes) -> NeutralItemFoundEvent:
    return neutral_item_found_event(tick, CDOTAUserMsg_FoundNeutralItem.FromString(data))


def _require_native_parser() -> Callable[..., Any]:
    try:
        from _gem_native import parse_match
    except ImportError as error:
        raise RuntimeError(
            "Replay parsing requires the gem native extension. "
            "Reinstall gem-dota from a compatible wheel or build it with a Rust toolchain."
        ) from error
    return parse_match


def parse_native(path: str | Path) -> ParsedMatch:
    """Parse a replay once in Rust and assemble its records in Python."""
    parse_match = _require_native_parser()

    camps = [(camp, x, y) for camp, (x, y) in load_neutral_camp_centers().items()]
    try:
        native = parse_match(path, list(_HERO_ID_TO_NPC.items()), camps)
    except FileNotFoundError as error:
        raise FileNotFoundError(ENOENT, os.strerror(ENOENT), str(Path(path))) from error
    header = native.take_header()
    if header is None:
        raise RuntimeError("native replay header already drained")
    state, roster = _replay_state(header, path)
    if state.parse_error is not None:
        logger.warning("Replay stream ended early at tick %d: %r", state.tick, state.parse_error)
    inputs = collect_native_inputs(native, state.game_start_tick)
    smoke = SmokeExtractor(inputs.player_ext)
    vision = VisionModifierExtractor(inputs.player_ext)
    smoke.attach(state)
    vision.attach(state)
    try:
        combat_agg, combat_log = _combat_entries(native, state, inputs)
    finally:
        state.callbacks.clear()
    ward_events = [WardEvent(*row) for row in inputs.ward_events]
    chat_entries = [ChatEntry(*row) for row in inputs.chat]
    neutral_items = [_neutral_item(*row) for row in inputs.neutral_items]
    chat_events = [_chat_event(*row) for row in inputs.chat_events]
    del native

    return build_parsed_match(
        parser=state,
        player_ext=inputs.player_ext,
        obj_ext=inputs.obj_ext,
        ward_ext=ward_events,
        courier_ext=inputs.courier_ext,
        draft_ext=inputs.draft_ext,
        combat_agg=combat_agg,
        all_entries=combat_log,
        chat_entries=chat_entries,
        smoke_events=smoke.finalize(),
        vision_modifier_events=vision.finalize(),
        neutral_item_finds=neutral_items,
        interval_ext=inputs.interval_ext,
        hero_visibility_events=inputs.hero_visibility_events,
        vision_modifier_pairing_issues=vision.pairing_issues,
        entity_visibility_events=inputs.entity_visibility_events,
        buyback_spends=inputs.buyback_spends,
        chat_event_times=chat_events,
        runes=inputs.runes,
        neutral_camp_ext=inputs.neutral_camp_ext,
        roster=roster,
    )
