"""Offline round-trip check for a single replay's state tables.

References: gem-core/src/world/index.rs, gem-core/src/collectors, and
SteamTracking/Protobufs dota2/dota_usermessages.proto (projectile IDs).
The only native query is the expected side of verify().
"""

from __future__ import annotations

from collections import Counter
from collections.abc import Iterable, Mapping
from dataclasses import fields, is_dataclass
from itertools import pairwise
from math import floor, isfinite
from typing import Any

import numpy as np
import pyarrow as pa
import pyarrow.compute as pc

from gem.results import projectiles as p, state as s
from gem.results.models import ParsedMatch, VisibilityState


def _record(model, row, **derived):
    # Require every public field, even fields with defaults.
    data = row | derived
    return model(**{f.name: data[f.name] for f in fields(model)})


def _xy(row, prefix=""):
    x, y = row[prefix + "x"], row[prefix + "y"]
    return (x, y) if x is not None and y is not None else None


def _open(row, tick):
    return row["end_tick"] is None or tick < row["end_tick"]


def _unpaused(tick, pauses):
    return tick - sum(
        (tick if _open(row, tick) else row["end_tick"]) - row["start_tick"]
        for row in pauses
        if row["start_tick"] < tick
    )


def _clock(meta, pauses, tick):
    now = _unpaused(tick, pauses)
    start = meta["game_start_time_s"]
    anchor = meta["timer_anchor_tick"]
    engine = None
    if start is not None:
        offset = meta["net_tick_offset"]
        seconds = (now - (start * 30 - offset)) / 30
        whole = floor((now + offset) / 30 + 0.5) - floor(start + 0.5)
        if anchor is not None and tick >= anchor and isfinite(start + seconds):
            engine = start + seconds
    elif meta["game_start_tick"] is not None:
        seconds = (now - _unpaused(meta["game_start_tick"], pauses)) / 30
        whole = floor(seconds)
    else:
        return None, "--:--", None
    minutes, remainder = divmod(abs(whole), 60)
    return seconds, f"{'-' if whole < 0 else ''}{minutes:02}:{remainder:02}", engine


# Key columns, time, and optional tiebreaker within a revision.
_LOGS = {
    **dict.fromkeys(
        (
            "heroes",
            "visibility",
            "hero_inventory",
            "hero_bindings",
            "team_bindings",
            "facing",
            "respawn",
            "buyback",
            "modifier_bindings",
            "teleport_targets",
            "abilities",
            "hero_items",
        ),
        ("player_id",),
    ),
    **dict.fromkeys(
        ("cooldown_sources", "cooldown_remaining", "cooldown_lengths"),
        ("player_id", "kind", "slot"),
    ),
    "modifiers": ("player_id", "track_id"),
    **dict.fromkeys(
        ("courier_samples", "courier_inventory", "courier_items", "courier_status"), ("courier_id",)
    ),
    "buildings": ("building_id",),
    "glyphs": ("team",),
    "unit_status": ("unit_id",),
    "unit_positions": ("unit_id",),
    "creep_identity": ("interval_id",),
    "creep_positions": ("interval_id",),
    "creep_health": ("interval_id",),
    "movement_schedule": (),
    "movement_segments": ("kind", "holder_id"),
    "movement_points": ("kind", "holder_id", "segment_id"),
    "projectile_events": (),
}
_TIME = {"movement_segments": "start_tick", "movement_points": "sample_tick"}
_TIE = {
    "abilities": "ordinal",
    "hero_items": "slot",
    "courier_items": "slot",
    "movement_segments": "segment_id",
    "projectile_events": "event_id",
}


