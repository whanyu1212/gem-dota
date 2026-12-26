"""High-level public API for Dota 2 Source 2 replay parsing.

Public API
----------
``parse(path)``
    Parse a replay and return a :class:`ParsedMatch`.

``parse_to_dataframe(path)``
    Parse a replay and return a dict of pandas DataFrames.

``parse_many(source)``
    Parse multiple replays in parallel; return ``list[ParseResult]``.

``parse_many_to_parquet(source, output_dir)``
    Parse multiple replays and write each to its own parquet subdirectory.

``read_parquet_table(output_dir, table)``
    Load one table across every replay written by ``parse_many_to_parquet``.

``fetch_replay(match_id, out_dir)``
    Download and decompress a replay from OpenDota in one call.

``fetch_replay_url(match_id)``
    Fetch the replay download URL for a match from the OpenDota API.

``download_and_decompress(match_id, replay_url, out_dir)``
    Download and decompress a ``.dem.bz2`` to a ``.dem`` file.

``net_worth_at(player, tick)``
    Return the closest sampled net worth for a player at a tick.

``ward_vision_impact(ward, match)``
    Count distinct enemy heroes spotted by an observer ward.

``is_active_fight_participant(player_stats)``
    Check if a player actively participated in a fight.

``find_fights(match, window_s=15, radius=3000.0)``
    Regroup a parsed match's hero deaths into fights with your own settings.

``format_npc_name(name)``
    Convert an NPC entity name to a human-readable label.

``build_farming_routes(match, ...)``
    Build sampled camp-route segments with explicit evidence provenance.

``build_rosh_conversions(match)``
    Summarize each Roshan kill, its Aegis lifecycle, and the window that followed.

``build_smoke_analysis(match)``
    Summarize exact smoke modifier lifecycles and supporting evidence.

``build_fight_positioning(match)``
    Build bounded spatial and visibility snapshots for detected fights.

``build_fight_timeline(match, start_tick, end_tick)``
    Turn a window's combat log into casts with their hits, damage, modifiers,
    deaths, kill rewards and buybacks.

``analyze(match)``
    Run every default post-parse analysis and return a ``MatchAnalysis``.

``to_json(match, analysis=...)`` / ``to_dict(match)``
    Serialize a parsed match (optionally with analysis) to versioned JSON or plain dicts.

``resolve_pick_team(event, players)``
    Resolve the team (Radiant/Dire) for a draft pick/ban event.
"""

from __future__ import annotations

from collections.abc import Iterable
from importlib.metadata import PackageNotFoundError, version as _pkg_version
from pathlib import Path
from typing import TYPE_CHECKING

