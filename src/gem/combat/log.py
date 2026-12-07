"""Combat log ingestion for Dota 2 Source 2 replays.

Handles two formats, both naming units by index into the ``CombatLogNames``
string table:

- S2 (current): ``CMsgDOTACombatLogEntry``. Current replays send one per inner
  message ``DOTA_UM_CombatLogDataHLTV`` (554); the parser also accepts the
  ``CDOTAUserMsg_CombatLogBulkData`` wrapper, which no replay checked uses.
- S1 (legacy): the ``dota_combatlog`` game event (``CMsgSource1LegacyGameEvent``).
  No replay checked uses it either (builds 6559 to 6918).

Both produce the same ``CombatLogEntry``. Rune pickups arrive as a chat event
instead, and become ``PICKUP_RUNE`` entries.

References:
    skadistats/clarity processor/gameevents/CombatLog.java (pinned revision in
    CLAUDE.md)
    odota/parser Parse.java (pinned revision in CLAUDE.md)
"""

from __future__ import annotations

import math
from collections.abc import Callable
from dataclasses import dataclass
from enum import Enum
from typing import Any

# ---------------------------------------------------------------------------
# Combat log type constants
# ---------------------------------------------------------------------------

# Sentinel proto_id for surfaced labels with no decoded wire type.
_NO_PROTO_ID = -1


class CombatLogType(str, Enum):
    """The combat-log entry types this parser surfaces.

    Subclasses ``(str, Enum)`` so members compare equal to their string label
    (``CombatLogType.DAMAGE == "DAMAGE"``), work in ``in (...)`` membership
    checks, and match ``case "DAMAGE":`` patterns — keeping the historical
    string-based API backward compatible while adding type safety. (``StrEnum``
    would be cleaner but is Python 3.11+; the project floor is 3.10.)

    Each member also carries ``proto_id`` — the ``DOTA_COMBATLOG_TYPES`` integer
    from the replay wire format — so the int→label mapping and the legacy
    ``COMBAT_LOG_TYPES`` frozenset both derive from this single source of truth.
    Members emitted only from derived paths (not decoded from a wire type) use
    ``proto_id = _NO_PROTO_ID`` and are excluded from the int→label mapping.

    Reference: dota_shared_enums.proto ``DOTA_COMBATLOG_TYPES``.
    Note: proto types 7 (LOCATION) and 9 (GAME_STATE) are intentionally not
    surfaced.
    """

    # __str__ from Enum would render "CombatLogType.DAMAGE"; restore str's so
    # str(member) == "DAMAGE" (f-strings already use str.__format__).
    __str__ = str.__str__

    proto_id: int

    def __new__(cls, label: str, proto_id: int) -> CombatLogType:
        member = str.__new__(cls, label)
        member._value_ = label
        member.proto_id = proto_id
        return member

    DAMAGE = ("DAMAGE", 0)
    HEAL = ("HEAL", 1)
    MODIFIER_ADD = ("MODIFIER_ADD", 2)
    MODIFIER_REMOVE = ("MODIFIER_REMOVE", 3)
    DEATH = ("DEATH", 4)
    ABILITY = ("ABILITY", 5)
    ITEM = ("ITEM", 6)
    GOLD = ("GOLD", 8)
    XP = ("XP", 10)
    PURCHASE = ("PURCHASE", 11)
    BUYBACK = ("BUYBACK", 12)
    NEUTRAL_CAMP_STACK = ("NEUTRAL_CAMP_STACK", 20)
    PICKUP_RUNE = ("PICKUP_RUNE", 21)
    # The game's own multi-kill (value = kills in the chain, 2+) and kill-streak
    # (value = streak length, 3+) announcements; attacker_name is the hero.
    MULTIKILL = ("MULTIKILL", 15)
    KILLSTREAK = ("KILLSTREAK", 16)
    # Sentinel for proto types we do not model. Unmapped wire types are labelled
    # UNKNOWN (never DAMAGE) so the aggregator's match statement falls through to
    # a no-op instead of counting them as hero damage. Mirrors OpenDota's
    # ``default: break`` in CreateParsedDataBlob.processExpand and Clarity
    # resolving the true enum rather than substituting DAMAGE. Notably this stops
    # CRITICAL_DAMAGE (39) — already logged as a separate type-0 DAMAGE entry —
    # from double-counting the crit, and MODIFIER_STACK_EVENT (19) from inflating
    # damage aggregates.
    UNKNOWN = ("UNKNOWN", _NO_PROTO_ID)


