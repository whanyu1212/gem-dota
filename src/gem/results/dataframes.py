"""DataFrame conversion for :class:`ParsedMatch` output.

Converts the structured output of :func:`gem.parse` into flat pandas
DataFrames for tabular and cross-match analysis. The default (core) tables
hold only primitive cells and carry a leading ``match_id`` column so they can
be concatenated across replays. Nested post-parse analysis records are
available as opt-in groups; their full-fidelity form is the dataclass/JSON
output.

Reference: odota/parser CreateParsedDataBlob.java (pinned revision in
CLAUDE.md) for the OpenDota-compatible per-player field names.
"""

from __future__ import annotations

import functools
import json
import math
import numbers
import operator
import sys
import types
from collections.abc import Iterable, Iterator, Sequence
from dataclasses import asdict, fields
from enum import Enum
from pathlib import Path
from typing import TYPE_CHECKING, Any, Literal, Union, get_args, get_origin, get_type_hints

if TYPE_CHECKING:
    import pandas as pd

    from gem.combat.log import CombatLogEntry
    from gem.extractors.courier import CourierSnapshot
    from gem.results.models import (
        EntityVisibilityEvent,
        HeroVisibilityEvent,
        ParsedMatch,
    )

# Nullable pandas dtypes. Every table column is cast to one of these, so a
# column keeps the same dtype (and Parquet type) whether the match leaves it
# empty, all-missing, or fully populated.
_INT = "Int64"
_FLOAT = "Float64"
_BOOL = "boolean"
_STR = "string"

_ColumnData = dict[str, Any]
_TableColumns = tuple[str, _ColumnData, dict[str, str]]

# Hero entity state in ``player_timeseries`` (the dense samples only).
_HERO_STATE_SERIES = {"hp": _INT, "max_hp": _INT, "mana": _FLOAT, "max_mana": _FLOAT}

#: Tables returned by :func:`build_dataframes` by default.
CORE_TABLES: tuple[str, ...] = (
    "match",
    "player_summary",
    "player_timeseries",
    "players_minute",
    "player_breakdowns",
    "positions",
    "radiant_advantage",
    "combat_log",
    "wards",
    "objectives",
    "chat",
    "draft",
    "fights",
    "fight_players",
    "smoke_events",
    "smoke_members",
    "courier_snapshots",
    "neutral_item_finds",
    "hero_visibility_events",
    "entity_visibility",
    "vision_modifiers",
    "vision_modifier_pairing_issues",
    "player_kills_log",
    "player_assists_log",
    "player_purchase_log",
    "player_runes_log",
    "player_buyback_log",
)

#: Opt-in table groups, selected with ``build_dataframes(match, include=[...])``.
OPTIONAL_GROUPS: dict[str, tuple[str, ...]] = {
    "analysis": (
        "fight_positioning",
        "roshan_conversions",
        "roshan_conversion_fights",
        "farming_routes",
        "farming_route_segments",
        "farming_route_points",
    ),
    "opendota": (
        "opendota_objectives",
        "opendota_teamfights",
    ),
    "gold_ledger": (
        "player_gold_ledger",
        "player_gold_ledger_minutes",
    ),
}

#: Every known DataFrame table name (core + all optional groups), in canonical order.
ALL_TABLES: tuple[str, ...] = CORE_TABLES + tuple(
    table for group_tables in OPTIONAL_GROUPS.values() for table in group_tables
)

_CORE_TABLES_SET: frozenset[str] = frozenset(CORE_TABLES)
_ALL_TABLES_SET: frozenset[str] = frozenset(ALL_TABLES)
_ANALYSIS_TABLES_SET: frozenset[str] = frozenset(OPTIONAL_GROUPS["analysis"])
_OPENDOTA_TABLES_SET: frozenset[str] = frozenset(OPTIONAL_GROUPS["opendota"])
_GOLD_LEDGER_TABLES_SET: frozenset[str] = frozenset(OPTIONAL_GROUPS["gold_ledger"])

# Per-player scalar fields exported once per player in ``player_summary``.
_PLAYER_SUMMARY_FIELDS: tuple[str, ...] = (
    "player_id",
    "player_name",
    "hero_name",
    "hero_id",
    "steam_id",
    "account_id",
    "team",
    "is_radiant",
    "win",
    "level",
    "kills",
    "deaths",
    "assists",
    "kda",
    "kills_per_min",
    "last_hits",
    "denies",
    "net_worth",
    "gold_per_min",
    "xp_per_min",
    "total_gold",
    "total_xp",
    "gold_spent",
    "hero_damage",
    "tower_damage",
    "hero_healing",
    "stuns_dealt",
    "teamfight_participation",
    "firstblood_claimed",
    "lane",
    "lane_role",
    "is_roaming",
    "lane_last_hits",
    "lane_denies",
    "lane_total_gold",
    "lane_total_xp",
    "lane_efficiency_pct",
    "lane_gold_adv",
    "lane_xp_adv",
    "camps_stacked",
    "creeps_stacked",
    "obs_placed",
    "sen_placed",
    "observers_placed",
    "observer_uses",
    "sentry_uses",
    "purchase_tpscroll",
    "purchase_ward_observer",
    "purchase_ward_sentry",
    "rune_pickups",
    "tower_kills",
    "roshan_kills",
    "ancient_kills",
    "neutral_kills",
    "lane_kills",
    "courier_kills",
    "observer_kills",
    "sentry_kills",
    "buyback_count",
    "life_state_dead",
    "aghanims_scepter",
    "aghanims_shard",
    "moonshard",
    "gold",
)

# Per-player dict fields exported in long form in ``player_breakdowns``.
# Two-level ``outer -> {inner: value}`` dicts fill the ``subkey`` column.
_PLAYER_BREAKDOWN_FIELDS: tuple[str, ...] = (
    "damage",
    "damage_taken",
    "damage_inflictor",
    "damage_inflictor_received",
    "damage_targets",
    "ability_targets",
    "hero_hits",
    "healing",
    "killed",
    "killed_by",
    "multi_kills",
    "kill_streaks",
    "ability_uses",
    "item_uses",
    "purchase",
    "purchase_time",
    "first_purchase_time",
    "gold_reasons",
    "xp_reasons",
    "lane_pos",
)

# ``FightPlayer`` dict fields left out of ``fight_players``.
_FIGHT_PLAYER_DICTS: frozenset[str] = frozenset({"ability_uses", "item_uses"})

_MATCH_FIELDS: tuple[str, ...] = (
    "match_id",
    "game_mode",
    "leagueid",
    "radiant_win",
    "game_start_tick",
    "game_end_tick",
    "post_game_tick",
    "tower_status_radiant",
    "tower_status_dire",
    "barracks_status_radiant",
    "barracks_status_dire",
)

_OBJECTIVES_SCHEMA: dict[str, str] = {
    "type": _STR,
    "tick": _INT,
    "team": _INT,
    "name": _STR,
    "killer": _STR,
    "killer_source": _STR,
    "killer_team": _INT,
    "kill_number": _INT,
    "drops": _STR,
    "killer_player_id": _INT,
    "player_id": _INT,
    "event_type": _STR,
    "x": _FLOAT,
    "y": _FLOAT,
}

_OPENDOTA_OBJECTIVES_SCHEMA: dict[str, str] = {
    "time": _INT,
    "type": _STR,
    "key": _STR,
    "unit": _STR,
    "slot": _INT,
    "player_slot": _INT,
    "team": _INT,
    "killer": _INT,
    "value": _INT,
    "victim_player_slot": _INT,
}

_POSITIONING_SCHEMA: dict[str, str] = {
    "fight_index": _INT,
    "fight_start_tick": _INT,
    "engagement_start_tick": _INT,
    "first_death_tick": _INT,
    "fight_end_tick": _INT,
    "engagement_start_source": _STR,
    "snapshot_kind": _STR,
    "snapshot_tick": _INT,
    "player_id": _INT,
    "player_name": _STR,
    "hero_name": _STR,
    "team": _INT,
    "active_participant": _BOOL,
    "near_fight": _BOOL,
    "x": _FLOAT,
    "y": _FLOAT,
    "sample_tick": _INT,
    "sample_age_ticks": _INT,
    "visibility": _STR,
    "distance_to_team_centroid": _FLOAT,
    "nearest_ally_distance": _FLOAT,
    "nearest_enemy_distance": _FLOAT,
    "active_smoke_activation_tick": _INT,
    "active_reveal_modifiers": _STR,
    "evidence_gaps": _STR,
    "radiant_expected_count": _INT,
    "radiant_positioned_count": _INT,
    "radiant_unpositioned_count": _INT,
    "radiant_completeness": _STR,
    "radiant_centroid_x": _FLOAT,
    "radiant_centroid_y": _FLOAT,
    "radiant_rms_spread": _FLOAT,
    "dire_expected_count": _INT,
    "dire_positioned_count": _INT,
    "dire_unpositioned_count": _INT,
    "dire_completeness": _STR,
    "dire_centroid_x": _FLOAT,
    "dire_centroid_y": _FLOAT,
    "dire_rms_spread": _FLOAT,
    "centroid_distance": _FLOAT,
    "active_participant_centroid_x": _FLOAT,
    "active_participant_centroid_y": _FLOAT,
}

_ROSHAN_CONVERSION_SCHEMA: dict[str, str] = {
    "rosh_number": _INT,
    "rosh_tick": _INT,
    "killer_name": _STR,
    "roshan_team": _INT,
    "roshan_team_source": _STR,
    "conversion_team": _INT,
    "conversion_team_source": _STR,
    "holder_player_id": _INT,
    "holder_name": _STR,
    "aegis_pickup_tick": _INT,
    "aegis_end_tick": _INT,
    "aegis_eval_end_tick": _INT,
    "aegis_fate": _STR,
    "aegis_fate_source": _STR,
    "aegis_fate_inferred": _BOOL,
    "first_engagement_tick": _INT,
    "first_fight_tick": _INT,
    "first_objective_tick": _INT,
    "fight_count": _INT,
    "fight_differential": _INT,
    "conversion_towers": _INT,
    "opponent_towers": _INT,
    "unattributed_towers": _INT,
    "conversion_barracks": _INT,
    "opponent_barracks": _INT,
    "unattributed_barracks": _INT,
    "conversion_structure_value": _INT,
    "opponent_structure_value": _INT,
    "structure_delta": _INT,
    "net_worth_advantage_start": _INT,
    "net_worth_advantage_end": _INT,
    "net_worth_swing": _INT,
    "net_worth_swing_per_minute": _FLOAT,
    "xp_advantage_start": _INT,
    "xp_advantage_end": _INT,
    "xp_swing": _INT,
    "xp_swing_per_minute": _FLOAT,
    "conversion_forward_wards": _INT,
    "opponent_forward_wards": _INT,
    "forward_ward_delta": _INT,
    "conversion_tormentors": _INT,
    "opponent_tormentors": _INT,
    "unattributed_tormentors": _INT,
    "tormentor_delta": _INT,
    "analysis_status": _STR,
    "analysis_status_reasons": _STR,
    "drops": _STR,
}