class _Log:
    """Keep only group offsets and ticks, reading Arrow payloads on demand."""

    def __init__(self, name, table, errors):
        self.spans = {}
        if table is None or not len(table):
            return
        self.columns = dict(zip(table.column_names, table.columns, strict=True))
        self.times = table[_TIME.get(name, "tick")].to_numpy()
        keys = _LOGS[name]
        boundary = np.zeros(len(table) - 1, dtype=bool)
        for field in keys:
            col = table[field]
            if field == "kind":
                col = pc.dictionary_encode(col).combine_chunks().indices
            values = col.to_numpy()
            boundary |= values[1:] != values[:-1]
        same = self.times[1:] == self.times[:-1]
        bad = self.times[1:] < self.times[:-1]
        if name in _TIE:
            order = table[_TIE[name]].to_numpy()
            bad |= same & (order[1:] <= order[:-1])
        else:
            bad |= same
        if np.any(bad & ~boundary):
            errors.append(f"{name}: tick or tie order")
        offsets = [0, *(np.flatnonzero(boundary) + 1).tolist(), len(table)]
        for first, end in pairwise(offsets):
            key = tuple(table[k][first].as_py() for k in keys)
            self.spans[key] = first, end
        ordered = list(self.spans)
        if len(ordered) != len(offsets) - 1 or sorted(ordered, key=_key_order) != ordered:
            errors.append(f"{name}: key order")

    def row(self, index):
        return {k: col[index].as_py() for k, col in self.columns.items()}

    def last(self, tick, *key):
        start, end = self.spans.get(key, (0, 0))
        if start < end and self.times[start] <= tick:
            index = self.times[start:end].searchsorted(self.times.dtype.type(tick), side="right")
            return self.row(start + int(index) - 1)
        return {}

    def exact(self, tick, *key):
        start, end = self.spans.get(key, (0, 0))
        if start < end:
            times = self.times[start:end]
            tick = times.dtype.type(tick)
            left = start + int(times.searchsorted(tick))
            right = start + int(times.searchsorted(tick, side="right"))
            for i in range(left, right):
                yield self.row(i)


def _key_order(key):
    # Movement exports heroes first, then couriers.
    return ({"hero": 0, "courier": 1}.get(key[0], key[0]), *key[1:]) if key else ()


def _building(row, tick):
    destroyed = None if row["health"] is None else False
    if row["destroyed_tick"] is not None:
        destroyed = True
    return _record(
        s.BuildingState,
        row,
        position=_xy(row),
        age_ticks=tick - row["observed_tick"],
        destroyed=row.get("destroyed", destroyed),
    )


def _timer(row, tick, engine, binding):
    deadline = row.get("deadline_s")
    if deadline is None:
        return None
    remaining = None
    if row.get("alive") is True or ("alive" not in row and deadline == 0):
        remaining = 0.0
    elif row.get("alive", False) is False and deadline > 0 and engine is not None:
        remaining = max(0.0, deadline - engine)
    observed = max(row["tick"], binding)
    return s.HeroTimer(deadline, remaining, observed, tick - observed)


def _teleport(rows, engine, target):
    casts = [r for r in rows if r["name"] == "modifier_teleporting"]
    if len(casts) != 1:
        return None
    row = casts[0]
    start, duration = row["creation_time_s"], row["channel_time_s"]
    elapsed = remaining = None
    if engine is not None and start is not None:
        elapsed = max(0.0, engine - start)
        if duration is not None:
            remaining = max(0.0, duration - elapsed)
    return _record(
        s.Teleport,
        row,
        elapsed_s=elapsed,
        remaining_s=remaining,
        reported_start=_xy(row, "start_"),
        planned_destination=_xy(row, "destination_"),
        target_handle=target.get("target_handle"),
    )


