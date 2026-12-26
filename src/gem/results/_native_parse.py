"""Feed native replay records into Python result models."""

from __future__ import annotations

import logging
import os
from dataclasses import dataclass, field
from errno import ENOENT
from pathlib import Path
from typing import TYPE_CHECKING, Any

from gem.binary.stream import _MAGIC_S2
from gem.catalog import hero_id
from gem.catalog.map import load_neutral_camp_centers
from gem.catalog.units import ANCIENTS
from gem.combat.log import CombatLogEntry, CombatLogSource, CombatLogType
from gem.errors import ReplayDataError, TruncatedReplayError
from gem.extractors.courier import CourierSnapshot
from gem.extractors.draft import _HERO_ID_TO_NPC, DraftEvent
from gem.extractors.fights import (
    Fight,
    FightPlayer,
    OpenDotaTeamfight,
    OpenDotaTeamfightPlayer,
)
from gem.extractors.neutral_camps import CampStack, NeutralCreep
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
from gem.extractors.runes import Rune
from gem.extractors.wards import WardEvent
from gem.proto.dota_gcmessages_common_pb2 import CMsgDOTAMatch
from gem.proto.dota_match_metadata_pb2 import CDOTAMatchMetadataFile
from gem.proto.dota_usermessages_pb2 import CDOTAUserMsg_FoundNeutralItem
from gem.replays._messages import neutral_item_found_event
from gem.results._native_collectors import _VISIBILITY_STATES
from gem.results.assembly import (
    _apply_match_details_match_scalars,
    _apply_match_details_scalars,
    _apply_roster,
    _player_slot_to_player_id,
)
from gem.results.derived import float32_json, kda
from gem.results.models import (
    AssistLogEntry,
    BuybackEvent,
    ChatEntry,
    EntityVisibilityEvent,
    GoldLedger,
    GoldLedgerSnapshot,
    HeroVisibilityEvent,
    NeutralItemFoundEvent,
    ParsedMatch,
    SmokeEvent,
    SmokeParticipant,
    VisionModifierCloseEvidence,
    VisionModifierEvent,
    VisionModifierLifecycleStatus,
    VisionModifierPairingIssue,
    VisionModifierPairingStatus,
    VisionModifierSemantic,
    VisionModifierTeamSource,
)
from gem.results.state import StateConfig, resolve_state_layers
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

_VISION_SEMANTICS = (
    VisionModifierSemantic.DIRECT_TARGET_REVEAL,
    VisionModifierSemantic.REVEAL_AURA,
    VisionModifierSemantic.AURA_CARRIER,
    VisionModifierSemantic.OTHER_VISION_RELEVANT,
)

_VISION_LIFECYCLES = (
    VisionModifierLifecycleStatus.REMOVED,
    VisionModifierLifecycleStatus.EXPIRED,
    VisionModifierLifecycleStatus.OPEN,
    VisionModifierLifecycleStatus.INCOMPLETE,
)

_VISION_CLOSE_EVIDENCES = (
    VisionModifierCloseEvidence.OBSERVED,
    VisionModifierCloseEvidence.DURATION_INFERRED,
    VisionModifierCloseEvidence.UNOBSERVED,
    VisionModifierCloseEvidence.AMBIGUOUS,
)

_VISION_PAIRING_STATUSES = (
    VisionModifierPairingStatus.EXACT,
    VisionModifierPairingStatus.UNIQUE_FALLBACK,
    VisionModifierPairingStatus.AMBIGUOUS,
    VisionModifierPairingStatus.UNMATCHED,
)

_VISION_TEAM_SOURCES = (
    VisionModifierTeamSource.PROTOCOL,
    VisionModifierTeamSource.SNAPSHOT_FALLBACK,
    VisionModifierTeamSource.UNKNOWN,
)

_HERO_CATALOG_ITEMS: list[tuple[int, str]] = list(_HERO_ID_TO_NPC.items())
_ANCIENT_NAMES: list[str] = list(ANCIENTS.keys())
_CAMP_CENTRES: list[tuple[int, float, float]] | None = None


