"""Optional Arrow and Parquet projections of the Rust world-state histories.

Reference: crates/gem-core/src/world/index/export.rs. This module owns the
dataset layout and selection, independent of the legacy DataFrame/JSON schemas.
"""

from __future__ import annotations

from collections.abc import Iterable, Iterator
from itertools import chain, groupby
from pathlib import Path
from tempfile import TemporaryDirectory
from typing import TYPE_CHECKING, Any

from gem.results.serialization import _gem_version

if TYPE_CHECKING:
    import pyarrow as pa

    from gem.results.models import ParsedMatch

STATE_SCHEMA_VERSION = 1

_LAYER_TABLES = {
    "heroes": (
        "heroes",
        "abilities",
        "visibility",
        "hero_inventory",
        "hero_items",
        "cooldown_sources",
        "cooldown_remaining",
        "cooldown_lengths",
        "hero_bindings",
        "team_bindings",
        "facing",
        "respawn",
        "buyback",
        "modifier_bindings",
        "modifiers",
        "teleport_targets",
    ),
    "wards": ("wards",),
    "runes": ("runes",),
    "couriers": (
        "couriers",
        "courier_samples",
        "courier_status",
        "courier_inventory",
        "courier_items",
    ),
    "buildings": ("buildings", "glyphs"),
    "units": ("units", "unit_status", "unit_positions"),
    "creeps": ("creeps", "creep_identity", "creep_health", "creep_positions"),
    "projectiles": (
        "projectile_pauses",
        "projectile_events",
        "linear_launches",
        "tracking_launches",
    ),
}
_MOVEMENT = ("movement_schedule", "movement_segments", "movement_points")
# Minimum join context for projections. Full layer reconstruction requires
# all of the layer's tables, including any selected movement histories.
_PARENTS = {
    "hero_items": ("hero_inventory",),
    "cooldown_remaining": ("cooldown_sources",),
    "cooldown_lengths": ("cooldown_sources",),
    "facing": ("hero_bindings",),
    "respawn": ("hero_bindings",),
    "buyback": ("hero_bindings", "team_bindings"),
    "modifiers": ("modifier_bindings",),
    "teleport_targets": ("modifier_bindings", "modifiers"),
    "courier_samples": ("couriers",),
    "courier_status": ("couriers",),
    "courier_inventory": ("couriers",),
    "courier_items": ("couriers", "courier_inventory"),
    "unit_positions": ("units", "unit_status"),
    "unit_status": ("units",),
    "creep_identity": ("creeps",),
    "creep_positions": ("creeps",),
    "creep_health": ("creeps",),
    "movement_points": ("movement_schedule", "movement_segments"),
    "linear_launches": ("projectile_events", "projectile_pauses"),
    "tracking_launches": ("projectile_events",),
    "tracking_estimates": ("projectile_events", "tracking_launches", "projectile_pauses"),
}


def _selection(values: Iterable[str], label: str) -> set[str]:
    names = [values] if isinstance(values, str) else list(values)
    if not names or not all(isinstance(name, str) and name for name in names):
        raise ValueError(f"{label} must contain at least one non-empty name")
    return set(names)


def _tables(
    layers: list[str], movement: bool, estimates: bool, tables: Iterable[str] | None
) -> tuple[list[str], bool]:
    available = ["metadata", "pauses"]
    for layer in layers:
        available.extend(_LAYER_TABLES[layer])
    if movement:
        available.extend(_MOVEMENT)
    if estimates:
        available.append("tracking_estimates")
    if tables is None:
        return available, True
    requested = _selection(tables, "tables")
    unavailable = requested.difference("state_" + name for name in available)
    if unavailable:
        raise ValueError(f"Unknown or unavailable state tables: {sorted(unavailable)}")
    selected = {name.removeprefix("state_") for name in requested}
    selected.update(("metadata", "pauses"))
    for table in tuple(selected):
        selected.update(_PARENTS.get(table, ()))
    if "movement_segments" in selected and "couriers" in layers:
        selected.add("couriers")
    return [name for name in available if name in selected], len(selected) == len(available)


