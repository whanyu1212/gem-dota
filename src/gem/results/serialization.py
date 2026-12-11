"""JSON serialization for :class:`ParsedMatch` and nested result dataclasses.

:func:`to_json` writes a parsed match as JSON: every serializable
``ParsedMatch`` field at the top level, preceded by ``schema_version`` and
``gem_version`` keys and, optionally, an ``analysis`` section. Raw high-volume
streams (``combat_log`` and ``entity_visibility_events``) can be omitted with
``include_combat_log=False`` and ``include_entity_visibility=False``.

Reference: gem-original; the field layout mirrors ``results/models.py``.
"""

from __future__ import annotations

import json
from collections.abc import Callable, Mapping
from dataclasses import fields
from importlib.metadata import PackageNotFoundError, version
from typing import TYPE_CHECKING, Any

from gem._deprecation import deprecated_field
from gem.combat.log import CombatLogEntry
from gem.results.models import EntityVisibilityEvent, HeroVisibilityEvent, ParsedMatch

if TYPE_CHECKING:
    from gem.analysis.bundle import MatchAnalysis

#: Version of the JSON layout written by :func:`to_json`. Bump it when a
#: structural change alters existing JSON field semantics for downstream
#: consumers.
#:
#: - 2: ``ParsedPlayer.lane_pos`` is OpenDota's nested ``{x: {y: count}}`` cell map
#:   (it was a flat ``{"x_y": count}`` map on a 64-unit world grid).
#: - 3: gem's fight list is ``fights`` (it was ``teamfights``).
#: - 4: the ``analysis`` section drops the interpretation removed in 0.13:
#:   ``smoke_fights``, the farming segment ``context``, and the Roshan tags,
#:   verdicts and territory fields.
SCHEMA_VERSION = 4

_SCALAR_TYPES: frozenset[type] = frozenset((int, float, str, bool, type(None)))


def _combat_log_entry_to_dict(e: CombatLogEntry) -> dict[str, Any]:
    return {
        "tick": e.tick,
        "log_type": e.log_type,
        "attacker_name": e.attacker_name,
        "damage_source_name": e.damage_source_name,
        "target_name": e.target_name,
        "inflictor_name": e.inflictor_name,
        "value": e.value,
        "attacker_is_hero": e.attacker_is_hero,
        "target_is_hero": e.target_is_hero,
        "attacker_is_illusion": e.attacker_is_illusion,
        "target_is_illusion": e.target_is_illusion,
        "ability_level": e.ability_level,
        "gold_reason": e.gold_reason,
        "xp_reason": e.xp_reason,
        "value_name": e.value_name,
        "damage_type": e.damage_type,
        "stun_duration": e.stun_duration,
        "neutral_camp_type": e.neutral_camp_type,
        "neutral_camp_team": e.neutral_camp_team,
        "location_x": e.location_x,
        "location_y": e.location_y,
        "timestamp_s": e.timestamp_s,
        "game_time_s": e.game_time_s,
        "will_reincarnate": e.will_reincarnate,
        "visible_radiant": e.visible_radiant,
        "visible_dire": e.visible_dire,
        "modifier_duration_s": e.modifier_duration_s,
        "modifier_elapsed_duration_s": e.modifier_elapsed_duration_s,
        "attacker_team": e.attacker_team,
        "target_team": e.target_team,
        "source": e.source,
        "aura_modifier": e.aura_modifier,
        "modifier_purged": e.modifier_purged,
        "modifier_purged_duration_s": e.modifier_purged_duration_s,
        "rune_type": e.rune_type,
        "attacker_is_hero_present": e.attacker_is_hero_present,
        "target_is_hero_present": e.target_is_hero_present,
        "attacker_is_illusion_present": e.attacker_is_illusion_present,
        "target_is_illusion_present": e.target_is_illusion_present,
        "assist_players": list(e.assist_players),
    }


def _hero_visibility_event_to_dict(e: HeroVisibilityEvent) -> dict[str, Any]:
    return {
        "tick": e.tick,
        "player_id": e.player_id,
        "hero_name": e.hero_name,
        "entity_index": e.entity_index,
        "entity_serial": e.entity_serial,
        "radiant_state": e.radiant_state,
        "dire_state": e.dire_state,
    }


def _entity_visibility_event_to_dict(e: EntityVisibilityEvent) -> dict[str, Any]:
    return {
        "tick": e.tick,
        "entity_index": e.entity_index,
        "entity_serial": e.entity_serial,
        "class_name": e.class_name,
        "npc_name": e.npc_name,
        "team": e.team,
        "active": e.active,
        "radiant_state": e.radiant_state,
        "dire_state": e.dire_state,
    }


_DIRECT_BUILDERS: dict[type, Callable[[Any], dict[str, Any]]] = {
    CombatLogEntry: _combat_log_entry_to_dict,
    HeroVisibilityEvent: _hero_visibility_event_to_dict,
    EntityVisibilityEvent: _entity_visibility_event_to_dict,
}


_FIELD_SPECS_CACHE: dict[type, tuple[tuple[str, deprecated_field | None], ...]] = {}