class CombatLogSource(str, Enum):
    """Wire path from which a combat-log entry was normalized."""

    __str__ = str.__str__

    UNKNOWN = "unknown"
    S1_GAME_EVENT = "s1_game_event"
    S2_DIRECT = "s2_direct"
    S2_BULK = "s2_bulk"


# Backward-compatible frozenset of label strings, derived from the enum.
COMBAT_LOG_TYPES: frozenset[str] = frozenset(t.value for t in CombatLogType)

# Mapping from DOTA_COMBATLOG_TYPES int → enum member, derived from the enum.
# Excludes members with no decoded wire type; unmapped proto types fall back to
# UNKNOWN at the call site.
_LOG_TYPE_NAMES: dict[int, CombatLogType] = {
    t.proto_id: t for t in CombatLogType if t.proto_id != _NO_PROTO_ID
}

# Mapping from CMsgDOTACombatLogEntry.damage_type uint32 → normalized label.
# Despite the HeroDamageType proto enum using 0/1/2, the combat-log wire value
# uses a 1-based scheme: 1=physical, 2=magical, 4=pure.
# Value 0 = field unset (proto default) — occurs for damage against non-hero units
# (wards, creeps, zombies) where Valve does not populate the type field.
# Verified empirically against real replay data.
_DAMAGE_TYPE_NAMES: dict[int, str] = {
    0: "others",
    1: "physical",
    2: "magical",
    4: "pure",
}

# S1 dota_combatlog game event field names (from Clarity S1CombatLogIndices)
_S1_FIELD_TYPE = "type"
_S1_FIELD_TARGET = "targetname"
_S1_FIELD_ATTACKER = "attackername"
_S1_FIELD_SOURCE = "sourcename"
_S1_FIELD_INFLICTOR = "inflictorname"
_S1_FIELD_ATTACKER_ILLUSION = "attackerillusion"
_S1_FIELD_TARGET_ILLUSION = "targetillusion"
_S1_FIELD_ATTACKER_HERO = "attackerhero"
_S1_FIELD_TARGET_HERO = "targethero"
_S1_FIELD_VALUE = "value"
_S1_FIELD_ABILITY_LEVEL = "ability_level"
_S1_FIELD_GOLD_REASON = "gold_reason"
_S1_FIELD_XP_REASON = "xp_reason"


# ---------------------------------------------------------------------------
# Data model
# ---------------------------------------------------------------------------