class _Reader:
    def __init__(self, tables):
        self.errors = []
        (self.meta,) = tables["state_metadata"].to_pylist()
        if (
            self.meta["schema_version"] != 1
            or self.meta["query_version"] != 1
            or self.meta["tracking_model_version"]
            != (1 if self.meta["include_estimates"] else None)
            or not self.meta["complete_layers"]
        ):
            raise ValueError("Expected complete version 1 state histories")
        if set(self.meta["tables"]) != set(tables):
            raise ValueError("Tables differ from the state metadata")
        self.layers = frozenset(self.meta["layers"])
        self.logs = {name: _Log(name, tables.get("state_" + name), self.errors) for name in _LOGS}
        # Only the small lifetime directories and pause intervals become Python lists.
        self.directory = {
            name: tables["state_" + name].to_pylist() if "state_" + name in tables else []
            for name in (
                "couriers",
                "wards",
                "runes",
                "units",
                "creeps",
                "pauses",
                "projectile_pauses",
            )
        }
        for name, key in (
            ("couriers", "courier_id"),
            ("wards", "ward_id"),
            ("runes", "rune_id"),
            ("units", "unit_id"),
            ("creeps", "interval_id"),
        ):
            if any(r[key] != i for i, r in enumerate(self.directory[name])):
                self.errors.append(name + ": id order")
        for name, key in (
            ("wards", "placed_tick"),
            ("runes", "spawn_tick"),
            ("creeps", "start_tick"),
            ("pauses", "start_tick"),
            ("projectile_pauses", "start_tick"),
        ):
            starts = [r[key] for r in self.directory[name]]
            if starts != sorted(starts):
                self.errors.append(name + ": start order")
        self.projectiles = (
            _Projectiles(tables, self.errors) if "projectiles" in self.layers else None
        )

    def _inventory(self, kind, holder, tick, hero=None):
        rev = self.logs[kind + "_inventory"].last(tick, holder)
        mask = rev.get("unknown_mask")
        if mask is None or rev.get("hero_name") != hero:
            return None
        if kind == "hero":
            model, item, slots = s.HeroInventory, s.InventoryItem, 17
        else:
            model, item, slots = s.CourierInventory, s.CourierItem, 25
        when = rev["tick"]
        items = self.logs[kind + "_items"].exact(when, holder)
        return model(
            when,
            tick - when,
            tuple(_record(item, r) for r in items),
            tuple(i for i in range(slots) if mask & (1 << i)),
        )

    def _movement(self, kind, holder, tick, hero=None):
        segment = self.logs["movement_segments"].last(tick, kind, holder)
        if not segment or not _open(segment, tick) or segment["hero_name"] != hero:
            return None
        row = self.logs["movement_points"].last(tick, kind, holder, segment["segment_id"])
        selected = self.logs["movement_schedule"].last(tick).get("tick", 0)
        when = max(row["sample_tick"], selected)
        return s.Movement(segment["handle"], _xy(row), when, tick - when, row["position_tick"])

    def _cooldowns(self, pid, hero, tick):
        sources = self.logs["cooldown_sources"]
        for key in sources.spans:
            if key[0] != pid:
                continue
            source = sources.last(tick, *key)
            if source.get("hero_name") != hero or source.get("handle") is None:
                continue
            length = self.logs["cooldown_lengths"].last(tick, *key)
            remaining = self.logs["cooldown_remaining"].last(tick, *key)
            when = max(source["tick"], remaining.get("tick", 0), length.get("tick", 0))
            yield _record(
                s.Cooldown,
                source,
                remaining_s=remaining.get("remaining_s"),
                length_s=length.get("length_s"),
                observed_tick=when,
                age_ticks=tick - when,
            )

    def _hero(self, sample, tick, engine):
        pid, hero = sample["player_id"], sample["hero_name"]

        def last(name):
            return self.logs[name].last(tick, pid)

        vis = last("visibility")
        revision = last("abilities")
        levels = {}
        if revision:
            levels = {
                r["name"]: r["level"] for r in self.logs["abilities"].exact(revision["tick"], pid)
            }
        binding = last("hero_bindings")
        facing = respawn = buyback = None
        if binding.get("hero_name") == hero:
            bound = binding["tick"]
            angle = last("facing")
            if angle.get("yaw_degrees") is not None:
                when = max(angle["tick"], bound)
                facing = s.HeroFacing(angle["yaw_degrees"], when, tick - when)
            respawn = _timer(last("respawn"), tick, engine, bound)
            buyback = _timer(
                last("buyback"), tick, engine, max(bound, last("team_bindings").get("tick", 0))
            )
        modifiers = teleport = None
        if last("modifier_bindings").get("hero_name") == hero:
            log = self.logs["modifiers"]
            rows = [
                r
                for key in log.spans
                if key[0] == pid and (r := log.last(tick, *key)).get("present")
            ]
            rows.sort(key=lambda r: (r["parent_handle"], r["index"], r["serial_num"]))
            modifiers = tuple(_record(s.ActiveModifier, r) for r in rows)
            teleport = _teleport(rows, engine, last("teleport_targets"))
        return _record(
            s.HeroState,
            sample,
            position=_xy(sample),
            alive=sample["life_state"] == 0,
            radiant_visibility=VisibilityState(vis.get("radiant_visibility", "unknown")),
            dire_visibility=VisibilityState(vis.get("dire_visibility", "unknown")),
            ability_levels=levels,
            sample_tick=sample["tick"],
            sample_age_ticks=tick - sample["tick"],
            inventory=self._inventory("hero", pid, tick, hero),
            cooldowns=tuple(self._cooldowns(pid, hero, tick)),
            active_modifiers=modifiers,
            teleport=teleport,
            facing=facing,
            respawn=respawn,
            buyback_cooldown=buyback,
            movement=self._movement("hero", pid, tick, hero),
        )

    def _couriers(self, tick):
        for courier in self.directory["couriers"]:
            cid = courier["courier_id"]
            sample = self.logs["courier_samples"].last(tick, cid)
            if not sample or not _open(courier, tick):
                continue
            status = self.logs["courier_status"].last(tick, cid)
            when = status["tick"] if status.get("present") else None
            yield s.CourierState(
                team=sample["team"],
                state=sample["state"],
                flying=sample["flying"],
                position=_xy(sample),
                sample_tick=sample["tick"],
                sample_age_ticks=tick - sample["tick"],
                handle=courier["handle"],
                owner_player_id=status.get("owner_player_id"),
                hp=status.get("hp"),
                max_hp=status.get("max_hp"),
                life_state=status.get("life_state"),
                status_tick=when,
                status_age_ticks=None if when is None else tick - when,
                inventory=self._inventory("courier", cid, tick),
                movement=self._movement("courier", cid, tick),
            )

    def _units(self, tick):
        for life in self.directory["units"]:
            uid = life["unit_id"]
            status = self.logs["unit_status"].last(tick, uid)
            if not status.get("present") or tick < life["first_seen_tick"]:
                continue
            point = self.logs["unit_positions"].last(tick, uid)
            position = _xy(point) if point else None
            yield _record(
                s.UnitState,
                life | status,
                status_tick=status["tick"],
                position=position,
                position_tick=point["tick"] if position is not None else None,
            )

    def _creeps(self, tick):
        if "creeps" not in self.layers or tick > self.meta["creep_horizon"]:
            return
        for life in self.directory["creeps"]:
            if life["start_tick"] > tick or not _open(life, tick):
                continue
            cid = life["interval_id"]
            identity = self.logs["creep_identity"].last(tick, cid)
            if not identity:
                continue
            health = self.logs["creep_health"].last(tick, cid)
            point = self.logs["creep_positions"].last(tick, cid)
            position = _xy(point) if point else None
            yield _record(
                s.CreepState,
                life | identity,
                hp=health.get("hp"),
                max_hp=health.get("max_hp"),
                status_tick=max(identity["tick"], health.get("tick", 0)),
                position=position,
                position_tick=point["tick"] if position is not None else None,
            )

    def at(self, tick):
        seconds, label, engine = _clock(self.meta, self.directory["pauses"], tick)

        def current(name):
            log = self.logs[name]
            for key in log.spans:
                row = log.last(tick, *key)
                if row and row.get("present", True):
                    yield row

        def active(name, model, start):
            return tuple(
                _record(model, r, position=_xy(r), age_ticks=tick - r[start])
                for r in self.directory[name]
                if r[start] <= tick and _open(r, tick)
            )

        return s.GameState(
            tick=tick,
            game_time_s=seconds,
            game_time_str=label,
            layers=self.layers,
            heroes=tuple(self._hero(row, tick, engine) for row in current("heroes")),
            wards=active("wards", s.WardState, "placed_tick"),
            runes=active("runes", s.RuneState, "spawn_tick"),
            couriers=tuple(self._couriers(tick)),
            buildings=tuple(_building(r, tick) for r in current("buildings")),
            glyphs=tuple(_record(s.GlyphState, r) for r in current("glyphs")),
            units=tuple(self._units(tick)),
            creeps=tuple(self._creeps(tick)),
            projectiles=None
            if self.projectiles is None
            else self.projectiles.at(
                tick, self.meta, self.logs["projectile_events"], self.directory["projectile_pauses"]
            ),
        )