def _metadata(
    pa: Any,
    match: ParsedMatch,
    layers: list[str],
    tables: list[str],
    complete: bool,
    movement_hz: int | None,
    config: tuple[Any, ...],
) -> pa.RecordBatch:
    _, _, anchor, creep_end, projectile_end, start_tick, start_time, offset = config
    fields = {
        "schema_version": (pa.uint32(), STATE_SCHEMA_VERSION),
        "query_version": (pa.uint32(), 1),
        "tracking_model_version": (pa.uint32(), 1 if "tracking_estimates" in tables else None),
        "gem_version": (pa.string(), _gem_version()),
        "indexed_layers": (pa.list_(pa.string()), sorted(match.state_layers)),
        "layers": (pa.list_(pa.string()), layers),
        "tables": (pa.list_(pa.string()), ["state_" + name for name in tables]),
        "complete_layers": (pa.bool_(), complete),
        "movement_hz": (pa.uint8(), movement_hz),
        "include_estimates": (pa.bool_(), "tracking_estimates" in tables),
        "game_start_tick": (pa.uint32(), start_tick),
        "game_start_time_s": (pa.float64(), start_time),
        "net_tick_offset": (pa.int64(), offset),
        "timer_anchor_tick": (pa.uint32(), anchor),
        "last_tick": (pa.uint32(), match.game_end_tick),
        "post_game_tick": (pa.uint32(), match.post_game_tick),
        "creep_horizon": (pa.uint32(), creep_end if "creeps" in layers else None),
        "projectile_horizon": (pa.uint32(), projectile_end if "projectiles" in layers else None),
        "parse_failed": (pa.bool_(), match.parse_error is not None),
        "truncated_at_tick": (pa.uint32(), match.truncated_at_tick),
    }
    return pa.record_batch({k: pa.array([v], type=typ) for k, (typ, v) in fields.items()})


def _pages(
    pa: Any,
    index: Any,
    name: str,
    layers: list[str],
    estimates: bool,
) -> Iterator[pa.RecordBatch]:
    offset = 0
    while True:
        n, full, columns = index.export_page(name, offset, layers, estimates)
        if n == 0 and offset:
            return
        arrays = {}
        for key, dtype, validity, offsets, data in columns:
            buffers = [pa.py_buffer(validity)]
            if offsets:
                buffers.append(pa.py_buffer(offsets))
            buffers.append(pa.py_buffer(data))
            arrays[key] = pa.Array.from_buffers(pa.type_for_alias(dtype), n, buffers)
        yield pa.record_batch(arrays)
        if not full:
            return
        offset += n