_ROSHAN_FIGHT_SCHEMA: dict[str, str] = {
    "rosh_number": _INT,
    "fight_index": _INT,
    "relation": _STR,
    "engagement_start_tick": _INT,
    "engagement_start_source": _STR,
    "first_death_tick": _INT,
    "fight_end_tick": _INT,
    "winner": _STR,
    "deaths": _INT,
    "conversion_participant_ids": _STR,
    "opponent_participant_ids": _STR,
    "unknown_participant_ids": _STR,
}

_FARMING_ROUTE_SCHEMA: dict[str, str] = {
    "player_id": _INT,
    "hero_name": _STR,
    "team": _INT,
    "camp_catalog_version": _INT,
    "camp_map_patch": _STR,
    "camp_topology_patch": _STR,
    "status": _STR,
    "status_reasons": _STR,
    "segment_count": _INT,
    "point_count": _INT,
}

_FARMING_SEGMENT_SCHEMA: dict[str, str] = {
    "player_id": _INT,
    "hero_name": _STR,
    "team": _INT,
    "segment_index": _INT,
    "camp_id": _INT,
    "camp_type": _STR,
    "start_tick": _INT,
    "end_tick": _INT,
    "duration_seconds": _FLOAT,
    "start_reason": _STR,
    "end_reason": _STR,
    "sample_count": _INT,
    "in_zone_sample_count": _INT,
    "position_coverage": _FLOAT,
    "max_sample_gap_ticks": _INT,
    "micro_exit_merged": _BOOL,
    "neutral_kills": _INT,
    "neutral_damage": _INT,
    "window_xp_delta": _INT,
    "window_total_earned_gold_delta": _INT,
    "resource_start_sample_tick": _INT,
    "resource_end_sample_tick": _INT,
    "evidence_strength": _STR,
    "evidence_reasons": _STR,
    "evidence_gaps": _STR,
    "distance_travelled": _FLOAT,
    "camp_owner_team": _INT,
    "camp_lane": _STR,
    "camp_area": _STR,
    "camp_catalog_version": _INT,
    "camp_map_patch": _STR,
    "camp_topology_patch": _STR,
}

_FARMING_POINT_SCHEMA: dict[str, str] = {
    "player_id": _INT,
    "hero_name": _STR,
    "team": _INT,
    "segment_index": _INT,
    "tick": _INT,
    "x": _FLOAT,
    "y": _FLOAT,
    "camp_id": _INT,
    "camp_type": _STR,
    "inside_base_zone": _BOOL,
    "boundary_before": _STR,
}


def build_dataframes(
    match: ParsedMatch,
    *,
    include: Iterable[str] = (),
    tables: Iterable[str] | None = None,
) -> dict[str, pd.DataFrame]:
    """Convert a :class:`ParsedMatch` into a dict of flat pandas DataFrames.

    Every table starts with a ``match_id`` column (``0`` when the replay does
    not carry one). Tables contain only primitive cells: list-valued fields
    are joined with ``";"`` and per-player dict fields are exported in long
    form in ``player_breakdowns``. Every column has a fixed nullable dtype
    (``Int64``, ``Float64``, ``boolean``, or ``string``) taken from the source
    dataclass type hints or the table's declared schema, so a table has the
    same columns and Parquet schema for every match, even an empty one.
    Missing values are ``pd.NA``.

    Args:
        match: Fully populated :class:`ParsedMatch`.
        include: Optional table groups to add (see :data:`OPTIONAL_GROUPS`).
            ``"analysis"`` runs the post-parse farming, Roshan and
            fight-positioning analyses and flattens them;
            ``"opendota"`` adds the OpenDota-shaped objective and teamfight
            views; ``"gold_ledger"`` adds each player's gold ledger at game
            end and per minute. A single group name may be passed as a plain
            string.
        tables: Optional explicit selection of table names from
            :data:`ALL_TABLES` (a single table name or an iterable of names).
            When provided, only the requested tables are extracted and returned
            (skipping unselected core tables and unselected optional analyses);
            optional tables named here do not require ``include``. When
            ``None`` (default), returns all :data:`CORE_TABLES` plus any
            requested ``include`` groups.

    Returns:
        Dictionary mapping table name to DataFrame in canonical order.

    Raises:
        ValueError: If ``include`` names an unknown group or ``tables`` names
            an unknown table.
    """
    return {
        name: _columns_to_dataframe(cols, schema)
        for name, cols, schema in _iter_table_columns(match, include=include, tables=tables)
    }


def _resolve_include(include: Iterable[str]) -> set[str]:
    groups = {include} if isinstance(include, str) else set(include)
    unknown = groups - OPTIONAL_GROUPS.keys()
    if unknown:
        raise ValueError(
            f"Unknown DataFrame group(s) {sorted(unknown)}; "
            f"expected any of {sorted(OPTIONAL_GROUPS)}"
        )
    return groups


def _resolve_tables(
    *,
    include: Iterable[str] = (),
    tables: Iterable[str] | None = None,
) -> tuple[tuple[str, ...], tuple[str, ...] | None, frozenset[str]]:
    """Validate and resolve ``include`` groups and explicit ``tables`` selection."""
    groups = _resolve_include(include)
    resolved_include = tuple(sorted(groups))
    if tables is None:
        selected: set[str] = set(CORE_TABLES)
        for group in groups:
            selected.update(OPTIONAL_GROUPS[group])
        return resolved_include, None, frozenset(selected)

    requested = {tables} if isinstance(tables, str) else set(tables)
    unknown = requested - _ALL_TABLES_SET
    if unknown:
        raise ValueError(
            f"Unknown DataFrame table(s) {sorted(unknown)}; "
            f"expected any of {sorted(_ALL_TABLES_SET)}"
        )
    selected_frozen = frozenset(requested)
    resolved_tables = tuple(name for name in ALL_TABLES if name in selected_frozen)
    return resolved_include, resolved_tables, selected_frozen


def _join(values: Iterable[Any]) -> str:
    """Join a list-valued field into one ``";"``-separated string cell."""
    return ";".join(str(value) for value in values)


def _unwrap_optional(hint: Any) -> Any:
    origin = get_origin(hint)
    if origin is Union or origin is types.UnionType:
        members = [arg for arg in get_args(hint) if arg is not type(None)]
        if len(members) == 1:
            return _unwrap_optional(members[0])
    return hint


def _hint_dtype(hint: Any) -> str:
    """Map a dataclass field annotation onto its nullable pandas dtype.

    ``X | None`` maps like ``X``, an Enum like its member values, a
    ``Literal`` like its values, and a list/tuple to a string because the
    tables export list-valued fields ``";"``-joined.
    """
    unwrapped = _unwrap_optional(hint)
    origin = get_origin(unwrapped)
    if origin is Literal:
        return _hint_dtype(type(get_args(unwrapped)[0]))
    if origin in (list, tuple):
        return _STR
    if isinstance(unwrapped, type):
        if issubclass(unwrapped, Enum):
            return _hint_dtype(type(next(iter(unwrapped)).value))
        # bool subclasses int, so it must be tested first.
        if issubclass(unwrapped, bool):
            return _BOOL
        if issubclass(unwrapped, int):
            return _INT
        if issubclass(unwrapped, float):
            return _FLOAT
        if issubclass(unwrapped, str):
            return _STR
    raise TypeError(f"No DataFrame dtype for field annotation {hint!r}")


@functools.cache
def _type_hints(cls: type) -> dict[str, Any]:
    return get_type_hints(cls)


@functools.cache
def _cached_field_dtypes(
    cls: type,
    names: tuple[str, ...] | None,
    exclude: frozenset[str],
) -> tuple[tuple[str, str], ...]:
    hints = _type_hints(cls)
    resolved = (
        tuple(item.name for item in fields(cls) if item.name not in exclude)
        if names is None
        else names
    )
    return tuple((name, _hint_dtype(hints[name])) for name in resolved)


def _field_dtypes(
    cls: type, names: Iterable[str] | None = None, *, exclude: Iterable[str] = ()
) -> dict[str, str]:
    """Column dtypes for dataclass fields, derived from the type hints."""
    names_key = None if names is None else tuple(names)
    return dict(_cached_field_dtypes(cls, names_key, frozenset(exclude)))


@functools.cache
def _dataclass_extract_plan(
    cls: type, field_names: tuple[str, ...]
) -> tuple[Any, tuple[int, ...], tuple[int, ...]]:
    """Build a cached C-level attrgetter and transform indices for a dataclass."""
    hints = _type_hints(cls)
    enum_indices: list[int] = []
    seq_indices: list[int] = []
    for idx, name in enumerate(field_names):
        unwrapped = _unwrap_optional(hints[name])
        origin = get_origin(unwrapped)
        if origin in (list, tuple):
            seq_indices.append(idx)
        elif isinstance(unwrapped, type) and issubclass(unwrapped, Enum):
            enum_indices.append(idx)
    getter = operator.attrgetter(*field_names) if field_names else None
    return getter, tuple(enum_indices), tuple(seq_indices)


def _extract_dataclass_columns(
    items: Sequence[Any],
    cls: type,
    field_names: tuple[str, ...],
) -> _ColumnData:
    """Extract columns from flat dataclass instances without ``asdict``/``deepcopy``."""
    if not items:
        return {name: [] for name in field_names}

    getter, enum_indices, seq_indices = _dataclass_extract_plan(cls, field_names)
    if len(field_names) == 1:
        raw_cols: list[Any] = [list(map(getter, items))]
    else:
        raw_cols = list(zip(*map(getter, items), strict=True))

    for idx in enum_indices:
        raw_cols[idx] = [v.value if isinstance(v, Enum) else v for v in raw_cols[idx]]
    for idx in seq_indices:
        raw_cols[idx] = [_join(v) if isinstance(v, (list, tuple)) else v for v in raw_cols[idx]]

    return dict(zip(field_names, raw_cols, strict=True))


def _schema_with_match_id(schema: dict[str, str]) -> dict[str, str]:
    if "match_id" in schema:
        return schema
    return {"match_id": _INT, **schema}


def _match_id_column(match_id: int | None, nrows: int) -> Any:
    if match_id is None:
        return [None] * nrows
    import numpy as np

    return np.full(nrows, match_id, dtype=np.int64)


def _with_match_id(
    name: str,
    cols: _ColumnData,
    schema: dict[str, str],
    match_id: int | None,
    nrows: int,
) -> _TableColumns:
    full_schema = _schema_with_match_id(schema)
    if "match_id" in cols:
        return name, cols, full_schema
    return name, {"match_id": _match_id_column(match_id, nrows), **cols}, full_schema


def _import_pyarrow() -> Any | None:
    try:
        import pyarrow as pa
    except ImportError:
        return None
    return pa


def _import_pyarrow_parquet() -> Any | None:
    try:
        import pyarrow.parquet as pq
    except ImportError:
        return None
    return pq