def _camp_centres() -> list[tuple[int, float, float]]:
    global _CAMP_CENTRES
    if _CAMP_CENTRES is None:
        _CAMP_CENTRES = [(camp, x, y) for camp, (x, y) in load_neutral_camp_centers().items()]
    return _CAMP_CENTRES


@dataclass(slots=True)
class NativeReplayState:
    """Terminal replay facts and metadata for Python postgame overlays."""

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


def _neutral_item(tick: int, data: bytes) -> NeutralItemFoundEvent:
    return neutral_item_found_event(tick, CDOTAUserMsg_FoundNeutralItem.FromString(data))


def _require_native_parser() -> Callable[..., Any]:
    try:
        from _gem_native import parse_assembled_match
    except ImportError as error:
        raise RuntimeError(
            "Replay parsing requires the gem native extension. "
            "Reinstall gem-dota from a compatible wheel or build it with a Rust toolchain."
        ) from error
    return parse_assembled_match


def _gold_ledger(raw: tuple[Any, list[tuple[Any, ...]]] | None) -> GoldLedger | None:
    if raw is None:
        return None
    final_row, per_min_rows = raw
    return GoldLedger(
        final=GoldLedgerSnapshot(*final_row) if final_row is not None else None,
        per_minute=[GoldLedgerSnapshot(*row) for row in per_min_rows],
    )


def _smoke_event(row: tuple[Any, ...]) -> SmokeEvent:
    (
        tick,
        activator,
        team,
        smoked,
        x,
        y,
        activation_x,
        activation_y,
        participants,
        activation_game_time_s,
    ) = row
    return SmokeEvent(
        tick=tick,
        activator=activator,
        team=team,
        smoked=smoked,
        x=x,
        y=y,
        activation_x=activation_x,
        activation_y=activation_y,
        participants=[SmokeParticipant(*p) for p in participants],
        activation_game_time_s=activation_game_time_s,
    )


def _fight(row: tuple[Any, ...]) -> Fight:
    (
        start_tick,
        end_tick,
        last_death_tick,
        deaths,
        first_death_tick,
        radiant_kills,
        dire_kills,
        winner,
        centroid_x,
        centroid_y,
        centroid_n,
        players,
    ) = row
    return Fight(
        start_tick=start_tick,
        end_tick=end_tick,
        last_death_tick=last_death_tick,
        deaths=deaths,
        first_death_tick=first_death_tick,
        radiant_kills=radiant_kills,
        dire_kills=dire_kills,
        winner=winner,
        centroid_x=centroid_x,
        centroid_y=centroid_y,
        centroid_n=centroid_n,
        players=[FightPlayer(*p) for p in players],
    )


def _opendota_teamfight(row: tuple[Any, ...]) -> OpenDotaTeamfight:
    start, end, last_death, deaths, players = row
    return OpenDotaTeamfight(
        start=start,
        end=end,
        last_death=last_death,
        deaths=deaths,
        players=[OpenDotaTeamfightPlayer(*p) for p in players],
    )