import gem.catalog as catalog  # re-export so `gem.catalog.hero_display()` works
import gem.constants as constants  # re-export so `gem.constants.hero_display()` works
from gem.analysis import (
    DEFAULT_FARMING_ROUTE_CONFIG,
    MAP_REGIONS,
    AbilityCast,
    AegisFateSource,
    DirectTargetRevealEvidence,
    EngagementStartSource,
    EvidenceCompleteness,
    FarmingBoundaryReason,
    FarmingCampZone,
    FarmingEvidenceStrength,
    FarmingRoute,
    FarmingRouteConfig,
    FarmingRoutePoint,
    FarmingRouteSegment,
    FightPositioning,
    FightPositionSnapshot,
    FightTimeline,
    HeroPositionEvidence,
    HeroSighting,
    HeroVisibilityIndex,
    HeroVisibilityInterval,
    MatchAnalysis,
    PointVisionAssessment,
    PointVisionGap,
    PointVisionSource,
    PointVisionStatus,
    RoshConversion,
    RoshDifferentialProfile,
    RoshFightEvidence,
    RoshFightRelation,
    RoshTeamAttributionSource,
    RoshTimelineEvent,
    SampledPosition,
    SmokeAnalysis,
    SmokeGroupStatus,
    SmokeLifecycleStatus,
    SmokeMemberAnalysis,
    SnapshotKind,
    TeamPositionSummary,
    ability_level_at_tick,
    analyze,
    assess_point_vision,
    build_farming_routes,
    build_fight_positioning,
    build_fight_timeline,
    build_rosh_conversions,
    build_smoke_analysis,
    bundle as _bundle,
    entity_visibility_at,
    fight_at_tick,
    find_fights,
    format_npc_name,
    group_ability_hits,
    hero_visibility_at,
    heroes_near,
    is_active_fight_participant,
    net_worth_at,
    position_at_tick,
    position_sample_at_tick,
    region_of,
    ward_vision_impact,
)
from gem.catalog import hero_npc_name
from gem.combat.log import CombatLogSource
from gem.errors import ReplayDataError, TruncatedReplayError
from gem.extractors.draft import resolve_pick_team
from gem.extractors.fights import (
    Fight,
    FightPlayer,
    OpenDotaTeamfight,
    OpenDotaTeamfightPlayer,
    detect_opendota_teamfights,
)
from gem.replays.batch import (
    ParseResult,
    parse_many,
    parse_many_to_parquet,
    read_parquet_table,
)
from gem.replays.fetch import (
    apply_api_rates,
    download_and_decompress,
    enrich_with_api_rates,
    fetch_opendota_match,
    fetch_replay,
    fetch_replay_url,
)
from gem.results.models import (
    AssistLogEntry,
    BannerPlant,
    BuybackEvent,
    CampStack,
    ChatEntry,
    EntityVisibilityEvent,
    GoldLedger,
    GoldLedgerSnapshot,
    HeroVisibilityEvent,
    NeutralCreep,
    NeutralItemFoundEvent,
    ParsedMatch,
    ParsedPlayer,
    Rune,
    SmokeEvent,
    SmokeParticipant,
    VisibilityState,
    VisionModifierCloseEvidence,
    VisionModifierEvent,
    VisionModifierLifecycleStatus,
    VisionModifierPairingIssue,
    VisionModifierPairingStatus,
    VisionModifierSemantic,
    VisionModifierTeamSource,
)
from gem.results.perspective import HeroVitals, TeamGameState, TeamHeroState
from gem.results.projectiles import (
    LinearFlight,
    LinearLaunch,
    ProjectileControlPoint,
    ProjectileDestroy,
    ProjectileDodge,
    ProjectileState,
    TrackingEstimate,
    TrackingLaunch,
)
from gem.results.serialization import (
    SCHEMA_VERSION,
    to_dict,
    to_json,
)
from gem.results.state import (
    DEFAULT_STATE_LAYERS,
    VALID_STATE_LAYERS,
    ActiveModifier,
    BuildingState,
    Cooldown,
    CourierInventory,
    CourierItem,
    CourierState,
    CreepState,
    GameState,
    GlyphState,
    HeroFacing,
    HeroInventory,
    HeroState,
    HeroTimer,
    InventoryItem,
    Movement,
    RuneState,
    StateConfig,
    Teleport,
    UnitState,
    WardState,
)
from gem.results.state_export import STATE_SCHEMA_VERSION, iter_state_batches, write_state_parquet
from gem.results.team_combat import EnemyItemKnowledge, TeamCombatEvent
from gem.results.team_entities import TeamEntityState
from gem.state.game_clock import GameClock, GamePause, parse_timestamp

try:
    __version__ = _pkg_version("gem-dota")
except PackageNotFoundError:  # editable/uninstalled checkout
    __version__ = "0.0.0+local"

if TYPE_CHECKING:
    import pandas as pd