def _is_missing_scalar(value: Any, pd_na: Any) -> bool:
    if value is None or value is pd_na:
        return True
    if isinstance(value, float):
        return math.isnan(value)
    return (
        isinstance(value, numbers.Real)
        and not isinstance(value, numbers.Integral)
        and math.isnan(value)
    )


def _arrow_type(pa: Any, dtype: str) -> Any:
    if dtype == _INT:
        return pa.int64()
    if dtype == _FLOAT:
        return pa.float64()
    if dtype == _BOOL:
        return pa.bool_()
    if dtype == _STR:
        return pa.string()
    raise TypeError(f"Unsupported nullable DataFrame dtype: {dtype!r}")


def _arrow_array(pa: Any, values: Any, dtype: str) -> Any:
    pa_type = _arrow_type(pa, dtype)
    try:
        arr = pa.array(values, type=pa_type, from_pandas=True)
    except (TypeError, pa.ArrowInvalid, pa.ArrowTypeError):
        pd_mod = sys.modules.get("pandas")
        pd_na = getattr(pd_mod, "NA", None)
        coerced: list[Any]
        if dtype == _INT:
            coerced = [None if _is_missing_scalar(v, pd_na) else int(v) for v in values]
        elif dtype == _FLOAT:
            coerced = [None if _is_missing_scalar(v, pd_na) else float(v) for v in values]
        elif dtype == _BOOL:
            coerced = [None if _is_missing_scalar(v, pd_na) else bool(v) for v in values]
        else:
            coerced = [None if _is_missing_scalar(v, pd_na) else str(v) for v in values]
        arr = pa.array(coerced, type=pa_type, from_pandas=True)

    if dtype == _FLOAT and len(arr) > 0:
        # PyArrow leaves non-float64 NumPy NaNs (e.g. np.float32("nan")) as non-null NaN;
        # normalize any non-null NaNs to Arrow null so pandas Float64 represents them as pd.NA.
        import pyarrow.compute as pc

        nan_mask = pc.is_nan(arr)
        if pc.any(nan_mask).as_py():
            arr = pc.if_else(nan_mask, pa.scalar(None, type=pa_type), arr)
    return arr


def _columns_to_arrow_table(pa: Any, cols: _ColumnData, schema: dict[str, str]) -> Any:
    arrays: list[Any] = []
    pa_fields: list[Any] = []
    for col_name, dtype in schema.items():
        # Pop each input column as it converts so Python lists release promptly.
        values = cols.pop(col_name)
        arrays.append(_arrow_array(pa, values, dtype))
        pa_fields.append(pa.field(col_name, _arrow_type(pa, dtype)))
    return pa.Table.from_arrays(arrays, schema=pa.schema(pa_fields))


@functools.cache
def _arrow_pandas_metadata(schema_items: tuple[tuple[str, str], ...]) -> dict[bytes, bytes] | None:
    """Build exact ``b"pandas"`` schema metadata matching ``DataFrame.to_parquet(index=False)``."""
    import pandas as pd
    import pyarrow as pa

    empty = pd.DataFrame(
        {
            name: pd.Series([], dtype=pd.StringDtype("python") if dtype == _STR else dtype)
            for name, dtype in schema_items
        }
    )
    return pa.Schema.from_pandas(empty, preserve_index=False).metadata


def _arrow_types_mapper(pa: Any, pd_mod: Any) -> Any:
    int_t = pa.int64()
    float_t = pa.float64()
    bool_t = pa.bool_()
    str_t = pa.string()
    large_str_t = pa.large_string()
    mapping = {
        int_t: pd_mod.Int64Dtype(),
        float_t: pd_mod.Float64Dtype(),
        bool_t: pd_mod.BooleanDtype(),
        str_t: pd_mod.StringDtype("python"),
        large_str_t: pd_mod.StringDtype("python"),
    }
    return mapping.get


def _pandas_int_array(values: Any, pd_mod: Any, np_mod: Any, pd_na: Any) -> Any:
    n = len(values)
    if n == 0:
        return pd_mod.arrays.IntegerArray(
            np_mod.empty(0, dtype=np_mod.int64), np_mod.empty(0, dtype=np_mod.bool_), copy=False
        )
    if isinstance(values, np_mod.ndarray) and values.dtype == np_mod.int64:
        return pd_mod.arrays.IntegerArray(values, np_mod.zeros(n, dtype=np_mod.bool_), copy=False)
    arr = np_mod.empty(n, dtype=np_mod.int64)
    mask = np_mod.zeros(n, dtype=np_mod.bool_)
    for i, v in enumerate(values):
        if _is_missing_scalar(v, pd_na):
            mask[i] = True
            arr[i] = 0
        else:
            arr[i] = int(v)
    return pd_mod.arrays.IntegerArray(arr, mask, copy=False)


def _pandas_float_array(values: Any, pd_mod: Any, np_mod: Any, pd_na: Any) -> Any:
    n = len(values)
    if n == 0:
        return pd_mod.arrays.FloatingArray(
            np_mod.empty(0, dtype=np_mod.float64), np_mod.empty(0, dtype=np_mod.bool_), copy=False
        )
    if isinstance(values, np_mod.ndarray) and values.dtype == np_mod.float64:
        return pd_mod.arrays.FloatingArray(values, np_mod.isnan(values), copy=False)
    farr = np_mod.empty(n, dtype=np_mod.float64)
    mask = np_mod.zeros(n, dtype=np_mod.bool_)
    for i, v in enumerate(values):
        if v is None or v is pd_na:
            mask[i] = True
            farr[i] = 0.0
        else:
            fv = float(v)
            if math.isnan(fv):
                mask[i] = True
                farr[i] = 0.0
            else:
                farr[i] = fv
    return pd_mod.arrays.FloatingArray(farr, mask, copy=False)


def _pandas_bool_array(values: Any, pd_mod: Any, np_mod: Any, pd_na: Any) -> Any:
    n = len(values)
    if n == 0:
        return pd_mod.arrays.BooleanArray(
            np_mod.empty(0, dtype=np_mod.bool_), np_mod.empty(0, dtype=np_mod.bool_), copy=False
        )
    if isinstance(values, np_mod.ndarray) and values.dtype == np_mod.bool_:
        return pd_mod.arrays.BooleanArray(values, np_mod.zeros(n, dtype=np_mod.bool_), copy=False)
    barr = np_mod.empty(n, dtype=np_mod.bool_)
    mask = np_mod.zeros(n, dtype=np_mod.bool_)
    for i, v in enumerate(values):
        if _is_missing_scalar(v, pd_na):
            mask[i] = True
            barr[i] = False
        else:
            barr[i] = bool(v)
    return pd_mod.arrays.BooleanArray(barr, mask, copy=False)


def _pandas_string_array(values: Any, pd_mod: Any, np_mod: Any, pd_na: Any) -> Any:
    if len(values) == 0:
        return pd_mod.arrays.StringArray(np_mod.empty(0, dtype=object))
    cleaned = [
        pd_na if _is_missing_scalar(v, pd_na) else (v if type(v) is str else str(v)) for v in values
    ]
    return pd_mod.arrays.StringArray(np_mod.asarray(cleaned, dtype=object))


def _columns_to_dataframe_pandas(cols: _ColumnData, schema: dict[str, str]) -> pd.DataFrame:
    """Build a nullable-typed DataFrame directly via NumPy + pandas extension arrays."""
    import numpy as np
    import pandas as pd

    pd_na = pd.NA
    builders = {
        _INT: _pandas_int_array,
        _FLOAT: _pandas_float_array,
        _BOOL: _pandas_bool_array,
        _STR: _pandas_string_array,
    }
    series_map: dict[str, Any] = {}
    for col_name, dtype in schema.items():
        builder = builders.get(dtype)
        if builder is None:
            raise TypeError(f"Unsupported nullable DataFrame dtype: {dtype!r}")
        series_map[col_name] = builder(cols.pop(col_name), pd, np, pd_na)
    return pd.DataFrame(series_map)


def _columns_to_dataframe(cols: _ColumnData, schema: dict[str, str]) -> pd.DataFrame:
    """Materialize ``cols`` into a pandas DataFrame with ``schema``'s nullable dtypes."""
    import pandas as pd

    pa = _import_pyarrow()
    if pa is not None:
        table = _columns_to_arrow_table(pa, cols, schema)
        return table.to_pandas(types_mapper=_arrow_types_mapper(pa, pd))
    return _columns_to_dataframe_pandas(cols, schema)


def _can_use_direct_pyarrow_parquet(index: bool) -> bool:
    if index:
        return False
    pd_mod = sys.modules.get("pandas")
    if pd_mod is not None:
        to_pq = getattr(pd_mod.DataFrame, "to_parquet", None)
        if not getattr(to_pq, "__module__", "").startswith("pandas."):
            return False
    return True


def _write_parquet_table(
    cols: _ColumnData,
    schema: dict[str, str],
    file_path: Path,
    *,
    index: bool = False,
) -> None:
    """Write one columnar table to Parquet, bypassing pandas when PyArrow is available."""
    if _can_use_direct_pyarrow_parquet(index):
        pa = _import_pyarrow()
        pq = _import_pyarrow_parquet() if pa is not None else None
        if pa is not None and pq is not None:
            table = _columns_to_arrow_table(pa, cols, schema)
            metadata = _arrow_pandas_metadata(tuple(schema.items()))
            if metadata:
                table = table.replace_schema_metadata(metadata)
            pq.write_table(table, file_path)
            return

    df = _columns_to_dataframe(cols, schema)
    try:
        df.to_parquet(file_path, index=index)
    except ImportError as exc:
        raise ImportError(
            "Parquet export requires an optional engine. Install 'pyarrow' or 'fastparquet'."
        ) from exc


@functools.cache
def _enum_value_map(enum_cls: type[Enum]) -> dict[Any, Any]:
    return {member: member.value for member in enum_cls}


def _extend_series(dst: list[Any], src: Sequence[Any], target_len: int, default: Any) -> None:
    src_len = len(src)
    if src_len == target_len:
        dst.extend(src)
    elif src_len > target_len:
        dst.extend(src[:target_len])
    else:
        dst.extend(src)
        dst.extend([default] * (target_len - src_len))