def _linear(row):
    return _record(
        p.LinearLaunch,
        row,
        observed_tick=row["tick"],
        origin=_xy(row, "origin_"),
        velocity=_xy(row, "velocity_"),
        acceleration=_xy(row, "acceleration_"),
    )


def _tracking(row):
    return _record(
        p.TrackingLaunch,
        row,
        observed_tick=row["tick"],
        source_position=_xy(row, "source_"),
        target_position=_xy(row, "target_"),
    )


def _advance(origin, velocity, fraction):
    # Native motion uses binary32 operations, including intermediate rounding.
    return tuple(
        (
            np.array(origin, np.float32) + np.array(velocity, np.float32) * np.float32(fraction)
        ).tolist()
    )


class _Projectiles:
    def __init__(self, tables, errors):
        self.launches = {}
        self.intervals = {}
        for name in (
            "projectile_events",
            "linear_launches",
            "tracking_launches",
            "tracking_estimates",
        ):
            if "state_" + name not in tables:
                continue
            table = tables["state_" + name]
            ids = table["event_id"].to_numpy()
            starts = table["tick"].to_numpy()
            if np.any(ids[1:] <= ids[:-1]) or np.any(starts[1:] < starts[:-1]):
                errors.append(name + ": event order")
            if name == "projectile_events":
                if not np.array_equal(ids, np.arange(len(ids))):
                    errors.append(name + ": event id gaps")
                continue
            if name != "tracking_estimates":
                self.launches[name] = table, ids
            if "end_tick" in table.column_names:
                self.intervals[name] = table, starts, table["end_tick"].to_numpy()

    def _launch(self, name, event_id):
        table, ids = self.launches[name]
        i = int(ids.searchsorted(ids.dtype.type(event_id)))
        if i >= len(ids) or ids[i] != event_id:
            raise ValueError(f"Missing {name} event {event_id}")
        return table.slice(i, 1).to_pylist()[0]

    def _event(self, row):
        tick, event_id = row["tick"], row["event_id"]
        match row["message_id"]:
            case 471:
                return _linear(self._launch("linear_launches", event_id))
            case 518 | 519:
                return _tracking(self._launch("tracking_launches", event_id))
            case 472 | 571:
                return p.ProjectileDestroy(event_id, tick, row["handle"], row["message_id"] == 571)
            case 473:
                return p.ProjectileDodge(event_id, tick, row["entity_index"], row["attacks_only"])
            case 622:
                v = row["vector_x"], row["vector_y"], row["vector_z"]
                return p.ProjectileControlPoint(
                    event_id, tick, row["handle"], row["control_point"], None if None in v else v
                )
        raise ValueError(f"Unknown projectile message {row['message_id']}")

    def _active(self, name, tick, pauses):
        table, starts, ends = self.intervals[name]
        now = _unpaused(tick, pauses)
        mask = (starts <= tick) & (np.isnan(ends) | (ends > tick))
        indices = np.flatnonzero(mask)
        ages = now - starts[indices].astype(np.int64)
        # Avoid materializing arbitrarily many expired, open-ended tracking rows.
        for pause in pauses:
            end = pause["end_tick"] if not _open(pause, tick) else tick
            ages += np.clip(
                starts[indices].astype(np.int64) - pause["start_tick"],
                0,
                max(0, end - pause["start_tick"]),
            )
        if name == "tracking_estimates":
            live = ages < table["duration_ticks"].to_numpy()[indices]
            indices, ages = indices[live], ages[live]
        for i, age in zip(indices, ages, strict=True):
            yield table.slice(int(i), 1).to_pylist()[0], int(age)

    def at(self, tick, meta, events, pauses):
        estimates = [] if meta["include_estimates"] else None
        if tick > meta["projectile_horizon"]:
            return p.ProjectileState((), (), None if estimates is None else ())
        linear = []
        for row, age in self._active("linear_launches", tick, pauses):
            launch = _linear(row)
            position = None
            if row["supported"] and launch.origin is not None and launch.velocity is not None:
                point = _advance(launch.origin, launch.velocity, np.float32(age) / np.float32(30))
                if all(map(isfinite, point)):
                    position = point
            linear.append(p.LinearFlight(launch, position))
        if estimates is not None:
            for row, age in self._active("tracking_estimates", tick, pauses):
                launch = _tracking(self._launch("tracking_launches", row["event_id"]))
                origin, destination = _xy(row, "origin_"), _xy(row, "destination_")
                delta = np.array(destination, np.float32) - np.array(origin, np.float32)
                position = _advance(origin, delta, age / row["duration_ticks"])
                estimates.append(
                    p.TrackingEstimate(
                        launch, origin, destination, position, row["source_before_delta"]
                    )
                )
        return p.ProjectileState(
            tuple(self._event(r) for r in events.exact(tick)),
            tuple(linear),
            None if estimates is None else tuple(estimates),
        )