def iter_state_batches(
    match: ParsedMatch,
    *,
    layers: Iterable[str] | None = None,
    tables: Iterable[str] | None = None,
    include_estimates: bool = False,
    replay_key: str | None = None,
) -> Iterator[tuple[str, pa.RecordBatch]]:
    """Yield named Arrow batches of sparse world-state histories in table order.

    Each selected table yields at least one typed batch, even when empty.
    Metadata and clock pauses are always included. All ticks are replay ticks.
    Tracking estimates require both parse-time and export-time consent.

    Args:
        match: Match parsed with world state enabled.
        layers: Subset of indexed layers. Defaults to all indexed layers.
        tables: Optional state_* table names, with required parent tables added.
            Omit for complete histories of the selected layers.
        include_estimates: Include the separate tracking model input table when
            selected. Requires parsing with estimate_tracking=True.
        replay_key: Source identifier (up to 256 UTF-8 bytes) for joins, defaulting to the match
            ID as text or null when unknown. Supply one for ambiguous IDs.

    Yields:
        Pairs of table name and pyarrow.RecordBatch.

    Raises:
        RuntimeError: The match has no state index.
        ValueError: An option or requested history is unavailable.
        ImportError: PyArrow is not installed.
    """
    index = match._state_index
    if index is None:
        raise RuntimeError("State export requires a match parsed with state=True or StateConfig")
    if not isinstance(include_estimates, bool):
        raise TypeError("include_estimates must be a bool")
    if replay_key is not None and (
        not isinstance(replay_key, str) or not replay_key or len(replay_key.encode()) > 256
    ):
        raise ValueError("replay_key must be a non-empty string of at most 256 UTF-8 bytes")
    chosen = set(match.state_layers) if layers is None else _selection(layers, "layers")
    if missing := chosen.difference(match.state_layers):
        raise ValueError(f"State layers were not indexed: {sorted(missing)}")
    ordered = [layer for layer in _LAYER_TABLES if layer in chosen]
    config = index.export_config
    if include_estimates and ("projectiles" not in chosen or not config[1]):
        raise ValueError(
            "include_estimates requires projectiles parsed with estimate_tracking=True"
        )
    hz = config[0] if chosen.intersection(("heroes", "couriers")) else None
    selected, complete = _tables(ordered, hz is not None, include_estimates, tables)
    try:
        import pyarrow as pa
    except ImportError as exc:
        raise ImportError("State export requires the optional 'pyarrow' package") from exc

    match_id = match.match_id or None
    key = replay_key if replay_key is not None else (str(match_id) if match_id else None)
    for name in selected:
        batches: Iterable[pa.RecordBatch]
        if name == "metadata":
            batches = (_metadata(pa, match, ordered, selected, complete, hz, config),)
        else:
            batches = _pages(pa, index, name, ordered, include_estimates)
        for batch in batches:
            ids = pa.repeat(pa.scalar(match_id, type=pa.uint64()), batch.num_rows)
            keys = pa.repeat(pa.scalar(key, type=pa.large_string()), batch.num_rows)
            yield (
                "state_" + name,
                pa.RecordBatch.from_arrays(
                    [ids, keys, *batch.columns],
                    names=["match_id", "replay_key", *batch.schema.names],
                ),
            )


def write_state_parquet(
    match: ParsedMatch,
    output_dir: str | Path,
    *,
    layers: Iterable[str] | None = None,
    tables: Iterable[str] | None = None,
    include_estimates: bool = False,
    replay_key: str | None = None,
) -> list[Path]:
    """Publish one Parquet file per state table in a new directory.

    Args:
        match: Match parsed with world state enabled.
        output_dir: New directory. Existing datasets are never overwritten.
        layers: Indexed layers to export, defaulting to all indexed layers.
        tables: Optional state_* projections, as in iter_state_batches.
        include_estimates: Explicitly allow the separate tracking estimates.
        replay_key: Source identifier for joins when match IDs are ambiguous.

    Returns:
        Published file paths in canonical table order.

    Raises:
        FileExistsError: The destination already exists.
        ImportError: PyArrow is unavailable.
        RuntimeError: State was not enabled during parsing.
        ValueError: A selection is invalid or unavailable.
    """
    dest = Path(output_dir)
    if dest.exists() or dest.is_symlink():
        raise FileExistsError(dest)
    stream = iter_state_batches(
        match,
        layers=layers,
        tables=tables,
        include_estimates=include_estimates,
        replay_key=replay_key,
    )
    # Validate options and resolve the optional dependency before touching disk.
    first = next(stream)
    import pyarrow.parquet as pq

    dest.parent.mkdir(parents=True, exist_ok=True)
    written = []
    with TemporaryDirectory(dir=dest.parent, prefix=".gem-state-") as staging:
        root = Path(staging)
        for name, group in groupby(chain((first,), stream), key=lambda pair: pair[0]):
            path = root / f"{name}.parquet"
            _write_batches(pq, path, group)
            written.append(dest / path.name)
        root.rename(dest)
    return written


def _write_batches(pq: Any, path: Path, batches: Iterator[tuple[str, pa.RecordBatch]]) -> None:
    _, first = next(batches)
    with pq.ParquetWriter(path, first.schema, compression="zstd", compression_level=3) as writer:
        writer.write_batch(first)
        for _, batch in batches:
            writer.write_batch(batch)