def _combat_log_columns(
    entries: Sequence[CombatLogEntry],
    *,
    player_ids: list[int] | None = None,
    buybacks: Sequence[Any] | None = None,
) -> _ColumnData:
    """Single-pass columnar extraction for ``CombatLogEntry`` tables."""
    from gem.combat.log import CombatLogSource, CombatLogType

    log_type_map = _enum_value_map(CombatLogType)
    source_map = _enum_value_map(CombatLogSource)
    n = len(entries)

    tick = [0] * n
    log_type: list[Any] = [""] * n
    attacker_name = [""] * n
    damage_source_name = [""] * n
    target_name = [""] * n
    inflictor_name = [""] * n
    value = [0] * n
    attacker_is_hero = [False] * n
    target_is_hero = [False] * n
    attacker_is_illusion = [False] * n
    target_is_illusion = [False] * n
    ability_level = [0] * n
    gold_reason = [0] * n
    xp_reason = [0] * n
    value_name = [""] * n
    damage_type = [""] * n
    stun_duration = [0.0] * n
    neutral_camp_type = [0] * n
    neutral_camp_team = [0] * n
    location_x: list[float | None] = [None] * n
    location_y: list[float | None] = [None] * n
    timestamp_s: list[float | None] = [None] * n
    game_time_s: list[int | None] = [None] * n
    will_reincarnate = [False] * n
    visible_radiant: list[bool | None] = [None] * n
    visible_dire: list[bool | None] = [None] * n
    modifier_duration_s: list[float | None] = [None] * n
    modifier_elapsed_duration_s: list[float | None] = [None] * n
    attacker_team: list[int | None] = [None] * n
    target_team: list[int | None] = [None] * n
    source: list[Any] = [""] * n
    aura_modifier: list[bool | None] = [None] * n
    modifier_purged: list[bool | None] = [None] * n
    modifier_purged_duration_s: list[float | None] = [None] * n
    rune_type: list[int | None] = [None] * n
    attacker_is_hero_present = [False] * n
    target_is_hero_present = [False] * n
    attacker_is_illusion_present = [False] * n
    target_is_illusion_present = [False] * n
    assist_players: list[str | None] = [""] * n

    log_type_get = log_type_map.get
    source_get = source_map.get
    for i, entry in enumerate(entries):
        tick[i] = entry.tick
        lt = entry.log_type
        log_type[i] = log_type_get(lt, lt.value if isinstance(lt, Enum) else lt)
        attacker_name[i] = entry.attacker_name
        damage_source_name[i] = entry.damage_source_name
        target_name[i] = entry.target_name
        inflictor_name[i] = entry.inflictor_name
        value[i] = entry.value
        attacker_is_hero[i] = entry.attacker_is_hero
        target_is_hero[i] = entry.target_is_hero
        attacker_is_illusion[i] = entry.attacker_is_illusion
        target_is_illusion[i] = entry.target_is_illusion
        ability_level[i] = entry.ability_level
        gold_reason[i] = entry.gold_reason
        xp_reason[i] = entry.xp_reason
        value_name[i] = entry.value_name
        damage_type[i] = entry.damage_type
        stun_duration[i] = entry.stun_duration
        neutral_camp_type[i] = entry.neutral_camp_type
        neutral_camp_team[i] = entry.neutral_camp_team
        location_x[i] = entry.location_x
        location_y[i] = entry.location_y
        timestamp_s[i] = entry.timestamp_s
        game_time_s[i] = entry.game_time_s
        will_reincarnate[i] = entry.will_reincarnate
        visible_radiant[i] = entry.visible_radiant
        visible_dire[i] = entry.visible_dire
        modifier_duration_s[i] = entry.modifier_duration_s
        modifier_elapsed_duration_s[i] = entry.modifier_elapsed_duration_s
        attacker_team[i] = entry.attacker_team
        target_team[i] = entry.target_team
        src = entry.source
        source[i] = source_get(src, src.value if isinstance(src, Enum) else src)
        aura_modifier[i] = entry.aura_modifier
        modifier_purged[i] = entry.modifier_purged
        modifier_purged_duration_s[i] = entry.modifier_purged_duration_s
        rune_type[i] = entry.rune_type
        attacker_is_hero_present[i] = entry.attacker_is_hero_present
        target_is_hero_present[i] = entry.target_is_hero_present
        attacker_is_illusion_present[i] = entry.attacker_is_illusion_present
        target_is_illusion_present[i] = entry.target_is_illusion_present
        ap = entry.assist_players
        if ap:
            assist_players[i] = ";".join(map(str, ap))
        elif ap is None:
            assist_players[i] = None

    cols: _ColumnData = {
        "tick": tick,
        "log_type": log_type,
        "attacker_name": attacker_name,
        "damage_source_name": damage_source_name,
        "target_name": target_name,
        "inflictor_name": inflictor_name,
        "value": value,
        "attacker_is_hero": attacker_is_hero,
        "target_is_hero": target_is_hero,
        "attacker_is_illusion": attacker_is_illusion,
        "target_is_illusion": target_is_illusion,
        "ability_level": ability_level,
        "gold_reason": gold_reason,
        "xp_reason": xp_reason,
        "value_name": value_name,
        "damage_type": damage_type,
        "stun_duration": stun_duration,
        "neutral_camp_type": neutral_camp_type,
        "neutral_camp_team": neutral_camp_team,
        "location_x": location_x,
        "location_y": location_y,
        "timestamp_s": timestamp_s,
        "game_time_s": game_time_s,
        "will_reincarnate": will_reincarnate,
        "visible_radiant": visible_radiant,
        "visible_dire": visible_dire,
        "modifier_duration_s": modifier_duration_s,
        "modifier_elapsed_duration_s": modifier_elapsed_duration_s,
        "attacker_team": attacker_team,
        "target_team": target_team,
        "source": source,
        "aura_modifier": aura_modifier,
        "modifier_purged": modifier_purged,
        "modifier_purged_duration_s": modifier_purged_duration_s,
        "rune_type": rune_type,
        "attacker_is_hero_present": attacker_is_hero_present,
        "target_is_hero_present": target_is_hero_present,
        "attacker_is_illusion_present": attacker_is_illusion_present,
        "target_is_illusion_present": target_is_illusion_present,
        "assist_players": assist_players,
    }
    if player_ids is not None:
        cols["player_id"] = player_ids
    if buybacks is not None:
        cols["cost"] = [bb.cost if bb is not None else None for bb in buybacks]
        cols["net_worth"] = [bb.net_worth if bb is not None else None for bb in buybacks]
        cols["cost_exact"] = [bb.cost_exact if bb is not None else None for bb in buybacks]
        cols["reliable_gold"] = [bb.reliable_gold if bb is not None else None for bb in buybacks]
        cols["unreliable_gold"] = [
            bb.unreliable_gold if bb is not None else None for bb in buybacks
        ]
    return cols


def _hero_visibility_columns(events: Sequence[HeroVisibilityEvent]) -> _ColumnData:
    from gem.results.models import VisibilityState

    state_get = _enum_value_map(VisibilityState).get
    n = len(events)
    tick = [0] * n
    player_id = [0] * n
    hero_name = [""] * n
    entity_index = [0] * n
    entity_serial = [0] * n
    radiant_state: list[Any] = [""] * n
    dire_state: list[Any] = [""] * n

    for i, ev in enumerate(events):
        tick[i] = ev.tick
        player_id[i] = ev.player_id
        hero_name[i] = ev.hero_name
        entity_index[i] = ev.entity_index
        entity_serial[i] = ev.entity_serial
        rs = ev.radiant_state
        ds = ev.dire_state
        radiant_state[i] = state_get(rs, rs.value if isinstance(rs, Enum) else rs)
        dire_state[i] = state_get(ds, ds.value if isinstance(ds, Enum) else ds)

    return {
        "tick": tick,
        "player_id": player_id,
        "hero_name": hero_name,
        "entity_index": entity_index,
        "entity_serial": entity_serial,
        "radiant_state": radiant_state,
        "dire_state": dire_state,
    }


def _entity_visibility_columns(events: Sequence[EntityVisibilityEvent]) -> _ColumnData:
    from gem.results.models import VisibilityState

    state_get = _enum_value_map(VisibilityState).get
    n = len(events)
    tick = [0] * n
    entity_index = [0] * n
    entity_serial = [0] * n
    class_name = [""] * n
    npc_name = [""] * n
    team: list[int | None] = [None] * n
    active = [False] * n
    radiant_state: list[Any] = [""] * n
    dire_state: list[Any] = [""] * n

    for i, ev in enumerate(events):
        tick[i] = ev.tick
        entity_index[i] = ev.entity_index
        entity_serial[i] = ev.entity_serial
        class_name[i] = ev.class_name
        npc_name[i] = ev.npc_name
        team[i] = ev.team
        active[i] = ev.active
        rs = ev.radiant_state
        ds = ev.dire_state
        radiant_state[i] = state_get(rs, rs.value if isinstance(rs, Enum) else rs)
        dire_state[i] = state_get(ds, ds.value if isinstance(ds, Enum) else ds)

    return {
        "tick": tick,
        "entity_index": entity_index,
        "entity_serial": entity_serial,
        "class_name": class_name,
        "npc_name": npc_name,
        "team": team,
        "active": active,
        "radiant_state": radiant_state,
        "dire_state": dire_state,
    }


def _courier_snapshot_columns(snapshots: Sequence[CourierSnapshot]) -> _ColumnData:
    n = len(snapshots)
    tick = [0] * n
    team = [0] * n
    state = [0] * n
    flying = [False] * n
    x: list[float | None] = [None] * n
    y: list[float | None] = [None] * n
    for i, cs in enumerate(snapshots):
        tick[i] = cs.tick
        team[i] = cs.team
        state[i] = cs.state
        flying[i] = cs.flying
        x[i] = cs.x
        y[i] = cs.y
    return {"tick": tick, "team": team, "state": state, "flying": flying, "x": x, "y": y}


def _player_summary_columns(match: ParsedMatch) -> tuple[_ColumnData, int]:
    players = match.players
    cols: _ColumnData = {
        name: [getattr(pp, name) for pp in players] for name in _PLAYER_SUMMARY_FIELDS
    }
    for kind in ("physical", "magical", "pure"):
        cols[f"damage_{kind}"] = [pp.damage_by_type.get(kind, 0) for pp in players]
        cols[f"damage_taken_{kind}"] = [pp.damage_taken_by_type.get(kind, 0) for pp in players]
    hits = [pp.max_hero_hit or {} for pp in players]
    cols["max_hero_hit_value"] = [hit.get("value") for hit in hits]
    cols["max_hero_hit_inflictor"] = [hit.get("inflictor") for hit in hits]
    cols["max_hero_hit_target"] = [hit.get("key") for hit in hits]
    cols["max_hero_hit_time"] = [hit.get("time") for hit in hits]
    return cols, len(players)