def _serializable_field_specs(cls: type) -> tuple[tuple[str, deprecated_field | None], ...]:
    cached = _FIELD_SPECS_CACHE.get(cls)
    if cached is not None:
        return cached
    specs: list[tuple[str, deprecated_field | None]] = []
    for f in fields(cls):
        if not f.metadata.get("serialize", True):
            continue
        dep: deprecated_field | None = None
        for klass in cls.__mro__:
            if f.name in vars(klass):
                descriptor = vars(klass)[f.name]
                if isinstance(descriptor, deprecated_field):
                    dep = descriptor
                break
        specs.append((f.name, dep))
    result = tuple(specs)
    _FIELD_SPECS_CACHE[cls] = result
    return result


def _dataclass_to_dict(
    value: Any,
    *,
    skip: frozenset[str] = frozenset(),
) -> dict[str, Any]:
    scalars = _SCALAR_TYPES
    out: dict[str, Any] = {}
    for name, dep in _serializable_field_specs(type(value)):
        if name in skip:
            continue
        raw = dep.read(value) if dep is not None else getattr(value, name)
        out[name] = raw if type(raw) in scalars else _to_json_compatible(raw)
    return out


def _to_json_compatible(value: Any) -> Any:
    """Recursively convert values to JSON-compatible Python types."""
    t = type(value)
    scalars = _SCALAR_TYPES
    if t in scalars:
        return value
    builder = _DIRECT_BUILDERS.get(t)
    if builder is not None:
        return builder(value)
    if t is list:
        if not value:
            return []
        first_type = type(value[0])
        elem_builder = _DIRECT_BUILDERS.get(first_type)
        if elem_builder is not None:
            return [
                elem_builder(v) if type(v) is first_type else _to_json_compatible(v) for v in value
            ]
        return [v if type(v) in scalars else _to_json_compatible(v) for v in value]
    if t is dict:
        return {
            k if type(k) is str else str(k): (v if type(v) in scalars else _to_json_compatible(v))
            for k, v in value.items()
        }
    if t is tuple or t is set:
        return [v if type(v) in scalars else _to_json_compatible(v) for v in value]
    if hasattr(t, "__dataclass_fields__"):
        return _dataclass_to_dict(value)
    if isinstance(value, Mapping):
        return {
            k if type(k) is str else str(k): (v if type(v) in scalars else _to_json_compatible(v))
            for k, v in value.items()
        }
    if isinstance(value, (list, tuple, set)):
        return [v if type(v) in scalars else _to_json_compatible(v) for v in value]
    return value


def to_dict(value: Any) -> Any:
    """Convert a supported dataclass or nested value to JSON-compatible data.

    Args:
        value: Parsed match, analysis assessment, or another supported nested value.

    Returns:
        A recursively converted JSON-compatible value.
    """
    return _to_json_compatible(value)


def _gem_version() -> str:
    try:
        return version("gem-dota")
    except PackageNotFoundError:
        return "unknown"


def to_json(
    match: ParsedMatch,
    *,
    analysis: MatchAnalysis | None = None,
    include_combat_log: bool = True,
    include_entity_visibility: bool = True,
    indent: int | None = None,
    sort_keys: bool = False,
) -> str:
    """Serialize a :class:`ParsedMatch` to a JSON string.

    Every serializable ``ParsedMatch`` field is written at the top level,
    preceded by ``schema_version`` and ``gem_version``. When ``analysis`` is
    given, its results are added under an ``analysis`` key.

    Pass ``include_combat_log=False`` and/or ``include_entity_visibility=False``
    to omit the large raw top-level streams (``combat_log`` and
    ``entity_visibility_events``) before serialization; per-player logs
    (``kills_log``, ``purchase_log``, ``runes_log``, ``buyback_log``) and
    ``hero_visibility_events`` remain included.

    Args:
        match: The parsed match to serialize.
        analysis: Optional :class:`MatchAnalysis`, e.g. from :func:`gem.analyze`.
        include_combat_log: Whether to include the top-level ``combat_log``
            stream (default ``True``). When ``False``, the key is omitted.
        include_entity_visibility: Whether to include the top-level
            ``entity_visibility_events`` stream (default ``True``). When
            ``False``, the key is omitted.
        indent: Indentation passed to :func:`json.dumps`.
        sort_keys: Whether to sort object keys.

    Returns:
        A strict JSON string (no ``NaN`` or ``Infinity`` literals).

    Raises:
        ValueError: If the match contains a ``NaN`` or infinite float.
    """
    skip_fields: list[str] = []
    if not include_combat_log:
        skip_fields.append("combat_log")
    if not include_entity_visibility:
        skip_fields.append("entity_visibility_events")
    skip = frozenset(skip_fields)

    payload: dict[str, Any] = {
        "schema_version": SCHEMA_VERSION,
        "gem_version": _gem_version(),
    }
    payload.update(_dataclass_to_dict(match, skip=skip))
    if analysis is not None:
        payload["analysis"] = _to_json_compatible(analysis)
    return json.dumps(payload, indent=indent, sort_keys=sort_keys, allow_nan=False)