@dataclass
class CombatLogEntry:
    """One decoded combat log entry.

    Attributes:
        tick: Game tick at which the event occurred.
        log_type: The :class:`CombatLogType` for this entry. Compares equal to
            its string label (e.g. ``log_type == "DAMAGE"``) for backward
            compatibility.
        attacker_name: Name of the attacker unit/hero.
        damage_source_name: Name of the unit credited as the *source* of the
            damage/heal (``damage_source_name`` in the proto). For summon/spell
            damage this is the owning hero even when ``attacker_name`` is the
            summon or projectile. OpenDota attributes the per-target
            ``damage``/``healing`` dicts and the ``hero_damage``/``tower_damage``
            scalars to this field (``unit = e.sourcename``), not ``attacker_name``.
            Empty when the source index is unset. On ``MODIFIER_ADD`` /
            ``MODIFIER_REMOVE`` entries it does not name the applying unit (it
            holds other heroes' or modifiers' names), so read ``attacker_name``
            there. Reference: ``parser/Parse.java``
            (``sourcename = cle.getDamageSourceName()``).
        target_name: Name of the target unit/hero.
        inflictor_name: Ability or item that caused the event.
        value: Numeric value (damage, heal amount, gold, xp, etc.). For
            PICKUP_RUNE entries, the player slot (0-9) that picked up the rune.
        attacker_is_hero: True if the attacker is a hero.
        target_is_hero: True if the target is a hero.
        attacker_is_illusion: True if the attacker is an illusion.
        target_is_illusion: True if the target is an illusion.
        ability_level: Ability level (for ability/item events).
        gold_reason: Gold reason code (for GOLD events). PICKUP_RUNE entries
            also store the rune type here, for compatibility; prefer ``rune_type``.
        xp_reason: XP reason code (for XP events).
        value_name: Resolved name for the value field (PURCHASE events: item name).
        damage_type: Damage type label for DAMAGE events ("physical", "magical", "pure").
        stun_duration: Duration of stun applied by this event in seconds (S2 only; 0.0 if none).
        neutral_camp_type: Raw neutral camp type from the replay combat log, or 0 if absent.
        neutral_camp_team: Raw neutral camp team from the replay combat log, or 0 if absent.
        location_x: Raw combat-log event x coordinate, or ``None`` if absent.
        location_y: Raw combat-log event y coordinate, or ``None`` if absent.
        timestamp_s: Raw S2 combat-log timestamp in seconds, or ``None`` for S1/derived events.
        game_time_s: OpenDota-style game-relative combat-log time in seconds, or ``None`` when
            the game-start combat-log marker has not been observed. ``PICKUP_RUNE``
            entries come from chat events and are ``None`` when emitted; assembly
            later sets them to OpenDota's chat-event (tick-start) time, so only
            entries in a finished ``ParsedMatch`` carry it.
        will_reincarnate: True if this DEATH is a reincarnation/aegis *trigger*
            (the hero will return), not a final death (S2 only; always False for
            S1). Consumers counting deaths should skip entries where this is True.
        visible_radiant: Whether the event was visible to Radiant in S2, or
            ``None`` when the optional field is absent (always ``None`` for S1).
        visible_dire: Whether the event was visible to Dire in S2, or ``None``
            when the optional field is absent (always ``None`` for S1).
        modifier_duration_s: Intended modifier duration in seconds in S2, or
            ``None`` when the optional field is absent (always ``None`` for S1).
        modifier_elapsed_duration_s: Elapsed modifier duration in seconds in
            S2, or ``None`` when the optional field is absent (always ``None``
            for S1).
        attacker_team: Raw attacker team number in S2, or ``None`` when the
            optional field is absent (always ``None`` for S1).
        target_team: Raw target team number in S2, or ``None`` when the optional
            field is absent (always ``None`` for S1).
        source: Wire path that supplied this entry.
        aura_modifier: S2 aura-modifier flag, preserving absent versus false.
        modifier_purged: S2 purge flag, preserving absent versus false.
        modifier_purged_duration_s: S2 purged-duration evidence in seconds.
        rune_type: The replay's rune code for PICKUP_RUNE entries, or the S2
            ``rune_type`` field when present; ``None`` otherwise.
        attacker_is_hero_present: Whether the wire event explicitly supplied
            ``attacker_is_hero``.
        target_is_hero_present: Whether the wire event explicitly supplied
            ``target_is_hero``.
        attacker_is_illusion_present: Whether the wire event explicitly supplied
            ``attacker_is_illusion``.
        target_is_illusion_present: Whether the wire event explicitly supplied
            ``target_is_illusion``.
        assist_players: Raw S2 ``CMsgDOTACombatLogEntry.assist_players`` player
            IDs on ``DEATH`` entries, or empty tuple otherwise.
    """

    tick: int
    log_type: CombatLogType
    attacker_name: str = ""
    damage_source_name: str = ""
    target_name: str = ""
    inflictor_name: str = ""
    value: int = 0
    attacker_is_hero: bool = False
    target_is_hero: bool = False
    attacker_is_illusion: bool = False
    target_is_illusion: bool = False
    ability_level: int = 0
    gold_reason: int = 0
    xp_reason: int = 0
    value_name: str = ""
    damage_type: str = ""
    stun_duration: float = 0.0
    neutral_camp_type: int = 0
    neutral_camp_team: int = 0
    location_x: float | None = None
    location_y: float | None = None
    timestamp_s: float | None = None
    game_time_s: int | None = None
    will_reincarnate: bool = False
    visible_radiant: bool | None = None
    visible_dire: bool | None = None
    modifier_duration_s: float | None = None
    modifier_elapsed_duration_s: float | None = None
    attacker_team: int | None = None
    target_team: int | None = None
    source: CombatLogSource = CombatLogSource.UNKNOWN
    aura_modifier: bool | None = None
    modifier_purged: bool | None = None
    modifier_purged_duration_s: float | None = None
    rune_type: int | None = None
    attacker_is_hero_present: bool = False
    target_is_hero_present: bool = False
    attacker_is_illusion_present: bool = False
    target_is_illusion_present: bool = False
    assist_players: tuple[int, ...] = ()

    def visible_to(self, team: int) -> bool | None:
        """Return this event's S2 visibility flag for a playing team.

        Args:
            team: Radiant (2) or Dire (3).

        Returns:
            ``True`` or ``False`` when the optional S2 field was present, or
            ``None`` for an absent S2 field and all S1 events.

        Raises:
            ValueError: If ``team`` is not 2 or 3.
        """
        if team == 2:
            return self.visible_radiant
        if team == 3:
            return self.visible_dire
        raise ValueError("team must be 2 (Radiant) or 3 (Dire)")