def _player_timeseries_columns(match: ParsedMatch) -> tuple[_ColumnData, int]:
    player_id: list[int] = []
    player_name: list[str] = []
    hero_name: list[str] = []
    team: list[int] = []
    tick: list[int] = []
    gold: list[int] = []
    total_earned_gold: list[int] = []
    total_earned_xp: list[int] = []
    net_worth: list[int] = []
    lh: list[int] = []
    dn: list[int] = []
    xp: list[int] = []
    hp: list[int | None] = []
    max_hp: list[int | None] = []
    mana: list[float | None] = []
    max_mana: list[float | None] = []

    for pp in match.players:
        n = len(pp.times)
        if n == 0:
            continue
        player_id.extend([pp.player_id] * n)
        player_name.extend([pp.player_name] * n)
        hero_name.extend([pp.hero_name] * n)
        team.extend([pp.team] * n)
        tick.extend(pp.times)
        _extend_series(gold, pp.gold_t, n, 0)
        _extend_series(total_earned_gold, pp.total_earned_gold_t, n, 0)
        _extend_series(total_earned_xp, pp.total_earned_xp_t, n, 0)
        _extend_series(net_worth, pp.net_worth_t, n, 0)
        _extend_series(lh, pp.lh_t, n, 0)
        _extend_series(dn, pp.dn_t, n, 0)
        _extend_series(xp, pp.xp_t, n, 0)
        # Missing, not 0, when the match has no hero state (JSON written before
        # these fields): 0 HP would read as dead.
        _extend_series(hp, pp.hp_t, n, None)
        _extend_series(max_hp, pp.max_hp_t, n, None)
        _extend_series(mana, pp.mana_t, n, None)
        _extend_series(max_mana, pp.max_mana_t, n, None)

    return {
        "player_id": player_id,
        "player_name": player_name,
        "hero_name": hero_name,
        "team": team,
        "tick": tick,
        "gold": gold,
        "total_earned_gold": total_earned_gold,
        "total_earned_xp": total_earned_xp,
        "net_worth": net_worth,
        "lh": lh,
        "dn": dn,
        "xp": xp,
        "hp": hp,
        "max_hp": max_hp,
        "mana": mana,
        "max_mana": max_mana,
    }, len(tick)