def parse(path: str | Path, *, state: bool | StateConfig = False) -> ParsedMatch:
    """Parse a Dota 2 replay in Rust and assemble structured match data.

    Args:
        path: Path to the ``.dem`` replay file.
        state: Opt-in point-in-time world-state reconstruction backing
            :meth:`ParsedMatch.at`. Pass ``True`` for the default layers
            (``heroes``, ``wards``, ``runes``, ``couriers``, ``buildings``, ``units``) or a
            :class:`StateConfig` to pick layers or enable movement with
            ``StateConfig(movement_hz=15)``. Select ``"creeps"`` explicitly to retain
            living lane and siege creeps with packet-level positions. Select
            ``"projectiles"`` for observed launches and linear flights. Set
            ``estimate_tracking=True`` separately for tracking estimates. Defaults to
            ``False`` (zero extra memory or parse overhead).

    Returns:
        A :class:`ParsedMatch` with all extracted data populated. Partial
        matches include the replay error and the last parsed tick.
    """
    from gem.results._native_parse import parse_native

    return parse_native(path, state=state)


def find_player(match: ParsedMatch, hero: str) -> ParsedPlayer | None:
    """Look up a player by hero name.

    Accepts display names (``"Axe"``, ``"Anti-Mage"``), NPC names
    (``"npc_dota_hero_axe"``), or bare NPC suffixes (``"axe"``).

    Args:
        match: A parsed replay.
        hero: Hero display name, NPC name, or bare suffix.

    Returns:
        The matching :class:`ParsedPlayer`, or ``None`` if not found.
    """
    if hero.startswith("npc_dota_hero_"):
        npc = hero
    else:
        npc = hero_npc_name(hero) or f"npc_dota_hero_{hero.lower()}"
    return next((p for p in match.players if p.hero_name == npc), None)


def parse_to_json(
    path: str | Path,
    *,
    analyze: bool = False,
    include_combat_log: bool = True,
    include_entity_visibility: bool = True,
    indent: int | None = None,
    sort_keys: bool = False,
) -> str:
    """Parse a replay and return the result as JSON.

    Args:
        path: Path to the ``.dem`` replay file.
        analyze: Also run :func:`gem.analyze` and embed its results under the
            top-level ``analysis`` key.
        include_combat_log: Whether to include the top-level ``combat_log``
            stream (default ``True``). When ``False``, the key is omitted.
        include_entity_visibility: Whether to include the top-level
            ``entity_visibility_events`` stream (default ``True``). When
            ``False``, the key is omitted.
        indent: Indentation passed to :func:`json.dumps`.
        sort_keys: Whether to sort object keys.

    Returns:
        JSON string in the :func:`to_json` layout.
    """
    match = parse(path)
    analysis = _bundle.analyze(match) if analyze else None
    return to_json(
        match,
        analysis=analysis,
        include_combat_log=include_combat_log,
        include_entity_visibility=include_entity_visibility,
        indent=indent,
        sort_keys=sort_keys,
    )


def parse_to_dataframe(
    path: str | Path,
    *,
    include: Iterable[str] = (),
    tables: Iterable[str] | None = None,
) -> dict[str, pd.DataFrame]:
    """Parse a replay and return flat tabular projections as pandas DataFrames.

    Convenience wrapper around :func:`parse` and
    :func:`gem.results.dataframes.build_dataframes`.

    Args:
        path: Path to the ``.dem`` replay file.
        include: Optional table groups to add: ``"analysis"`` (farming,
            Roshan and fight-positioning tables), ``"gold_ledger"``
            (per-player earned/spent gold breakdown), and/or ``"opendota"``
            (OpenDota-shaped objective/teamfight views).
        tables: Optional explicit table names to build (from
            :data:`gem.results.dataframes.ALL_TABLES`). When provided, replaces
            :data:`~gem.results.dataframes.CORE_TABLES` as the base selection
            (skipping unselected tables such as ``"combat_log"``); any groups
            in ``include`` are added on top, and optional tables named here do
            not require ``include``.

    Returns:
        Dictionary of DataFrames, each led by a ``match_id`` column. When
        ``tables`` is ``None``, all core tables are present:

        - ``"match"``, ``"player_summary"`` (one row per player),
          ``"player_timeseries"`` (player x sample tick), ``"players_minute"``,
          ``"player_breakdowns"`` (long-form per-player dict stats)
        - ``"positions"``, ``"radiant_advantage"``, ``"combat_log"``,
          ``"wards"``, ``"objectives"``, ``"chat"``, ``"draft"``
        - ``"fights"``, ``"fight_players"``, ``"smoke_events"``,
          ``"smoke_members"``, ``"courier_snapshots"``, ``"neutral_item_finds"``
        - ``"hero_visibility_events"``, ``"entity_visibility"``,
          ``"vision_modifiers"``, ``"vision_modifier_pairing_issues"``
        - per-player event logs (kills/assists/purchases/runes/buybacks)

    Raises:
        ValueError: If ``include`` names an unknown group or ``tables`` names
            an unknown table.
    """
    from gem.results.dataframes import _resolve_tables, build_dataframes

    resolved_tables = _resolve_tables(include=include, tables=tables)
    return build_dataframes(parse(path), tables=resolved_tables)