def build_parsed_match(
    state: NativeReplayState,
    roster: tuple[Any, Any],
    combat_log: list[CombatLogEntry],
    player_combat_logs: list[tuple[list[CombatLogEntry], ...]],
    hero_visibility_events: list[HeroVisibilityEvent],
    entity_visibility_events: list[EntityVisibilityEvent],
    body: dict[str, Any],
) -> ParsedMatch:
    """Wire the Rust-assembled payload and Python postgame overlays into ParsedMatch.

    Kept as a module-level function named ``build_parsed_match`` because
    ``scripts/profile_parser.py --mode memory`` monkeypatches it.
    """
    match_details = state.match_details
    duration = state.duration_s or 0
    if match_details is not None and match_details.HasField("duration"):
        duration = int(match_details.duration)

    wards = [WardEvent(*row) for row in body["wards"]]

    match = ParsedMatch(
        match_id=state.match_id,
        game_mode=state.game_mode,
        leagueid=state.leagueid,
        radiant_win=body["radiant_win"],
        game_start_tick=state.game_start_tick,
        game_end_tick=state.tick,
        post_game_tick=state.post_game_tick,
        game_clock=state.game_clock,
        duration=duration,
        radiant_score=body["radiant_score"],
        dire_score=body["dire_score"],
        first_blood_time=body["first_blood_time"],
        tower_status_radiant=body["tower_status_radiant"],
        tower_status_dire=body["tower_status_dire"],
        barracks_status_radiant=body["barracks_status_radiant"],
        barracks_status_dire=body["barracks_status_dire"],
        game_times_min=body["game_times_min"],
        radiant_gold_adv=body["radiant_gold_adv"],
        radiant_xp_adv=body["radiant_xp_adv"],
        towers=[TowerKill(*row) for row in body["towers"]],
        barracks=[BarracksKill(*row) for row in body["barracks"]],
        roshans=[RoshanKill(*row) for row in body["roshans"]],
        aegis_events=[AegisEvent(*row) for row in body["aegis_events"]],
        tormentors=[TormentorKill(*row) for row in body["tormentors"]],
        shrines=[ShrineKill(*row) for row in body["shrines"]],
        banner_plants=[BannerPlant(*row) for row in body["banner_plants"]],
        courier_deaths=[CourierDeath(*row) for row in body["courier_deaths"]],
        objectives=body["objectives"],
        runes=[Rune(*row) for row in body["runes"]],
        wards=wards,
        combat_log=combat_log,
        chat=[ChatEntry(*row) for row in body["chat"]],
        courier_snapshots=[CourierSnapshot(*row) for row in body["courier_snapshots"]],
        neutral_item_finds=[_neutral_item(*row) for row in body["neutral_items"]],
        neutral_creeps=[NeutralCreep(*row) for row in body["neutral_creeps"]],
        camp_stacks=[CampStack(*row) for row in body["camp_stacks"]],
        smoke_events=[_smoke_event(row) for row in body["smoke_events"]],
        vision_modifiers=[VisionModifierEvent(*row) for row in body["vision_modifiers"]],
        vision_modifier_pairing_issues=[
            VisionModifierPairingIssue(*row) for row in body["vision_modifier_pairing_issues"]
        ],
        hero_visibility_events=hero_visibility_events,
        entity_visibility_events=entity_visibility_events,
        draft=[DraftEvent(*row) for row in body["draft"]],
        fights=[_fight(row) for row in body["fights"]],
        opendota_teamfights=[_opendota_teamfight(row) for row in body["opendota_teamfights"]],
        parse_error=repr(state.parse_error) if state.parse_error is not None else None,
        truncated_at_tick=state.truncated_at_tick,
    )

    for pid, (pdata, logs) in enumerate(zip(body["players"], player_combat_logs, strict=True)):
        pp = match.players[pid]
        kills_log, purchase_log, runes_log, buyback_log = logs

        pp.player_id = pid
        pp.hero_name = pdata["hero_name"]
        pp.team = pdata["team"]
        pp.times = pdata["times"]
        pp.gold_t = pdata["gold_t"]
        pp.total_earned_gold_t = pdata["total_earned_gold_t"]
        pp.net_worth_t = pdata["net_worth_t"]
        pp.lh_t = pdata["lh_t"]
        pp.dn_t = pdata["dn_t"]
        pp.xp_t = pdata["xp_t"]
        pp.total_earned_xp_t = pdata["total_earned_xp_t"]
        pp.hp_t = pdata["hp_t"]
        pp.max_hp_t = pdata["max_hp_t"]
        pp.mana_t = pdata["mana_t"]
        pp.max_mana_t = pdata["max_mana_t"]
        pp.times_min = pdata["times_min"]
        pp.game_times_min = pdata["game_times_min"]
        pp.gold_t_min = pdata["gold_t_min"]
        pp.total_earned_gold_t_min = pdata["total_earned_gold_t_min"]
        pp.total_earned_xp_t_min = pdata["total_earned_xp_t_min"]
        pp.net_worth_t_min = pdata["net_worth_t_min"]
        pp.lh_t_min = pdata["lh_t_min"]
        pp.dn_t_min = pdata["dn_t_min"]
        pp.xp_t_min = pdata["xp_t_min"]
        pp.tower_damage_t_min = pdata["tower_damage_t_min"]
        pp.camps_stacked_t_min = pdata["camps_stacked_t_min"]
        pp.total_hero_damage_t_min = pdata["total_hero_damage_t_min"]
        pp.total_hero_healing_t_min = pdata["total_hero_healing_t_min"]
        pp.total_deaths_t_min = pdata["total_deaths_t_min"]
        pp.total_stuns_t_min = pdata["total_stuns_t_min"]
        pp.position_log = pdata["position_log"]
        pp._ability_snapshots = pdata["_ability_snapshots"]
        pp.final_items = pdata["final_items"]
        pp.level = pdata["level"]

        pp.obs_log = [wards[i] for i in pdata["obs_log_indices"]]
        pp.sen_log = [wards[i] for i in pdata["sen_log_indices"]]
        pp.obs_left_log = pdata["obs_left_log"]
        pp.sen_left_log = pdata["sen_left_log"]
        pp.obs = pdata["obs"]
        pp.sen = pdata["sen"]

        pp.damage = pdata["damage"]
        pp.damage_taken = pdata["damage_taken"]
        pp.damage_by_type = pdata["damage_by_type"]
        pp.damage_taken_by_type = pdata["damage_taken_by_type"]
        pp.damage_inflictor = pdata["damage_inflictor"]
        pp.damage_inflictor_received = pdata["damage_inflictor_received"]
        pp.damage_targets = pdata["damage_targets"]
        pp.ability_targets = pdata["ability_targets"]
        pp.hero_hits = pdata["hero_hits"]
        pp.max_hero_hit = pdata["max_hero_hit"]
        pp.healing = pdata["healing"]
        pp.ability_uses = pdata["ability_uses"]
        pp.item_uses = pdata["item_uses"]
        pp.gold_reasons = pdata["gold_reasons"]
        pp.xp_reasons = pdata["xp_reasons"]
        pp.kills_log = kills_log
        pp.purchase_log = purchase_log
        pp.runes_log = runes_log
        pp.buyback_log = buyback_log
        pp.buybacks = [BuybackEvent(*row) for row in pdata["buybacks"]]
        pp.assists_log = [AssistLogEntry(*row) for row in pdata["assists_log"]]
        pp.multi_kills = pdata["multi_kills"]
        pp.kill_streaks = pdata["kill_streaks"]
        pp.killed_by = pdata["killed_by"]
        pp.lane_pos = pdata["lane_pos"]
        pp.stuns_dealt = pdata["stuns_dealt"]
        pp.kills = pdata["kills"]
        pp.deaths = pdata["deaths"]
        pp.assists = pdata["assists"]
        pp.lane = pdata["lane"]
        pp.lane_role = pdata["lane_role"]
        pp.is_roaming = pdata["is_roaming"]
        pp.lane_last_hits = pdata["lane_last_hits"]
        pp.lane_denies = pdata["lane_denies"]
        pp.lane_total_gold = pdata["lane_total_gold"]
        pp.lane_total_xp = pdata["lane_total_xp"]
        pp.lane_efficiency_pct = pdata["lane_efficiency_pct"]
        pp.lane_gold_adv = pdata["lane_gold_adv"]
        pp.lane_xp_adv = pdata["lane_xp_adv"]
        pp.net_worth = pdata["net_worth"]
        pp.gold = pdata["gold"]
        pp.gold_spent = pdata["gold_spent"]
        pp.gold_ledger = _gold_ledger(pdata["gold_ledger"])
        pp.last_hits = pdata["last_hits"]
        pp.denies = pdata["denies"]
        pp.camps_stacked = pdata["camps_stacked"]
        pp.creeps_stacked = pdata["creeps_stacked"]
        pp.obs_placed = pdata["obs_placed"]
        pp.sen_placed = pdata["sen_placed"]
        pp.rune_pickups = pdata["rune_pickups"]
        pp.tower_kills = pdata["tower_kills"]
        pp.buyback_count = pdata["buyback_count"]
        pp.is_radiant = pdata["is_radiant"]
        pp.win = pdata["win"]
        pp.hero_damage = pdata["hero_damage"]
        pp.tower_damage = pdata["tower_damage"]
        pp.hero_healing = pdata["hero_healing"]
        pp.killed = pdata["killed"]
        pp.ancient_kills = pdata["ancient_kills"]
        pp.neutral_kills = pdata["neutral_kills"]
        pp.lane_kills = pdata["lane_kills"]
        pp.courier_kills = pdata["courier_kills"]
        pp.observer_kills = pdata["observer_kills"]
        pp.sentry_kills = pdata["sentry_kills"]
        pp.roshan_kills = pdata["roshan_kills"]
        pp.life_state_dead = pdata["life_state_dead"]
        pp.firstblood_claimed = pdata["firstblood_claimed"]
        pp.purchase = pdata["purchase"]
        pp.purchase_time = pdata["purchase_time"]
        pp.first_purchase_time = pdata["first_purchase_time"]
        pp.purchase_tpscroll = pdata["purchase_tpscroll"]
        pp.purchase_ward_observer = pdata["purchase_ward_observer"]
        pp.purchase_ward_sentry = pdata["purchase_ward_sentry"]
        pp.observer_uses = pdata["observer_uses"]
        pp.sentry_uses = pdata["sentry_uses"]
        pp.observers_placed = pdata["observers_placed"]

        pp.hero_id = hero_id(pp.hero_name) if pp.hero_name else 0
        pp.kda = kda(pp.kills, pp.deaths, pp.assists)
        if match.duration > 0:
            pp.kills_per_min = pp.kills / (match.duration / 60)
        pp.teamfight_participation = float32_json(pdata["raw_teamfight_participation"])

    _apply_match_details_scalars(match, match_details)

    match_metadata = state.match_metadata
    metadata = getattr(match_metadata, "metadata", None)
    for team in getattr(metadata, "teams", []) or []:
        for metadata_player in getattr(team, "players", []) or []:
            metadata_player_id = _player_slot_to_player_id(metadata_player.player_slot)
            if metadata_player_id is not None:
                match.players[metadata_player_id].ability_upgrades_arr = list(
                    metadata_player.ability_upgrades
                )

    _apply_roster(match, roster)
    _apply_match_details_match_scalars(match, match_details)
    return match