def _players_minute_columns(match: ParsedMatch) -> tuple[_ColumnData, int]:
    player_id: list[int] = []
    player_name: list[str] = []
    hero_name: list[str] = []
    team: list[int] = []
    tick: list[int] = []
    game_time_s: list[int | None] = []
    gold: list[int] = []
    total_earned_gold: list[int] = []
    total_earned_xp: list[int] = []
    net_worth: list[int] = []
    lh: list[int] = []
    dn: list[int] = []
    xp: list[int] = []
    tower_damage: list[int | None] = []
    hero_damage: list[int | None] = []
    camps_stacked: list[int | None] = []

    for pp in match.players:
        m = len(pp.times_min)
        if m == 0:
            continue
        player_id.extend([pp.player_id] * m)
        player_name.extend([pp.player_name] * m)
        hero_name.extend([pp.hero_name] * m)
        team.extend([pp.team] * m)
        tick.extend(pp.times_min)
        _extend_series(game_time_s, pp.game_times_min, m, None)
        _extend_series(gold, pp.gold_t_min, m, 0)
        _extend_series(total_earned_gold, pp.total_earned_gold_t_min, m, 0)
        _extend_series(total_earned_xp, pp.total_earned_xp_t_min, m, 0)
        _extend_series(net_worth, pp.net_worth_t_min, m, 0)
        _extend_series(lh, pp.lh_t_min, m, 0)
        _extend_series(dn, pp.dn_t_min, m, 0)
        _extend_series(xp, pp.xp_t_min, m, 0)
        _extend_series(tower_damage, pp.tower_damage_t_min, m, None)
        _extend_series(hero_damage, pp.total_hero_damage_t_min, m, None)
        _extend_series(camps_stacked, pp.camps_stacked_t_min, m, None)

    minute = [gt // 60 if gt is not None else None for gt in game_time_s]
    return {
        "player_id": player_id,
        "player_name": player_name,
        "hero_name": hero_name,
        "team": team,
        "tick": tick,
        "game_time_s": game_time_s,
        "minute": minute,
        "gold": gold,
        "total_earned_gold": total_earned_gold,
        "total_earned_xp": total_earned_xp,
        "net_worth": net_worth,
        "lh": lh,
        "dn": dn,
        "xp": xp,
        "tower_damage": tower_damage,
        "hero_damage": hero_damage,
        "camps_stacked": camps_stacked,
    }, len(tick)


def _player_breakdowns_columns(match: ParsedMatch) -> tuple[_ColumnData, int]:
    player_id: list[int] = []
    stat_col: list[str] = []
    key_col: list[str] = []
    subkey_col: list[str | None] = []
    value_col: list[Any] = []

    for pp in match.players:
        pid = pp.player_id
        for stat in _PLAYER_BREAKDOWN_FIELDS:
            for key, value in getattr(pp, stat).items():
                key_s = str(key)
                if isinstance(value, dict):
                    for subkey, inner in value.items():
                        player_id.append(pid)
                        stat_col.append(stat)
                        key_col.append(key_s)
                        subkey_col.append(str(subkey))
                        value_col.append(inner)
                else:
                    player_id.append(pid)
                    stat_col.append(stat)
                    key_col.append(key_s)
                    subkey_col.append(None)
                    value_col.append(value)

    return {
        "player_id": player_id,
        "stat": stat_col,
        "key": key_col,
        "subkey": subkey_col,
        "value": value_col,
    }, len(player_id)


def _positions_columns(match: ParsedMatch) -> tuple[_ColumnData, int]:
    player_id: list[int] = []
    hero_name: list[str] = []
    team: list[int] = []
    tick: list[int] = []
    x_col: list[float] = []
    y_col: list[float] = []

    for pp in match.players:
        plog = pp.position_log
        n = len(plog)
        if n == 0:
            continue
        player_id.extend([pp.player_id] * n)
        hero_name.extend([pp.hero_name] * n)
        team.extend([pp.team] * n)
        for sample_tick, sx, sy in plog:
            tick.append(sample_tick)
            x_col.append(sx)
            y_col.append(sy)

    return {
        "player_id": player_id,
        "hero_name": hero_name,
        "team": team,
        "tick": tick,
        "x": x_col,
        "y": y_col,
    }, len(tick)


def _radiant_advantage_columns(match: ParsedMatch) -> tuple[_ColumnData, int]:
    adv_len = max(len(match.radiant_gold_adv), len(match.radiant_xp_adv))
    gt_src = match.game_times_min
    gt_len = len(gt_src)
    game_time_s = [gt_src[i] if i < gt_len else i * 60 for i in range(adv_len)]
    minute = [gt_src[i] // 60 if i < gt_len else i for i in range(adv_len)]
    gold_adv: list[int] = []
    xp_adv: list[int] = []
    _extend_series(gold_adv, match.radiant_gold_adv, adv_len, 0)
    _extend_series(xp_adv, match.radiant_xp_adv, adv_len, 0)
    return {
        "game_time_s": game_time_s,
        "minute": minute,
        "radiant_gold_adv": gold_adv,
        "radiant_xp_adv": xp_adv,
    }, adv_len


def _objectives_columns(match: ParsedMatch) -> tuple[_ColumnData, int]:
    obj_type: list[str] = []
    tick: list[int] = []
    team: list[int] = []
    name: list[str] = []
    killer: list[str] = []
    killer_source: list[str | None] = []
    killer_team: list[int | None] = []
    kill_number: list[int | None] = []
    drops: list[str | None] = []
    killer_player_id: list[int | None] = []
    player_id: list[int | None] = []
    event_type: list[str | None] = []
    x_col: list[float | None] = []
    y_col: list[float | None] = []

    def _append(
        *,
        kind: str,
        t: int,
        tm: int,
        nm: str,
        klr: str,
        ksrc: str | None = None,
        ktm: int | None = None,
        knum: int | None = None,
        drp: str | None = None,
        kpid: int | None = None,
        pid: int | None = None,
        etype: str | None = None,
        x: float | None = None,
        y: float | None = None,
    ) -> None:
        obj_type.append(kind)
        tick.append(t)
        team.append(tm)
        name.append(nm)
        killer.append(klr)
        killer_source.append(ksrc)
        killer_team.append(ktm)
        kill_number.append(knum)
        drops.append(drp)
        killer_player_id.append(kpid)
        player_id.append(pid)
        event_type.append(etype)
        x_col.append(x)
        y_col.append(y)

    for t in match.towers:
        _append(
            kind="tower",
            t=t.tick,
            tm=t.team,
            nm=t.tower_name,
            klr=t.killer,
            ksrc=t.killer_source,
            ktm=t.killer_team,
        )
    for b in match.barracks:
        _append(
            kind="barracks",
            t=b.tick,
            tm=b.team,
            nm=b.barracks_name,
            klr=b.killer,
            ksrc=b.killer_source,
            ktm=b.killer_team,
        )
    for r in match.roshans:
        _append(
            kind="roshan",
            t=r.tick,
            tm=0,
            nm="roshan",
            klr=r.killer,
            ksrc=r.killer_source,
            ktm=r.killer_team,
            knum=r.kill_number,
            # Comma-joined raw drop tokens (e.g. "aegis,cheese,banner").
            drp=",".join(r.drops),
        )
    for tm in match.tormentors:
        _append(
            kind="tormentor",
            t=tm.tick,
            tm=0,
            nm="npc_dota_miniboss",
            klr=tm.killer,
            ktm=tm.killer_team,
            knum=tm.kill_number,
            drp=",".join(tm.drops),
            kpid=tm.killer_player_id,
        )
    for s in match.shrines:
        _append(kind="shrine", t=s.tick, tm=s.team, nm="shrine_of_wisdom", klr="")
    for a in match.aegis_events:
        _append(
            kind="aegis",
            t=a.tick,
            tm=0,
            nm=a.event_type,
            klr="",
            pid=a.player_id,
            etype=a.event_type,
        )
    for cd in match.courier_deaths:
        _append(kind="courier_death", t=cd.tick, tm=0, nm="npc_dota_courier", klr=cd.killer)
    for bp in match.banner_plants:
        _append(
            kind="banner_plant",
            t=bp.tick,
            tm=bp.team,
            nm="roshans_banner",
            klr="",
            pid=bp.player_id,
            x=bp.x,
            y=bp.y,
        )

    return {
        "type": obj_type,
        "tick": tick,
        "team": team,
        "name": name,
        "killer": killer,
        "killer_source": killer_source,
        "killer_team": killer_team,
        "kill_number": kill_number,
        "drops": drops,
        "killer_player_id": killer_player_id,
        "player_id": player_id,
        "event_type": event_type,
        "x": x_col,
        "y": y_col,
    }, len(tick)


def _iter_core_table_columns(
    match: ParsedMatch,
    selected: frozenset[str] | None = None,
) -> Iterator[_TableColumns]:
    from gem.combat.log import CombatLogEntry
    from gem.extractors.courier import CourierSnapshot
    from gem.extractors.draft import DraftEvent
    from gem.extractors.fights import Fight, FightPlayer
    from gem.extractors.wards import WardEvent
    from gem.results.models import (
        AssistLogEntry,
        BuybackEvent,
        ChatEntry,
        EntityVisibilityEvent,
        HeroVisibilityEvent,
        NeutralItemFoundEvent,
        ParsedMatch,
        ParsedPlayer,
        SmokeEvent,
        SmokeParticipant,
        VisionModifierEvent,
        VisionModifierPairingIssue,
    )

    def _want(name: str) -> bool:
        return selected is None or name in selected

    match_id = match.match_id
    player_identity = _field_dtypes(ParsedPlayer, ("player_id", "player_name", "hero_name", "team"))
    player_series = dict.fromkeys(
        ("gold", "total_earned_gold", "total_earned_xp", "net_worth", "lh", "dn", "xp"), _INT
    )
    combat_log_schema: dict[str, str] | None = None

    def _combat_log_schema() -> dict[str, str]:
        nonlocal combat_log_schema
        if combat_log_schema is None:
            combat_log_schema = _field_dtypes(CombatLogEntry)
        return combat_log_schema

    # 1. match
    if _want("match"):
        match_schema = _field_dtypes(ParsedMatch, _MATCH_FIELDS)
        yield (
            "match",
            {name: [getattr(match, name)] for name in match_schema},
            match_schema,
        )

    # 2. player_summary
    if _want("player_summary"):
        summary_schema = {
            **_field_dtypes(ParsedPlayer, _PLAYER_SUMMARY_FIELDS),
            **{f"damage_{kind}": _INT for kind in ("physical", "magical", "pure")},
            **{f"damage_taken_{kind}": _INT for kind in ("physical", "magical", "pure")},
            "max_hero_hit_value": _INT,
            "max_hero_hit_inflictor": _STR,
            "max_hero_hit_target": _STR,
            # Game seconds, or the float combat-log timestamp when that is missing.
            "max_hero_hit_time": _FLOAT,
        }
        cols, nrows = _player_summary_columns(match)
        yield _with_match_id("player_summary", cols, summary_schema, match_id, nrows)

    # 3. player_timeseries
    if _want("player_timeseries"):
        ts_schema = {**player_identity, "tick": _INT, **player_series, **_HERO_STATE_SERIES}
        cols, nrows = _player_timeseries_columns(match)
        yield _with_match_id("player_timeseries", cols, ts_schema, match_id, nrows)

    # 4. players_minute
    if _want("players_minute"):
        min_schema = {
            **player_identity,
            "tick": _INT,
            "game_time_s": _INT,
            "minute": _INT,
            **player_series,
            "tower_damage": _INT,
            "hero_damage": _INT,
            "camps_stacked": _INT,
        }
        cols, nrows = _players_minute_columns(match)
        yield _with_match_id("players_minute", cols, min_schema, match_id, nrows)

    # 5. player_breakdowns
    if _want("player_breakdowns"):
        bd_schema = {"player_id": _INT, "stat": _STR, "key": _STR, "subkey": _STR, "value": _INT}
        cols, nrows = _player_breakdowns_columns(match)
        yield _with_match_id("player_breakdowns", cols, bd_schema, match_id, nrows)

    # 6. positions
    if _want("positions"):
        pos_schema = {
            **_field_dtypes(ParsedPlayer, ("player_id", "hero_name", "team")),
            "tick": _INT,
            "x": _FLOAT,
            "y": _FLOAT,
        }
        cols, nrows = _positions_columns(match)
        yield _with_match_id("positions", cols, pos_schema, match_id, nrows)

    # 7. radiant_advantage
    if _want("radiant_advantage"):
        adv_schema = {
            "game_time_s": _INT,
            "minute": _INT,
            "radiant_gold_adv": _INT,
            "radiant_xp_adv": _INT,
        }
        cols, nrows = _radiant_advantage_columns(match)
        yield _with_match_id("radiant_advantage", cols, adv_schema, match_id, nrows)

    # 8. combat_log
    if _want("combat_log"):
        yield _with_match_id(
            "combat_log",
            _combat_log_columns(match.combat_log),
            _combat_log_schema(),
            match_id,
            len(match.combat_log),
        )

    # 9. wards
    if _want("wards"):
        wards_schema = _field_dtypes(WardEvent)
        yield _with_match_id(
            "wards",
            _extract_dataclass_columns(match.wards, WardEvent, tuple(wards_schema)),
            wards_schema,
            match_id,
            len(match.wards),
        )

    # 10. objectives
    if _want("objectives"):
        cols, nrows = _objectives_columns(match)
        yield _with_match_id("objectives", cols, _OBJECTIVES_SCHEMA, match_id, nrows)

    # 11. chat
    if _want("chat"):
        chat_schema = _field_dtypes(ChatEntry)
        yield _with_match_id(
            "chat",
            _extract_dataclass_columns(match.chat, ChatEntry, tuple(chat_schema)),
            chat_schema,
            match_id,
            len(match.chat),
        )

    # 12. draft
    if _want("draft"):
        draft_schema = _field_dtypes(DraftEvent)
        yield _with_match_id(
            "draft",
            _extract_dataclass_columns(match.draft, DraftEvent, tuple(draft_schema)),
            draft_schema,
            match_id,
            len(match.draft),
        )

    # 13 & 14. fights, fight_players
    if _want("fights"):
        fight_field_dtypes = _field_dtypes(Fight, exclude=("players",))
        fight_schema = {"fight_index": _INT, **fight_field_dtypes}
        fight_cols = {
            "fight_index": list(range(len(match.fights))),
            **_extract_dataclass_columns(match.fights, Fight, tuple(fight_field_dtypes)),
        }
        yield _with_match_id("fights", fight_cols, fight_schema, match_id, len(match.fights))

    if _want("fight_players"):
        fp_field_dtypes = _field_dtypes(FightPlayer, exclude=_FIGHT_PLAYER_DICTS)
        fight_player_schema = {"fight_index": _INT, **fp_field_dtypes}
        fp_indices: list[int] = []
        fp_items: list[FightPlayer] = []
        for fight_index, fight in enumerate(match.fights):
            fp_items.extend(fight.players)
            fp_indices.extend([fight_index] * len(fight.players))
        fp_cols = {
            "fight_index": fp_indices,
            **_extract_dataclass_columns(fp_items, FightPlayer, tuple(fp_field_dtypes)),
        }
        yield _with_match_id("fight_players", fp_cols, fight_player_schema, match_id, len(fp_items))

    # 15 & 16. smoke_events, smoke_members
    if _want("smoke_events"):
        smoke_schema = _field_dtypes(SmokeEvent, exclude=("participants",))
        yield _with_match_id(
            "smoke_events",
            _extract_dataclass_columns(match.smoke_events, SmokeEvent, tuple(smoke_schema)),
            smoke_schema,
            match_id,
            len(match.smoke_events),
        )

    if _want("smoke_members"):
        smoke_event_dtypes = _field_dtypes(
            SmokeEvent, ("tick", "activation_game_time_s", "activator", "team")
        )
        participant_dtypes = _field_dtypes(SmokeParticipant)
        smoke_member_schema = {
            "smoke_event_index": _INT,
            "activation_tick": smoke_event_dtypes["tick"],
            "activation_game_time_s": smoke_event_dtypes["activation_game_time_s"],
            "activator": smoke_event_dtypes["activator"],
            "team": smoke_event_dtypes["team"],
            **participant_dtypes,
        }
        sm_index: list[int] = []
        sm_tick: list[int] = []
        sm_gt: list[int | None] = []
        sm_act: list[str] = []
        sm_team: list[int] = []
        sm_participants: list[SmokeParticipant] = []
        for event_index, smoke in enumerate(match.smoke_events):
            k = len(smoke.participants)
            if k == 0:
                continue
            sm_index.extend([event_index] * k)
            sm_tick.extend([smoke.tick] * k)
            sm_gt.extend([smoke.activation_game_time_s] * k)
            sm_act.extend([smoke.activator] * k)
            sm_team.extend([smoke.team] * k)
            sm_participants.extend(smoke.participants)
        sm_cols = {
            "smoke_event_index": sm_index,
            "activation_tick": sm_tick,
            "activation_game_time_s": sm_gt,
            "activator": sm_act,
            "team": sm_team,
            **_extract_dataclass_columns(
                sm_participants, SmokeParticipant, tuple(participant_dtypes)
            ),
        }
        yield _with_match_id(
            "smoke_members", sm_cols, smoke_member_schema, match_id, len(sm_participants)
        )

    # 17. courier_snapshots
    if _want("courier_snapshots"):
        courier_schema = _field_dtypes(CourierSnapshot)
        yield _with_match_id(
            "courier_snapshots",
            _courier_snapshot_columns(match.courier_snapshots),
            courier_schema,
            match_id,
            len(match.courier_snapshots),
        )

    # 18. neutral_item_finds
    if _want("neutral_item_finds"):
        neutral_schema = _field_dtypes(NeutralItemFoundEvent)
        yield _with_match_id(
            "neutral_item_finds",
            _extract_dataclass_columns(
                match.neutral_item_finds, NeutralItemFoundEvent, tuple(neutral_schema)
            ),
            neutral_schema,
            match_id,
            len(match.neutral_item_finds),
        )

    # 19. hero_visibility_events
    if _want("hero_visibility_events"):
        yield _with_match_id(
            "hero_visibility_events",
            _hero_visibility_columns(match.hero_visibility_events),
            _field_dtypes(HeroVisibilityEvent),
            match_id,
            len(match.hero_visibility_events),
        )

    # 20. entity_visibility
    if _want("entity_visibility"):
        yield _with_match_id(
            "entity_visibility",
            _entity_visibility_columns(match.entity_visibility_events),
            _field_dtypes(EntityVisibilityEvent),
            match_id,
            len(match.entity_visibility_events),
        )

    # 21. vision_modifiers
    if _want("vision_modifiers"):
        vm_schema = _field_dtypes(VisionModifierEvent)
        yield _with_match_id(
            "vision_modifiers",
            _extract_dataclass_columns(
                match.vision_modifiers, VisionModifierEvent, tuple(vm_schema)
            ),
            vm_schema,
            match_id,
            len(match.vision_modifiers),
        )

    # 22. vision_modifier_pairing_issues
    if _want("vision_modifier_pairing_issues"):
        vmi_schema = _field_dtypes(VisionModifierPairingIssue)
        yield _with_match_id(
            "vision_modifier_pairing_issues",
            _extract_dataclass_columns(
                match.vision_modifier_pairing_issues,
                VisionModifierPairingIssue,
                tuple(vmi_schema),
            ),
            vmi_schema,
            match_id,
            len(match.vision_modifier_pairing_issues),
        )

    # 23–27. Per-player event logs
    if _want("player_kills_log"):
        player_log_schema = {**_combat_log_schema(), "player_id": _INT}
        kills_entries: list[CombatLogEntry] = []
        kills_pids: list[int] = []
        for pp in match.players:
            if pp.kills_log:
                kills_entries.extend(pp.kills_log)
                kills_pids.extend([pp.player_id] * len(pp.kills_log))
        yield _with_match_id(
            "player_kills_log",
            _combat_log_columns(kills_entries, player_ids=kills_pids),
            player_log_schema,
            match_id,
            len(kills_entries),
        )

    if _want("player_assists_log"):
        assist_field_dtypes = _field_dtypes(AssistLogEntry)
        player_assists_schema = {"player_id": _INT, **assist_field_dtypes}
        assist_items: list[AssistLogEntry] = []
        assist_pids: list[int] = []
        for pp in match.players:
            if pp.assists_log:
                assist_items.extend(pp.assists_log)
                assist_pids.extend([pp.player_id] * len(pp.assists_log))
        yield _with_match_id(
            "player_assists_log",
            {
                "player_id": assist_pids,
                **_extract_dataclass_columns(
                    assist_items, AssistLogEntry, tuple(assist_field_dtypes)
                ),
            },
            player_assists_schema,
            match_id,
            len(assist_items),
        )

    if _want("player_purchase_log"):
        player_log_schema = {**_combat_log_schema(), "player_id": _INT}
        purchase_entries: list[CombatLogEntry] = []
        purchase_pids: list[int] = []
        for pp in match.players:
            if pp.purchase_log:
                purchase_entries.extend(pp.purchase_log)
                purchase_pids.extend([pp.player_id] * len(pp.purchase_log))
        yield _with_match_id(
            "player_purchase_log",
            _combat_log_columns(purchase_entries, player_ids=purchase_pids),
            player_log_schema,
            match_id,
            len(purchase_entries),
        )

    if _want("player_runes_log"):
        player_log_schema = {**_combat_log_schema(), "player_id": _INT}
        rune_entries: list[CombatLogEntry] = []
        rune_pids: list[int] = []
        for pp in match.players:
            if pp.runes_log:
                rune_entries.extend(pp.runes_log)
                rune_pids.extend([pp.player_id] * len(pp.runes_log))
        yield _with_match_id(
            "player_runes_log",
            _combat_log_columns(rune_entries, player_ids=rune_pids),
            player_log_schema,
            match_id,
            len(rune_entries),
        )

    if _want("player_buyback_log"):
        # Buyback rows carry the estimated cost / net worth from the structured
        # BuybackEvent (built 1:1 with buyback_log) so the DataFrame surfaces cost
        # too. Iterate buyback_log (the source of truth that a buyback happened)
        # and pull cost from the aligned BuybackEvent when present, so a row is
        # never dropped if buybacks is unset.
        player_log_schema = {**_combat_log_schema(), "player_id": _INT}
        buyback_dtypes = _field_dtypes(
            BuybackEvent, ("cost", "net_worth", "cost_exact", "reliable_gold", "unreliable_gold")
        )
        bb_entries: list[CombatLogEntry] = []
        bb_pids: list[int] = []
        bb_events: list[BuybackEvent | None] = []
        for pp in match.players:
            for i, entry in enumerate(pp.buyback_log):
                bb_entries.append(entry)
                bb_pids.append(pp.player_id)
                bb_events.append(pp.buybacks[i] if i < len(pp.buybacks) else None)
        yield _with_match_id(
            "player_buyback_log",
            _combat_log_columns(bb_entries, player_ids=bb_pids, buybacks=bb_events),
            {**player_log_schema, **buyback_dtypes},
            match_id,
            len(bb_entries),
        )


def _iter_gold_ledger_table_columns(
    match: ParsedMatch,
    selected: frozenset[str] | None = None,
) -> Iterator[_TableColumns]:
    from gem.results.models import GoldLedgerSnapshot

    want_final = selected is None or "player_gold_ledger" in selected
    want_minutes = selected is None or "player_gold_ledger_minutes" in selected
    snap_dtypes = _field_dtypes(GoldLedgerSnapshot)
    schema = {"player_id": _INT, **snap_dtypes}
    field_names = tuple(snap_dtypes)

    final_pids: list[int] = []
    final_snaps: list[GoldLedgerSnapshot] = []
    min_pids: list[int] = []
    min_snaps: list[GoldLedgerSnapshot] = []
    for pp in match.players:
        ledger = pp.gold_ledger
        if ledger is None:
            continue
        if want_final and ledger.final is not None:
            final_pids.append(pp.player_id)
            final_snaps.append(ledger.final)
        if want_minutes and ledger.per_minute:
            min_pids.extend([pp.player_id] * len(ledger.per_minute))
            min_snaps.extend(ledger.per_minute)

    if want_final:
        yield _with_match_id(
            "player_gold_ledger",
            {
                "player_id": final_pids,
                **_extract_dataclass_columns(final_snaps, GoldLedgerSnapshot, field_names),
            },
            schema,
            match.match_id,
            len(final_snaps),
        )
    if want_minutes:
        yield _with_match_id(
            "player_gold_ledger_minutes",
            {
                "player_id": min_pids,
                **_extract_dataclass_columns(min_snaps, GoldLedgerSnapshot, field_names),
            },
            schema,
            match.match_id,
            len(min_snaps),
        )


def _iter_opendota_table_columns(
    match: ParsedMatch,
    selected: frozenset[str] | None = None,
) -> Iterator[_TableColumns]:
    from gem.extractors.fights import OpenDotaTeamfight

    # OpenDota-shaped views for OpenDota-compatible consumers. Objective rows
    # carry type-specific keys, so the table holds the union of them.
    if selected is None or "opendota_objectives" in selected:
        objs = match.objectives
        obj_cols: _ColumnData = {
            col: [row.get(col) for row in objs] for col in _OPENDOTA_OBJECTIVES_SCHEMA
        }
        yield _with_match_id(
            "opendota_objectives",
            obj_cols,
            _OPENDOTA_OBJECTIVES_SCHEMA,
            match.match_id,
            len(objs),
        )

    # The nested per-player breakdown is keyed by hero/ability/item names, so it
    # is JSON-encoded to keep one string column rather than a match-specific
    # struct type.
    if selected is None or "opendota_teamfights" in selected:
        tfs = match.opendota_teamfights
        tf_schema = _field_dtypes(OpenDotaTeamfight)
        tf_cols: _ColumnData = {
            "start": [tf.start for tf in tfs],
            "end": [tf.end for tf in tfs],
            "last_death": [tf.last_death for tf in tfs],
            "deaths": [tf.deaths for tf in tfs],
            "players": [json.dumps([asdict(p) for p in tf.players]) for tf in tfs],
        }
        yield _with_match_id("opendota_teamfights", tf_cols, tf_schema, match.match_id, len(tfs))


def _iter_analysis_table_columns(
    match: ParsedMatch,
    selected: frozenset[str] | None = None,
) -> Iterator[_TableColumns]:
    from gem.analysis.farming import build_farming_routes
    from gem.analysis.fight_positioning import build_fight_positioning
    from gem.analysis.roshan import build_rosh_conversions

    match_id = match.match_id

    # --- fight_positioning ---
    if selected is None or "fight_positioning" in selected:
        pos_cols: dict[str, list[Any]] = {col: [] for col in _POSITIONING_SCHEMA}
        for fight in build_fight_positioning(match):
            eng_src = fight.engagement_start_source.value
            for snapshot in fight.snapshots:
                kind_val = snapshot.kind.value
                rad = snapshot.radiant
                dire = snapshot.dire
                rad_comp = rad.completeness.value
                dire_comp = dire.completeness.value
                for hero in snapshot.heroes:
                    pos_cols["fight_index"].append(fight.fight_index)
                    pos_cols["fight_start_tick"].append(fight.start_tick)
                    pos_cols["engagement_start_tick"].append(fight.engagement_start_tick)
                    pos_cols["first_death_tick"].append(fight.first_death_tick)
                    pos_cols["fight_end_tick"].append(fight.end_tick)
                    pos_cols["engagement_start_source"].append(eng_src)
                    pos_cols["snapshot_kind"].append(kind_val)
                    pos_cols["snapshot_tick"].append(snapshot.tick)
                    pos_cols["player_id"].append(hero.player_id)
                    pos_cols["player_name"].append(hero.player_name)
                    pos_cols["hero_name"].append(hero.hero_name)
                    pos_cols["team"].append(hero.team)
                    pos_cols["active_participant"].append(hero.active_participant)
                    pos_cols["near_fight"].append(hero.near_fight)
                    pos_cols["x"].append(hero.x)
                    pos_cols["y"].append(hero.y)
                    pos_cols["sample_tick"].append(hero.sample_tick)
                    pos_cols["sample_age_ticks"].append(hero.sample_age_ticks)
                    pos_cols["visibility"].append(hero.visibility.value)
                    pos_cols["distance_to_team_centroid"].append(hero.distance_to_team_centroid)
                    pos_cols["nearest_ally_distance"].append(hero.nearest_ally_distance)
                    pos_cols["nearest_enemy_distance"].append(hero.nearest_enemy_distance)
                    pos_cols["active_smoke_activation_tick"].append(
                        hero.active_smoke_activation_tick
                    )
                    pos_cols["active_reveal_modifiers"].append(_join(hero.active_reveal_modifiers))
                    pos_cols["evidence_gaps"].append(_join(hero.evidence_gaps))
                    pos_cols["radiant_expected_count"].append(rad.expected_count)
                    pos_cols["radiant_positioned_count"].append(rad.positioned_count)
                    pos_cols["radiant_unpositioned_count"].append(rad.unpositioned_count)
                    pos_cols["radiant_completeness"].append(rad_comp)
                    pos_cols["radiant_centroid_x"].append(rad.centroid_x)
                    pos_cols["radiant_centroid_y"].append(rad.centroid_y)
                    pos_cols["radiant_rms_spread"].append(rad.rms_spread)
                    pos_cols["dire_expected_count"].append(dire.expected_count)
                    pos_cols["dire_positioned_count"].append(dire.positioned_count)
                    pos_cols["dire_unpositioned_count"].append(dire.unpositioned_count)
                    pos_cols["dire_completeness"].append(dire_comp)
                    pos_cols["dire_centroid_x"].append(dire.centroid_x)
                    pos_cols["dire_centroid_y"].append(dire.centroid_y)
                    pos_cols["dire_rms_spread"].append(dire.rms_spread)
                    pos_cols["centroid_distance"].append(snapshot.centroid_distance)
                    pos_cols["active_participant_centroid_x"].append(
                        snapshot.active_participant_centroid_x
                    )
                    pos_cols["active_participant_centroid_y"].append(
                        snapshot.active_participant_centroid_y
                    )
        yield _with_match_id(
            "fight_positioning",
            pos_cols,
            _POSITIONING_SCHEMA,
            match_id,
            len(pos_cols["fight_index"]),
        )

    # --- evidence-first Roshan conversions ---
    want_rosh_conv = selected is None or "roshan_conversions" in selected
    want_rosh_fights = selected is None or "roshan_conversion_fights" in selected
    if want_rosh_conv or want_rosh_fights:
        rc_cols: dict[str, list[Any]] = (
            {col: [] for col in _ROSHAN_CONVERSION_SCHEMA} if want_rosh_conv else {}
        )
        rf_cols: dict[str, list[Any]] = (
            {col: [] for col in _ROSHAN_FIGHT_SCHEMA} if want_rosh_fights else {}
        )
        for conversion in build_rosh_conversions(match):
            if want_rosh_conv:
                profile = conversion.differential_profile
                rc_cols["rosh_number"].append(conversion.rosh_number)
                rc_cols["rosh_tick"].append(conversion.rosh_tick)
                rc_cols["killer_name"].append(conversion.killer_name)
                rc_cols["roshan_team"].append(conversion.roshan_team)
                rc_cols["roshan_team_source"].append(conversion.roshan_team_source.value)
                rc_cols["conversion_team"].append(conversion.conversion_team)
                rc_cols["conversion_team_source"].append(conversion.conversion_team_source.value)
                rc_cols["holder_player_id"].append(conversion.holder_player_id)
                rc_cols["holder_name"].append(conversion.holder_name)
                rc_cols["aegis_pickup_tick"].append(conversion.aegis_pickup_tick)
                rc_cols["aegis_end_tick"].append(conversion.aegis_end_tick)
                rc_cols["aegis_eval_end_tick"].append(conversion.aegis_eval_end_tick)
                rc_cols["aegis_fate"].append(conversion.aegis_fate)
                rc_cols["aegis_fate_source"].append(conversion.aegis_fate_source.value)
                rc_cols["aegis_fate_inferred"].append(conversion.aegis_fate_inferred)
                rc_cols["first_engagement_tick"].append(conversion.first_engagement_tick)
                rc_cols["first_fight_tick"].append(conversion.first_fight_tick)
                rc_cols["first_objective_tick"].append(conversion.first_objective_tick)
                rc_cols["fight_count"].append(conversion.fight_count)
                rc_cols["fight_differential"].append(profile.fight_differential)
                rc_cols["conversion_towers"].append(profile.conversion_towers)
                rc_cols["opponent_towers"].append(profile.opponent_towers)
                rc_cols["unattributed_towers"].append(profile.unattributed_towers)
                rc_cols["conversion_barracks"].append(profile.conversion_barracks)
                rc_cols["opponent_barracks"].append(profile.opponent_barracks)
                rc_cols["unattributed_barracks"].append(profile.unattributed_barracks)
                rc_cols["conversion_structure_value"].append(profile.conversion_structure_value)
                rc_cols["opponent_structure_value"].append(profile.opponent_structure_value)
                rc_cols["structure_delta"].append(profile.structure_delta)
                rc_cols["net_worth_advantage_start"].append(profile.net_worth_advantage_start)
                rc_cols["net_worth_advantage_end"].append(profile.net_worth_advantage_end)
                rc_cols["net_worth_swing"].append(profile.net_worth_swing)
                rc_cols["net_worth_swing_per_minute"].append(profile.net_worth_swing_per_minute)
                rc_cols["xp_advantage_start"].append(profile.xp_advantage_start)
                rc_cols["xp_advantage_end"].append(profile.xp_advantage_end)
                rc_cols["xp_swing"].append(profile.xp_swing)
                rc_cols["xp_swing_per_minute"].append(profile.xp_swing_per_minute)
                rc_cols["conversion_forward_wards"].append(profile.conversion_forward_wards)
                rc_cols["opponent_forward_wards"].append(profile.opponent_forward_wards)
                rc_cols["forward_ward_delta"].append(profile.forward_ward_delta)
                rc_cols["conversion_tormentors"].append(profile.conversion_tormentors)
                rc_cols["opponent_tormentors"].append(profile.opponent_tormentors)
                rc_cols["unattributed_tormentors"].append(profile.unattributed_tormentors)
                rc_cols["tormentor_delta"].append(profile.tormentor_delta)
                rc_cols["analysis_status"].append(conversion.analysis_status)
                rc_cols["analysis_status_reasons"].append(
                    ";".join(conversion.analysis_status_reasons)
                )
                rc_cols["drops"].append(",".join(conversion.drops))

            if want_rosh_fights:
                for evidence in conversion.fight_evidence:
                    rf_cols["rosh_number"].append(conversion.rosh_number)
                    rf_cols["fight_index"].append(evidence.fight_index)
                    rf_cols["relation"].append(evidence.relation.value)
                    rf_cols["engagement_start_tick"].append(evidence.engagement_start_tick)
                    rf_cols["engagement_start_source"].append(
                        evidence.engagement_start_source.value
                    )
                    rf_cols["first_death_tick"].append(evidence.first_death_tick)
                    rf_cols["fight_end_tick"].append(evidence.end_tick)
                    rf_cols["winner"].append(evidence.winner)
                    rf_cols["deaths"].append(evidence.deaths)
                    rf_cols["conversion_participant_ids"].append(
                        ",".join(str(pid) for pid in evidence.conversion_participant_ids)
                    )
                    rf_cols["opponent_participant_ids"].append(
                        ",".join(str(pid) for pid in evidence.opponent_participant_ids)
                    )
                    rf_cols["unknown_participant_ids"].append(
                        ",".join(str(pid) for pid in evidence.unknown_participant_ids)
                    )

        if want_rosh_conv:
            yield _with_match_id(
                "roshan_conversions",
                rc_cols,
                _ROSHAN_CONVERSION_SCHEMA,
                match_id,
                len(rc_cols["rosh_number"]),
            )
        if want_rosh_fights:
            yield _with_match_id(
                "roshan_conversion_fights",
                rf_cols,
                _ROSHAN_FIGHT_SCHEMA,
                match_id,
                len(rf_cols["rosh_number"]),
            )

    # --- evidence-first farming routes ---
    want_fr = selected is None or "farming_routes" in selected
    want_fs = selected is None or "farming_route_segments" in selected
    want_fp = selected is None or "farming_route_points" in selected
    if want_fr or want_fs or want_fp:
        fr_cols: dict[str, list[Any]] = (
            {col: [] for col in _FARMING_ROUTE_SCHEMA} if want_fr else {}
        )
        fs_cols: dict[str, list[Any]] = (
            {col: [] for col in _FARMING_SEGMENT_SCHEMA} if want_fs else {}
        )
        fp_cols: dict[str, list[Any]] = (
            {col: [] for col in _FARMING_POINT_SCHEMA} if want_fp else {}
        )
        for route in build_farming_routes(match):
            if want_fr:
                fr_cols["player_id"].append(route.player_id)
                fr_cols["hero_name"].append(route.hero_name)
                fr_cols["team"].append(route.team)
                fr_cols["camp_catalog_version"].append(route.camp_catalog_version)
                fr_cols["camp_map_patch"].append(route.camp_map_patch)
                fr_cols["camp_topology_patch"].append(route.camp_topology_patch)
                fr_cols["status"].append(route.status)
                fr_cols["status_reasons"].append(";".join(route.status_reasons))
                fr_cols["segment_count"].append(len(route.segments))
                fr_cols["point_count"].append(len(route.points))

            if want_fs:
                for segment in route.segments:
                    fs_cols["player_id"].append(segment.player_id)
                    fs_cols["hero_name"].append(segment.hero_name)
                    fs_cols["team"].append(segment.team)
                    fs_cols["segment_index"].append(segment.segment_index)
                    fs_cols["camp_id"].append(segment.camp_id)
                    fs_cols["camp_type"].append(segment.camp_type)
                    fs_cols["start_tick"].append(segment.start_tick)
                    fs_cols["end_tick"].append(segment.end_tick)
                    fs_cols["duration_seconds"].append(segment.duration_seconds)
                    fs_cols["start_reason"].append(segment.start_reason.value)
                    fs_cols["end_reason"].append(segment.end_reason.value)
                    fs_cols["sample_count"].append(segment.sample_count)
                    fs_cols["in_zone_sample_count"].append(segment.in_zone_sample_count)
                    fs_cols["position_coverage"].append(segment.position_coverage)
                    fs_cols["max_sample_gap_ticks"].append(segment.max_sample_gap_ticks)
                    fs_cols["micro_exit_merged"].append(segment.micro_exit_merged)
                    fs_cols["neutral_kills"].append(segment.neutral_kills)
                    fs_cols["neutral_damage"].append(segment.neutral_damage)
                    fs_cols["window_xp_delta"].append(segment.window_xp_delta)
                    fs_cols["window_total_earned_gold_delta"].append(
                        segment.window_total_earned_gold_delta
                    )
                    fs_cols["resource_start_sample_tick"].append(segment.resource_start_sample_tick)
                    fs_cols["resource_end_sample_tick"].append(segment.resource_end_sample_tick)
                    fs_cols["evidence_strength"].append(segment.evidence_strength.value)
                    fs_cols["evidence_reasons"].append(";".join(segment.evidence_reasons))
                    fs_cols["evidence_gaps"].append(";".join(segment.evidence_gaps))
                    fs_cols["distance_travelled"].append(segment.distance_travelled)
                    fs_cols["camp_owner_team"].append(segment.camp_owner_team)
                    fs_cols["camp_lane"].append(segment.camp_lane)
                    fs_cols["camp_area"].append(segment.camp_area)
                    fs_cols["camp_catalog_version"].append(segment.camp_catalog_version)
                    fs_cols["camp_map_patch"].append(segment.camp_map_patch)
                    fs_cols["camp_topology_patch"].append(segment.camp_topology_patch)

            if want_fp:
                segment_by_point = {
                    id(point): segment.segment_index
                    for segment in route.segments
                    for point in segment.points
                }
                n_pts = len(route.points)
                if n_pts:
                    fp_cols["player_id"].extend([route.player_id] * n_pts)
                    fp_cols["hero_name"].extend([route.hero_name] * n_pts)
                    fp_cols["team"].extend([route.team] * n_pts)
                    for point in route.points:
                        fp_cols["segment_index"].append(segment_by_point.get(id(point)))
                        fp_cols["tick"].append(point.tick)
                        fp_cols["x"].append(point.x)
                        fp_cols["y"].append(point.y)
                        fp_cols["camp_id"].append(point.camp_id)
                        fp_cols["camp_type"].append(point.camp_type)
                        fp_cols["inside_base_zone"].append(point.inside_base_zone)
                        fp_cols["boundary_before"].append(
                            point.boundary_before.value if point.boundary_before else None
                        )

        if want_fr:
            yield _with_match_id(
                "farming_routes",
                fr_cols,
                _FARMING_ROUTE_SCHEMA,
                match_id,
                len(fr_cols["player_id"]),
            )
        if want_fs:
            yield _with_match_id(
                "farming_route_segments",
                fs_cols,
                _FARMING_SEGMENT_SCHEMA,
                match_id,
                len(fs_cols["player_id"]),
            )
        if want_fp:
            yield _with_match_id(
                "farming_route_points",
                fp_cols,
                _FARMING_POINT_SCHEMA,
                match_id,
                len(fp_cols["player_id"]),
            )


def _iter_table_columns(
    match: ParsedMatch,
    *,
    include: Iterable[str] = (),
    tables: Iterable[str] | None = None,
) -> Iterator[_TableColumns]:
    """Stream ``(table_name, columns, schema)`` one table at a time in canonical order."""
    _, resolved_tables, selected = _resolve_tables(include=include, tables=tables)
    filter_set = None if resolved_tables is None else selected
    if selected & _CORE_TABLES_SET:
        yield from _iter_core_table_columns(match, filter_set)
    if selected & _ANALYSIS_TABLES_SET:
        yield from _iter_analysis_table_columns(match, filter_set)
    if selected & _OPENDOTA_TABLES_SET:
        yield from _iter_opendota_table_columns(match, filter_set)
    if selected & _GOLD_LEDGER_TABLES_SET:
        yield from _iter_gold_ledger_table_columns(match, filter_set)