def to_parquet(
    match: ParsedMatch,
    output_dir: str | Path,
    *,
    include: Iterable[str] = (),
    tables: Iterable[str] | None = None,
    index: bool = False,
) -> list[Path]:
    """Export DataFrame projections for a parsed match to parquet files.

    One parquet file is written per DataFrame key as ``<key>.parquet``.

    Args:
        match: Parsed replay output.
        output_dir: Directory to write parquet files into.
        include: Optional table groups to add (see :func:`parse_to_dataframe`).
        tables: Optional explicit table names to export (see
            :func:`parse_to_dataframe`).
        index: Whether to include the DataFrame index in parquet output.

    Returns:
        List of parquet file paths written.

    Raises:
        ImportError: If no parquet engine (``pyarrow``/``fastparquet``) is installed.
        ValueError: If ``include`` names an unknown group or ``tables`` names
            an unknown table.
    """
    from gem.results.dataframes import (
        _iter_table_columns,
        _resolve_tables,
        _write_parquet_table,
    )

    resolved_tables = _resolve_tables(include=include, tables=tables)
    out = Path(output_dir)
    out.mkdir(parents=True, exist_ok=True)

    written: list[Path] = []
    for key, cols, schema in _iter_table_columns(match, tables=resolved_tables):
        file_path = out / f"{key}.parquet"
        _write_parquet_table(cols, schema, file_path, index=index)
        written.append(file_path)
    return written


def parse_to_parquet(
    path: str | Path,
    output_dir: str | Path,
    *,
    include: Iterable[str] = (),
    tables: Iterable[str] | None = None,
    index: bool = False,
) -> list[Path]:
    """Parse a replay and export DataFrame projections to parquet files."""
    from gem.results.dataframes import _resolve_tables

    resolved_tables = _resolve_tables(include=include, tables=tables)
    return to_parquet(
        parse(path),
        output_dir,
        tables=resolved_tables,
        index=index,
    )