CombatLogHandler = Callable[[CombatLogEntry], None]


# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------


def opendota_translate(name: str) -> str | None:
    """Normalize an inflictor/item name to OpenDota's dict-key convention.

    OpenDota keys its ability/item/damage dicts on a translated name: the
    ``item_`` prefix is stripped (so ``item_blink`` becomes ``blink``) and the
    ``dota_unknown`` placeholder (auto-attacks / no inflictor) is dropped
    entirely so it never appears as a dict key.

    Args:
        name: The raw inflictor/item name from a combat log entry.

    Returns:
        The translated name, or ``None`` when the name should be omitted
        (``dota_unknown``).

    Reference: odota/parser CreateParsedDataBlob.translate.
    """
    if name == "dota_unknown":
        return None
    if name.startswith("item_"):
        return name[5:]
    return name


def _resolve_name(name_table: Any, index: int) -> str:
    """Resolve a name index via the CombatLogNames string table.

    The string table stores items as ``dict[int, (key_str, value_bytes)]``.
    Index 0 means "no name" — return empty string.

    Args:
        name_table: A StringTable object whose ``.items`` is a
            ``dict[int, (str, bytes)]``.
        index: The integer name index from the combat log entry.

    Returns:
        The resolved name string, or empty string if not found.
    """
    if index == 0:
        return ""
    item = name_table.items.get(index)
    if item is None:
        return ""
    key, _ = item
    return key


# ---------------------------------------------------------------------------
# Processor
# ---------------------------------------------------------------------------


def _finite_or_zero(value: float) -> float:
    raw = float(value)
    return raw if math.isfinite(raw) else 0.0


def _finite_or_none(value: float) -> float | None:
    raw = float(value)
    return raw if math.isfinite(raw) else None