def parse_native(path: str | Path, *, state: bool | StateConfig = False) -> ParsedMatch:
    """Parse and assemble a replay in Rust, then materialize Python result models."""
    state_layers = resolve_state_layers(state)
    parse_assembled_match = _require_native_parser()

    try:
        if state_layers is None:
            native = parse_assembled_match(
                path, _HERO_CATALOG_ITEMS, _camp_centres(), _ANCIENT_NAMES
            )
        else:
            native = parse_assembled_match(
                path,
                _HERO_CATALOG_ITEMS,
                _camp_centres(),
                _ANCIENT_NAMES,
                state_layers,
                state.movement_hz if isinstance(state, StateConfig) else None,
                isinstance(state, StateConfig) and state.estimate_tracking,
                isinstance(state, StateConfig) and state.capture_vitals,
            )
    except FileNotFoundError as error:
        raise FileNotFoundError(ENOENT, os.strerror(ENOENT), str(Path(path))) from error
    header = native.take_header()
    if header is None:
        raise RuntimeError("native replay header already drained")
    state_index = native.take_state_index() if state_layers is not None else None
    replay_state, roster = _replay_state(header, path)
    if replay_state.parse_error is not None:
        logger.warning(
            "Replay stream ended early at tick %d: %r",
            replay_state.tick,
            replay_state.parse_error,
        )

    combat_log, player_combat_logs = native.take_combat_log(
        CombatLogEntry, _COMBAT_LOG_TYPES, _COMBAT_LOG_SOURCES
    )
    hero_vis, entity_vis = native.take_visibility(
        HeroVisibilityEvent, EntityVisibilityEvent, _VISIBILITY_STATES
    )
    body = native.take_body(
        _COMBAT_LOG_SOURCES,
        _VISION_SEMANTICS,
        _VISION_LIFECYCLES,
        _VISION_CLOSE_EVIDENCES,
        _VISION_PAIRING_STATUSES,
        _VISION_TEAM_SOURCES,
    )
    del native

    match = build_parsed_match(
        state=replay_state,
        roster=roster,
        combat_log=combat_log,
        player_combat_logs=player_combat_logs,
        hero_visibility_events=hero_vis,
        entity_visibility_events=entity_vis,
        body=body,
    )
    match._state_index = state_index
    return match