def _difference(path, expected, actual):
    if type(expected) is type(actual):
        if is_dataclass(expected):
            for f in fields(expected):
                a, b = getattr(expected, f.name), getattr(actual, f.name)
                if a != b:
                    return _difference(path + "." + f.name, a, b)
        if isinstance(expected, tuple):
            if len(expected) != len(actual):
                return _difference(path + ".length", len(expected), len(actual))
            for i, (a, b) in enumerate(zip(expected, actual, strict=True)):
                if a != b:
                    return _difference(f"{path}[{i}]", a, b)
    return {"field": path, "expected": repr(expected)[:160], "actual": repr(actual)[:160]}


def verify(
    match: ParsedMatch, tables: Mapping[str, pa.Table], ticks: Iterable[int]
) -> dict[str, Any]:
    """Compare every public GameState field against an independent table read.

    Args:
        match: Match parsed with the same layers and options as the export.
        tables: One replay's state tables, optionally reloaded from Parquet.
        ticks: Replay ticks to verify.

    Returns:
        JSON-serializable counts of unequal ticks, examples and ordering violations.
    """
    reader = _Reader(tables)
    checks = mismatches = 0
    examples = []
    by_field = Counter()
    records = Counter()
    for t in ticks:
        tick = int(t)
        expected = match.at(tick=tick)
        actual = reader.at(tick)
        checks += 1
        for f in fields(expected):
            value = getattr(expected, f.name)
            if isinstance(value, tuple):
                records[f.name] += len(value)
        if expected.projectiles is not None:
            records["projectile_events"] += len(expected.projectiles.events)
            records["linear"] += len(expected.projectiles.linear)
            records["estimated_tracking"] += len(expected.projectiles.estimated_tracking or ())
        if expected == actual:
            continue
        mismatches += 1
        for f in fields(expected):
            a, b = getattr(expected, f.name), getattr(actual, f.name)
            if a != b:
                by_field[f.name] += 1
                if len(examples) < 8:
                    examples.append({"tick": tick, **_difference(f.name, a, b)})
    return {
        "checks": checks,
        "mismatches": mismatches,
        "examples": examples,
        "ordering_errors": reader.errors,
        "mismatches_by_field": dict(by_field),
        "records": dict(records),
    }