class CombatLogProcessor:
    """Parses and dispatches combat log entries.

    Attributes:
        _handlers: Registered CombatLogHandler callables.
    """

    def __init__(self) -> None:
        self._handlers: list[CombatLogHandler] = []

    def on_combat_log_entry(self, handler: CombatLogHandler) -> None:
        """Register a handler to receive decoded CombatLogEntry objects.

        Args:
            handler: Callable ``(CombatLogEntry) -> None``.
        """
        self._handlers.append(handler)

    def process_rune_pickup(self, player_slot: int, rune_type: int, tick: int = 0) -> None:
        """Emit a PICKUP_RUNE CombatLogEntry from a CDOTAUserMsg_ChatEvent.

        Args:
            player_slot: Player slot (0-9) from ChatEvent.playerid_1.
            rune_type: Rune type integer from ChatEvent.value.
            tick: Current game tick.
        """
        entry = CombatLogEntry(
            tick=tick,
            log_type=CombatLogType.PICKUP_RUNE,
            value=player_slot,
            gold_reason=rune_type,
            rune_type=rune_type,
            source=CombatLogSource.UNKNOWN,
        )
        self._emit(entry)

    def _emit(self, entry: Any) -> None:
        """Dispatch an entry to all registered handlers.

        Args:
            entry: A CombatLogEntry (or any object, for testing).
        """
        for h in self._handlers:
            h(entry)

    def process_s1_event(self, game_event: Any, name_table: Any, tick: int = 0) -> None:
        """Parse a ``dota_combatlog`` S1 game event and emit a CombatLogEntry.

        Names are integer indices resolved via the CombatLogNames string table.

        Args:
            game_event: A ``GameEvent`` object with typed field accessors
                (``get_int32``, ``get_bool``).
            name_table: An object with an ``items`` dict mapping int index →
                ``(key_str, value_bytes)`` for name resolution.
            tick: Current game tick.
        """
        type_val, _ = game_event.get_int32(_S1_FIELD_TYPE)
        log_type = _LOG_TYPE_NAMES.get(type_val, CombatLogType.UNKNOWN)

        attacker_idx, _ = game_event.get_int32(_S1_FIELD_ATTACKER)
        source_idx, _ = game_event.get_int32(_S1_FIELD_SOURCE)
        target_idx, _ = game_event.get_int32(_S1_FIELD_TARGET)
        inflictor_idx, _ = game_event.get_int32(_S1_FIELD_INFLICTOR)

        value, _ = game_event.get_int32(_S1_FIELD_VALUE)
        attacker_illusion, attacker_illusion_err = game_event.get_bool(_S1_FIELD_ATTACKER_ILLUSION)
        target_illusion, target_illusion_err = game_event.get_bool(_S1_FIELD_TARGET_ILLUSION)
        # Legacy S1 descriptors may omit attackerhero/targethero. Clarity defaults
        # these to True when the index is absent (S1CombatLogEntry: the nullable
        # attackerHeroIdx/targetHeroIdx fall back to `: true`), so a missing field
        # means "is a hero" — not "is not a hero". get_bool returns a non-None
        # error when the field is absent from the schema; default to True then.
        attacker_hero, attacker_hero_err = game_event.get_bool(_S1_FIELD_ATTACKER_HERO)
        if attacker_hero_err is not None:
            attacker_hero = True
        target_hero, target_hero_err = game_event.get_bool(_S1_FIELD_TARGET_HERO)
        if target_hero_err is not None:
            target_hero = True
        ability_level, _ = game_event.get_int32(_S1_FIELD_ABILITY_LEVEL)
        gold_reason, _ = game_event.get_int32(_S1_FIELD_GOLD_REASON)
        xp_reason, _ = game_event.get_int32(_S1_FIELD_XP_REASON)

        # PURCHASE events carry the item name as a CombatLogNames index in `value`
        # (same as the S2 path). Resolve it so S1 purchase logs keep item names;
        # value_name is the purchase-count key, so a blank name would mis-key the
        # per-item purchase aggregates. Reference: Clarity
        # S1CombatLogEntry.getValueName() = readCombatLogName(valueIdx).
        value_name = ""
        if log_type == "PURCHASE":
            value_name = _resolve_name(name_table, value)

        entry = CombatLogEntry(
            tick=tick,
            log_type=log_type,
            attacker_name=_resolve_name(name_table, attacker_idx),
            damage_source_name=_resolve_name(name_table, source_idx),
            target_name=_resolve_name(name_table, target_idx),
            inflictor_name=_resolve_name(name_table, inflictor_idx),
            value=value,
            value_name=value_name,
            attacker_is_hero=attacker_hero,
            target_is_hero=target_hero,
            attacker_is_illusion=attacker_illusion,
            target_is_illusion=target_illusion,
            ability_level=ability_level,
            gold_reason=gold_reason,
            xp_reason=xp_reason,
            source=CombatLogSource.S1_GAME_EVENT,
            attacker_is_hero_present=attacker_hero_err is None,
            target_is_hero_present=target_hero_err is None,
            attacker_is_illusion_present=attacker_illusion_err is None,
            target_is_illusion_present=target_illusion_err is None,
        )
        self._emit(entry)

    def process_s2_bulk(self, msg: Any, name_table: Any, tick: int = 0) -> None:
        """Parse a CDOTAUserMsg_CombatLogBulkData and emit CombatLogEntry per entry.

        Args:
            msg: A ``CDOTAUserMsg_CombatLogBulkData`` protobuf message whose
                ``combat_entries`` field is a repeated ``CMsgDOTACombatLogEntry``.
            name_table: String table with ``items`` dict for name resolution.
            tick: Current game tick.
        """
        for entry_msg in msg.combat_entries:
            self.process_s2_entry(
                entry_msg,
                name_table,
                tick=tick,
                source=CombatLogSource.S2_BULK,
            )

    def process_s2_entry(
        self,
        msg: Any,
        name_table: Any,
        tick: int = 0,
        game_time_s: int | None = None,
        source: CombatLogSource = CombatLogSource.S2_DIRECT,
    ) -> None:
        """Parse a CMsgDOTACombatLogEntry and emit a CombatLogEntry.

        Args:
            msg: A ``CMsgDOTACombatLogEntry``-like protobuf message with
                integer name indices and flag attributes.
            name_table: An object with an ``items`` dict mapping int index →
                ``(key_str, value_bytes)`` for name resolution.
            tick: Current game tick.
            game_time_s: Optional game-relative timestamp computed by
                ``ReplayParser`` from the combat-log ``GAME_STATE`` marker.
            source: Wire path that supplied the S2 entry.
        """
        log_type = _LOG_TYPE_NAMES.get(msg.type, CombatLogType.UNKNOWN)

        attacker_name = _resolve_name(name_table, msg.attacker_name)
        damage_source_name = _resolve_name(name_table, msg.damage_source_name)
        target_name = _resolve_name(name_table, msg.target_name)
        inflictor_name = _resolve_name(name_table, msg.inflictor_name)

        # For PURCHASE events, msg.value is a CombatLogNames index for the item name.
        # Reference: odota/Parse.java cle.getValueName() for DOTA_COMBATLOG_PURCHASE
        value_name = ""
        if log_type == "PURCHASE":
            value_name = _resolve_name(name_table, msg.value)

        # msg.value is proto uint32 but Dota encodes signed values (e.g. gold lost)
        # as two's complement. Reinterpret as signed int32.
        # Reference: clarity-examples/combatlog/Main.java — cle.getValue() < 0 check
        raw_value = msg.value
        value = raw_value if raw_value < 0x80000000 else raw_value - 0x100000000

        stun_duration = _finite_or_zero(msg.stun_duration) if msg.HasField("stun_duration") else 0.0
        neutral_camp_type = msg.neutral_camp_type if msg.HasField("neutral_camp_type") else 0
        neutral_camp_team = msg.neutral_camp_team if msg.HasField("neutral_camp_team") else 0
        location_x = _finite_or_none(msg.location_x) if msg.HasField("location_x") else None
        location_y = _finite_or_none(msg.location_y) if msg.HasField("location_y") else None
        timestamp_s = _finite_or_none(msg.timestamp) if msg.HasField("timestamp") else None
        # will_reincarnate marks a DEATH that is a reincarnation/aegis *trigger*,
        # not a final death — the hero comes back, so it must not be counted as a
        # death. Reference: skadistats/clarity S2CombatLogEntry.isWillReincarnate (proto
        # field 78). S1 has no equivalent field.
        will_reincarnate = bool(msg.will_reincarnate) if msg.HasField("will_reincarnate") else False
        visible_radiant = (
            bool(msg.is_visible_radiant) if msg.HasField("is_visible_radiant") else None
        )
        visible_dire = bool(msg.is_visible_dire) if msg.HasField("is_visible_dire") else None
        modifier_duration_s = (
            _finite_or_none(msg.modifier_duration) if msg.HasField("modifier_duration") else None
        )
        modifier_elapsed_duration_s = (
            _finite_or_none(msg.modifier_elapsed_duration)
            if msg.HasField("modifier_elapsed_duration")
            else None
        )
        attacker_team = int(msg.attacker_team) if msg.HasField("attacker_team") else None
        target_team = int(msg.target_team) if msg.HasField("target_team") else None
        aura_modifier = bool(msg.aura_modifier) if msg.HasField("aura_modifier") else None
        modifier_purged = bool(msg.modifier_purged) if msg.HasField("modifier_purged") else None
        modifier_purged_duration_s = (
            _finite_or_none(msg.modifier_purged_duration)
            if msg.HasField("modifier_purged_duration")
            else None
        )
        rune_type = int(msg.rune_type) if msg.HasField("rune_type") else None
        damage_type = ""
        if log_type == "DAMAGE" and hasattr(msg, "damage_type"):
            damage_type = _DAMAGE_TYPE_NAMES.get(msg.damage_type, "")
        assist_players = (
            tuple(int(pid) for pid in msg.assist_players)
            if log_type == "DEATH" and hasattr(msg, "assist_players")
            else ()
        )
        entry = CombatLogEntry(
            tick=tick,
            log_type=log_type,
            attacker_name=attacker_name,
            damage_source_name=damage_source_name,
            target_name=target_name,
            inflictor_name=inflictor_name,
            value=value,
            attacker_is_hero=msg.is_attacker_hero,
            target_is_hero=msg.is_target_hero,
            attacker_is_illusion=msg.is_attacker_illusion,
            target_is_illusion=msg.is_target_illusion,
            ability_level=msg.ability_level,
            gold_reason=msg.gold_reason,
            xp_reason=msg.xp_reason,
            value_name=value_name,
            damage_type=damage_type,
            stun_duration=stun_duration,
            neutral_camp_type=neutral_camp_type,
            neutral_camp_team=neutral_camp_team,
            location_x=location_x,
            location_y=location_y,
            timestamp_s=timestamp_s,
            game_time_s=game_time_s,
            will_reincarnate=will_reincarnate,
            visible_radiant=visible_radiant,
            visible_dire=visible_dire,
            modifier_duration_s=modifier_duration_s,
            modifier_elapsed_duration_s=modifier_elapsed_duration_s,
            attacker_team=attacker_team,
            target_team=target_team,
            source=source,
            aura_modifier=aura_modifier,
            modifier_purged=modifier_purged,
            modifier_purged_duration_s=modifier_purged_duration_s,
            rune_type=rune_type,
            attacker_is_hero_present=msg.HasField("is_attacker_hero"),
            target_is_hero_present=msg.HasField("is_target_hero"),
            attacker_is_illusion_present=msg.HasField("is_attacker_illusion"),
            target_is_illusion_present=msg.HasField("is_target_illusion"),
            assist_players=assist_players,
        )
        self._emit(entry)