# Re-export for convenience
__all__ = [
    "__version__",
    "parse",
    "to_dict",
    "to_json",
    "SCHEMA_VERSION",
    "STATE_SCHEMA_VERSION",
    "iter_state_batches",
    "write_state_parquet",
    "parse_to_json",
    "parse_to_dataframe",
    "to_parquet",
    "parse_to_parquet",
    "ParseResult",
    "ReplayDataError",
    "TruncatedReplayError",
    "parse_many",
    "parse_many_to_parquet",
    "read_parquet_table",
    "ParsedMatch",
    "ParsedPlayer",
    "OpenDotaTeamfight",
    "OpenDotaTeamfightPlayer",
    "ChatEntry",
    "NeutralItemFoundEvent",
    "AssistLogEntry",
    "BuybackEvent",
    "GoldLedger",
    "GoldLedgerSnapshot",
    "BannerPlant",
    "Rune",
    "NeutralCreep",
    "CampStack",
    "GameClock",
    "GamePause",
    "parse_timestamp",
    "StateConfig",
    "DEFAULT_STATE_LAYERS",
    "VALID_STATE_LAYERS",
    "GameState",
    "EnemyItemKnowledge",
    "TeamCombatEvent",
    "TeamEntityState",
    "TeamGameState",
    "TeamHeroState",
    "HeroVitals",
    "UnitState",
    "CreepState",
    "ProjectileState",
    "LinearLaunch",
    "LinearFlight",
    "TrackingLaunch",
    "TrackingEstimate",
    "ProjectileDestroy",
    "ProjectileDodge",
    "ProjectileControlPoint",
    "BuildingState",
    "GlyphState",
    "HeroState",
    "ActiveModifier",
    "Teleport",
    "Cooldown",
    "HeroFacing",
    "Movement",
    "HeroTimer",
    "HeroInventory",
    "InventoryItem",
    "WardState",
    "RuneState",
    "CourierState",
    "CourierInventory",
    "CourierItem",
    "SmokeEvent",
    "SmokeParticipant",
    "find_player",
    "hero_npc_name",
    "position_at_tick",
    "position_sample_at_tick",
    "SampledPosition",
    "group_ability_hits",
    "AbilityCast",
    "AegisFateSource",
    "fight_at_tick",
    "find_fights",
    "Fight",
    "FightPlayer",
    "heroes_near",
    "region_of",
    "MAP_REGIONS",
    "ability_level_at_tick",
    "assess_point_vision",
    "PointVisionStatus",
    "PointVisionSource",
    "PointVisionGap",
    "DirectTargetRevealEvidence",
    "EngagementStartSource",
    "EvidenceCompleteness",
    "FightPositionSnapshot",
    "HeroPositionEvidence",
    "PointVisionAssessment",
    "VisionModifierEvent",
    "VisionModifierPairingIssue",
    "VisionModifierSemantic",
    "VisionModifierLifecycleStatus",
    "VisionModifierCloseEvidence",
    "VisionModifierPairingStatus",
    "VisionModifierTeamSource",
    "CombatLogSource",
    "HeroVisibilityEvent",
    "HeroSighting",
    "HeroVisibilityIndex",
    "HeroVisibilityInterval",
    "EntityVisibilityEvent",
    "VisibilityState",
    "hero_visibility_at",
    "entity_visibility_at",
    "net_worth_at",
    "ward_vision_impact",
    "is_active_fight_participant",
    "detect_opendota_teamfights",
    "format_npc_name",
    "DEFAULT_FARMING_ROUTE_CONFIG",
    "FarmingBoundaryReason",
    "FarmingCampZone",
    "FarmingEvidenceStrength",
    "FarmingRoute",
    "FarmingRouteConfig",
    "FarmingRoutePoint",
    "FarmingRouteSegment",
    "build_farming_routes",
    "RoshTimelineEvent",
    "SmokeAnalysis",
    "SmokeGroupStatus",
    "SmokeLifecycleStatus",
    "SmokeMemberAnalysis",
    "SnapshotKind",
    "TeamPositionSummary",
    "FightPositioning",
    "RoshConversion",
    "RoshDifferentialProfile",
    "RoshFightEvidence",
    "RoshFightRelation",
    "RoshTeamAttributionSource",
    "build_rosh_conversions",
    "build_smoke_analysis",
    "build_fight_positioning",
    "FightTimeline",
    "build_fight_timeline",
    "MatchAnalysis",
    "analyze",
    "resolve_pick_team",
    "catalog",
    "constants",
    "fetch_replay",
    "fetch_replay_url",
    "download_and_decompress",
    "fetch_opendota_match",
    "apply_api_rates",
    "enrich_with_api_rates",
]
