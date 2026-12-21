"""Player state snapshot and time-series dataclasses for the player extractor.

Contains the data models and helper functions for sampling hero entity state.
These are implementation details of the ``extractors`` package; consumers should
import ``PlayerStateSnapshot`` and ``PlayerTimeSeries`` from
``gem.extractors.players`` or ``gem.extractors``.
"""

from __future__ import annotations

import math
import re
from dataclasses import dataclass, field
from functools import lru_cache
from typing import TYPE_CHECKING, Any

from gem.schema.sendtable.models import FieldAccessPlan

if TYPE_CHECKING:
    from gem.state.entities import Entity
    from gem.state.string_table import StringTable

# ---------------------------------------------------------------------------
# Constants
# ---------------------------------------------------------------------------

_CELL_SIZE = 128  # Source 2 world units per grid cell
_HERO_CLASS_PREFIX = "CDOTA_Unit_Hero_"
_ENTITY_NAME_FIELDS = FieldAccessPlan(
    ("m_pEntity.m_nameStringTableIndex", "m_pEntity.m_nameStringableIndex")
)

# Dota team ids on ``CDOTA_PlayerResource.m_vecPlayerData.*.m_iPlayerTeam``.
# Spectators/coaches use other ids (1/14) and are skipped by the scan.
TEAM_RADIANT = 2
TEAM_DIRE = 3
# CDOTA_PlayerResource rows to scan when building the logical→resource remap.
# A coach occupies a row, so the 10 players can span more than 10 indices.
PLAYER_RESOURCE_SCAN_LIMIT = 30

_POSITION_FIELDS = FieldAccessPlan(
    (
        "CBodyComponent.m_cellX",
        "CBodyComponent.m_cellY",
        "CBodyComponent.m_vecX",
        "CBodyComponent.m_vecY",
    )
)
_PLAYER_ID_FIELDS = FieldAccessPlan(("m_nPlayerID", "m_iPlayerID", "m_iPlayerOwnerID"))
_PLAYER_RESOURCE_FIELDS = FieldAccessPlan(
    tuple(
        field_name
        for resource_idx in range(PLAYER_RESOURCE_SCAN_LIMIT)
        for field_name in (
            f"m_vecPlayerData.{resource_idx:04d}.m_iPlayerTeam",
            f"m_vecPlayerTeamData.{resource_idx:04d}.m_iTeamSlot",
        )
    )
)
_HERO_SNAPSHOT_FIELDS = FieldAccessPlan(
    (
        "m_nPlayerID",
        "m_iPlayerID",
        "m_iTeamNum",
        "m_nCurrentLevel",
        "m_iCurrentXP",
        "m_iHealth",
        "m_iMaxHealth",
        "m_flMana",
        "m_flMaxMana",
        "m_iLastHitCount",
        "m_iDenies",
        "m_lifeState",
    )
)

# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------


#: One OpenDota interval read for a player, from game time 0:
#: ``(tick, game_time_s, player_id, world_x, world_y, total_earned_xp, life_state)``.
#: Position, XP and life state are ``None`` when unreadable. OpenDota's
#: teamfights and ``life_state_dead`` read these.
IntervalSample = tuple[int, int, int, float | None, float | None, int | None, int | None]


def _finite_or_zero(value: float | None) -> float:
    return value if value and math.isfinite(value) else 0.0


def _pos(entity: Entity) -> tuple[float, float] | None:
    """Return world (x, y) from cell+vec encoding on the entity.

    Args:
        entity: The entity to read coordinates from.

    Returns:
        ``(x, y)`` world coordinates, or ``None`` if any field is missing or non-finite.
    """
    cell_x_field, cell_y_field, vec_x_field, vec_y_field = entity._resolve_fields(_POSITION_FIELDS)
    cell_x = entity._get_uint32_resolved(cell_x_field)
    cell_y = entity._get_uint32_resolved(cell_y_field)
    vec_x = entity._get_float32_resolved(vec_x_field)
    vec_y = entity._get_float32_resolved(vec_y_field)
    if (
        cell_x is None
        or cell_y is None
        or vec_x is None
        or vec_y is None
        or not (math.isfinite(vec_x) and math.isfinite(vec_y))
    ):
        return None
    return (cell_x * _CELL_SIZE + vec_x, cell_y * _CELL_SIZE + vec_y)


def _player_id_from_entity(entity: Entity | None, *, allow_owner: bool = False) -> int | None:
    """Resolve a hero/controller/owned-unit entity to a player slot (0-9).

    Reads ``m_nPlayerID`` then ``m_iPlayerID``, skipping the ``-1`` "none"
    value. When ``allow_owner`` is set, also falls back to
    ``m_iPlayerOwnerID`` — needed when the entity is an *owned unit* (e.g. a
    ward's owner unit) whose slot lives on the owning-player field.

    ``allow_owner`` must stay ``False`` for hero-name lookups: a hero-class
    illusion (Manta / Dark Seer wall / Shadow Demon disruption) shares the real
    hero's class and may carry only ``m_iPlayerOwnerID``; resolving it via the
    owner field would misattribute the real hero's stats/position to the
    illusion owner. Hero entities always carry ``m_nPlayerID``/``m_iPlayerID``,
    so they never need the owner fallback.

    Mirrors ``getPlayerSlotFromEntity`` in
    ``odota/parser src/main/java/opendota/Parse.java``, except that OpenDota
    halves the unsigned value and so reads ``-1`` as slot 0.

    Args:
        entity: The entity to read from, or ``None``.
        allow_owner: Include the ``m_iPlayerOwnerID`` fallback (owned-unit
            contexts only).

    Returns:
        Player slot 0-9, or ``None`` if unresolvable.
    """
    if entity is None:
        return None
    return _resolve_player_id(entity, 1 if allow_owner else 0)


@dataclass(slots=True)
class _PlayerIdCacheEntry:
    index: int
    serial: int
    cls: Any
    serializer: Any
    field_state: Any
    dependencies: tuple[tuple[int, Any], ...]
    player_id: int


def _snapshot_player_id(entity: Entity) -> int | None:
    return _resolve_player_id(entity, 2)


def _resolve_player_id(entity: Entity, mode: int) -> int | None:
    # Modes: direct, owner fallback, snapshot. Unlike general attribution,
    # snapshots reject a negative primary ID instead of trying the secondary.
    cache = entity._player_id_cache
    if cache is not None:
        entry = cache.get(mode)
        if entry is not None:
            if (
                entry.index == entity.index
                and entry.serial == entity.serial
                and entry.cls is entity.cls
                and entry.serializer is entity.cls.serializer
                and entry.field_state is entity._field_state
            ):
                # Read current storage: FieldState can grow or replace its list.
                state = entity._field_state._state
                for index, previous in entry.dependencies:
                    # Match FieldState._get_compact's extra-slot bound exactly.
                    raw = state[index] if len(state) >= index + 2 else None
                    if raw is not previous:
                        break
                else:
                    return entry.player_id
            del cache[mode]

    fields = entity._resolve_fields(_PLAYER_ID_FIELDS)
    field_count = 3 if mode == 1 else 2
    for field_index in range(field_count):
        val = entity._get_int32_resolved(fields[field_index])
        if val is None:
            continue
        if val < 0:
            if mode == 2:
                return None
            continue
        player_id = val
        if all(field.path is None or len(field.path) == 1 for field in fields[:field_count]):
            state = entity._field_state._state
            dependencies = tuple(
                (field.path[0], state[field.path[0]] if len(state) >= field.path[0] + 2 else None)
                for field in fields[: field_index + 1]
                if field.path is not None
            )
            entry = _PlayerIdCacheEntry(
                entity.index,
                entity.serial,
                entity.cls,
                entity.cls.serializer,
                entity._field_state,
                dependencies,
                player_id,
            )
            if cache is None:
                entity._player_id_cache = {mode: entry}
            else:
                cache[mode] = entry
        return player_id
    return None


@dataclass(frozen=True)
class PlayerResourceScan:
    """Logical-slot mappings derived from one ``CDOTA_PlayerResource`` scan.

    OpenDota scans PlayerResource for rows whose team is Radiant or Dire (a coach
    has team 1/14 and is skipped), then uses the scan order as the logical player
    slot ``0..9``. The resource-array index is not always the logical slot, so the
    indirection is kept explicit. ``resolved`` is ``True`` only when all 10 players
    were found, letting callers decide whether to adopt a partial early-game scan.

    Attributes:
        index_by_id: Logical slot ``0..9`` → ``m_vecPlayerData`` array index.
        team_by_id: Logical slot → team id (``TEAM_RADIANT``/``TEAM_DIRE``).
        team_slot_by_id: Logical slot → ``m_iTeamSlot`` (the ``m_vecDataTeam`` index).
        resolved: ``True`` iff all 10 player slots were resolved.
    """

    index_by_id: dict[int, int]
    team_by_id: dict[int, int]
    team_slot_by_id: dict[int, int]
    resolved: bool


def scan_player_resource(player_resource: Entity) -> PlayerResourceScan:
    """Scan ``CDOTA_PlayerResource`` for the logical player→resource mappings.

    Walks the first ``PLAYER_RESOURCE_SCAN_LIMIT`` rows, skipping any whose team is
    not Radiant/Dire or whose team slot is missing/negative (coaches, empty rows),
    and assigns the surviving rows logical slots ``0..9`` in scan order.

    Reference: odota/parser src/main/java/opendota/Parse.java (validIndices).

    Args:
        player_resource: The live ``CDOTA_PlayerResource`` entity.

    Returns:
        A :class:`PlayerResourceScan` with the three slot maps and a ``resolved``
        flag (``True`` once all 10 players are mapped).
    """
    index_by_id: dict[int, int] = {}
    team_by_id: dict[int, int] = {}
    team_slot_by_id: dict[int, int] = {}

    fields = player_resource._resolve_fields(_PLAYER_RESOURCE_FIELDS)
    for resource_idx in range(PLAYER_RESOURCE_SCAN_LIMIT):
        team = player_resource._get_int32_resolved(fields[resource_idx * 2])
        team_slot = player_resource._get_int32_resolved(fields[resource_idx * 2 + 1])
        if team not in (TEAM_RADIANT, TEAM_DIRE) or team_slot is None or team_slot < 0:
            continue
        player_id = len(index_by_id)
        if player_id >= 10:
            break
        index_by_id[player_id] = resource_idx
        team_by_id[player_id] = team
        team_slot_by_id[player_id] = team_slot

    return PlayerResourceScan(
        index_by_id=index_by_id,
        team_by_id=team_by_id,
        team_slot_by_id=team_slot_by_id,
        resolved=len(index_by_id) == 10,
    )


def team_data_prefix(team_slot: int) -> str:
    """Build the ``m_vecDataTeam`` entry prefix for a team slot.

    The ``CDOTA_DataRadiant``/``CDOTA_DataDire`` entities expose per-player data
    under ``m_vecDataTeam.{slot:04d}.*``. Callers that read several fields off the
    same slot keep this prefix and append field names; callers reading a single
    field can use :func:`team_data_field` instead.

    Args:
        team_slot: The ``m_iTeamSlot`` index into ``m_vecDataTeam``.

    Returns:
        The entry prefix, e.g. ``"m_vecDataTeam.0003"``.
    """
    return f"m_vecDataTeam.{team_slot:04d}"


def team_data_field(team_slot: int, field_name: str) -> str:
    """Build a ``m_vecDataTeam`` field path for a team slot.

    The ``CDOTA_DataRadiant``/``CDOTA_DataDire`` entities expose per-player
    counters (``m_iTotalEarnedGold``, ``m_iTotalEarnedXP``, ``m_iLastHitCount``,
    ``m_iDenyCount``, ``m_iNetWorth``) under ``m_vecDataTeam.{slot}``.

    Args:
        team_slot: The ``m_iTeamSlot`` index into ``m_vecDataTeam``.
        field_name: The counter field, e.g. ``"m_iTotalEarnedGold"``.

    Returns:
        The dotted field path, e.g. ``"m_vecDataTeam.0003.m_iTotalEarnedGold"``.
    """
    return f"{team_data_prefix(team_slot)}.{field_name}"


def _snapshot_hero(entity: Entity, tick: int) -> PlayerStateSnapshot | None:
    """Build a ``PlayerStateSnapshot`` from a hero entity.

    Args:
        entity: A ``CDOTA_Unit_Hero_*`` entity.
        tick: Current game tick.

    Returns:
        A snapshot, or ``None`` if the player ID could not be resolved.
    """
    player_id = _snapshot_player_id(entity)
    if player_id is None:
        return None
    return _build_hero_snapshot(entity, tick, player_id)


@lru_cache(maxsize=256)
def _fallback_npc_name(class_name: str) -> str:
    # Preserve the existing conversion; EntityNames can override it later.
    ending = class_name[len(_HERO_CLASS_PREFIX) :].replace("_", "")
    return "npc_dota_hero" + re.sub(r"([A-Z])", r"_\1", ending).lower()


def _build_hero_snapshot(entity: Entity, tick: int, player_id: int) -> PlayerStateSnapshot:
    fields = entity._resolve_fields(_HERO_SNAPSHOT_FIELDS)
    team = entity._get_int32_resolved(fields[2]) or 0
    level = entity._get_int32_resolved(fields[3]) or 0
    xp = entity._get_int32_resolved(fields[4]) or 0
    hp = entity._get_int32_resolved(fields[5]) or 0
    max_hp = entity._get_int32_resolved(fields[6]) or 0
    mana = _finite_or_zero(entity._get_float32_resolved(fields[7]))
    max_mana = _finite_or_zero(entity._get_float32_resolved(fields[8]))
    lh = entity._get_int32_resolved(fields[9]) or 0
    dn = entity._get_int32_resolved(fields[10]) or 0
    # m_lifeState: 0 = alive, 1 = dying, 2 = dead. OpenDota's life_state_dead
    # counts time spent in the non-alive states; we treat any non-zero value as
    # dead for the per-snapshot sample. Defaults to 0 (alive) when absent.
    life_state = entity._get_int32_resolved(fields[11]) or 0

    pos = _pos(entity)

    return PlayerStateSnapshot(
        tick=tick,
        player_id=player_id,
        npc_name=_fallback_npc_name(entity.get_class_name()),
        team=team,
        level=level,
        xp=xp,
        gold=0,  # current unspent gold — set by extractor from m_iReliableGold + m_iUnreliableGold
        total_earned_gold=0,  # cumulative — set by extractor from m_iTotalEarnedGold
        net_worth=0,
        lh=lh,
        dn=dn,
        hp=hp,
        max_hp=max_hp,
        mana=mana,
        max_mana=max_mana,
        life_state=life_state,
        x=pos[0] if pos else None,
        y=pos[1] if pos else None,
    )


# ---------------------------------------------------------------------------
# Data classes
# ---------------------------------------------------------------------------


@dataclass
class PlayerStateSnapshot:
    """A single per-player state sample taken at one tick.

    Attributes:
        tick: Game tick of this sample.
        game_time_s: OpenDota-style game-relative sample time in seconds, or
            ``None`` when the parser has not observed the game clock yet.
        player_id: Player slot (0-9).
        npc_name: Hero NPC name, e.g. ``"npc_dota_hero_axe"``.
        team: Team number (2=Radiant, 3=Dire).
        level: Hero level (1-30).
        xp: Current XP toward the next level (``m_iCurrentXP``); resets to 0 on
            each level-up. For cumulative XP use ``total_earned_xp``.
        gold: Current unspent gold from ``CDOTAPlayerController``, or 0 if not read.
        net_worth: Net worth from ``CDOTAPlayerController``, or 0 if not read.
        total_earned_gold: Cumulative gold earned (``m_iTotalEarnedGold``), or 0 if not read.
        total_earned_xp: Cumulative XP earned (``m_iTotalEarnedXP``), or 0 if not read.
        lh: Last-hit count.
        dn: Deny count.
        hp: Current hit points.
        max_hp: Maximum hit points.
        mana: Current mana.
        max_mana: Maximum mana.
        life_state: Hero life state (``m_lifeState``): 0 = alive, 1 = dying,
            2 = dead. Used to derive OpenDota's ``life_state_dead``.
        x: World x coordinate, or ``None`` if unavailable.
        y: World y coordinate, or ``None`` if unavailable.
        ability_levels: Ability name → level mapping for learned abilities.
        total_hero_damage: Cumulative hero-vs-hero damage dealt (from combat log).
        total_hero_healing: Cumulative healing dealt to allied heroes (from combat log).
        total_deaths: Cumulative death count (all causes, from combat log).
        total_stuns: Cumulative stun duration dealt in seconds (from combat log).
        items: Item names by slot index for occupied slots (0-5 main inventory,
            6-8 backpack, 9-14 stash, 15 TP, 16 neutral). Populated on dense samples, not
            minute snapshots; the last dense sample gives end-of-game inventory.
    """

    tick: int
    player_id: int
    npc_name: str
    team: int
    level: int
    xp: int
    gold: int
    net_worth: int
    lh: int
    dn: int
    hp: int
    max_hp: int
    mana: float
    max_mana: float
    x: float | None
    y: float | None
    total_earned_gold: int = 0
    total_earned_xp: int = 0
    game_time_s: int | None = None
    life_state: int = 0
    ability_levels: dict[str, int] = field(default_factory=dict)
    total_hero_damage: int = 0
    total_hero_healing: int = 0
    total_deaths: int = 0
    total_stuns: float = 0.0
    items: dict[int, str] = field(default_factory=dict)


@dataclass
class PlayerTimeSeries:
    """Time-series data for one player, aggregated from snapshots.

    Attributes:
        player_id: Player slot (0-9).
        ticks: Tick values for each sample.
        game_times_s: Game-relative seconds for each minute sample, using exact
            non-negative 60-second boundaries. Populated by
            ``PlayerExtractor.minute_time_series``; empty for the dense series.
        gold_t: Current unspent gold at each sample tick.
        total_earned_gold_t: Cumulative total earned gold at each sample tick.
        total_earned_xp_t: Cumulative total earned XP at each sample tick.
        net_worth_t: Net worth at each sample tick.
        lh_t: Last-hit count at each sample tick.
        dn_t: Deny count at each sample tick.
        xp_t: Cumulative XP at each sample tick.
        hp_t: Current hit points at each sample tick.
        max_hp_t: Maximum hit points at each sample tick.
        mana_t: Current mana at each sample tick.
        max_mana_t: Maximum mana at each sample tick.
        x_t: World x coordinate at each sample tick (``None`` if unavailable).
        y_t: World y coordinate at each sample tick (``None`` if unavailable).
        total_hero_damage_t: Cumulative hero-vs-hero damage dealt at each sample tick.
        total_hero_healing_t: Cumulative healing dealt to allied heroes at each sample tick.
        total_deaths_t: Cumulative death count at each sample tick.
        total_stuns_t: Cumulative stun duration dealt (seconds) at each sample tick.
    """

    player_id: int
    ticks: list[int] = field(default_factory=list)
    gold_t: list[int] = field(default_factory=list)
    total_earned_gold_t: list[int] = field(default_factory=list)
    total_earned_xp_t: list[int] = field(default_factory=list)
    net_worth_t: list[int] = field(default_factory=list)
    lh_t: list[int] = field(default_factory=list)
    dn_t: list[int] = field(default_factory=list)
    xp_t: list[int] = field(default_factory=list)
    hp_t: list[int] = field(default_factory=list)
    mana_t: list[float] = field(default_factory=list)
    x_t: list[float | None] = field(default_factory=list)
    y_t: list[float | None] = field(default_factory=list)
    total_hero_damage_t: list[int] = field(default_factory=list)
    total_hero_healing_t: list[int] = field(default_factory=list)
    total_deaths_t: list[int] = field(default_factory=list)
    total_stuns_t: list[float] = field(default_factory=list)
    # Append-only: this internal dataclass is also constructed in downstream
    # integrations, so keep new defaulted fields at the end.
    game_times_s: list[int] = field(default_factory=list)
    max_hp_t: list[int] = field(default_factory=list)
    max_mana_t: list[float] = field(default_factory=list)


class _PlayerSnapshotSeries:
    """Build public time series from dense and minute player snapshots."""

    __slots__ = ()

    snapshots: list[PlayerStateSnapshot]
    _minute_snaps: list[PlayerStateSnapshot]
    _game_start_tick: int | None

    def time_series(self, player_id: int) -> PlayerTimeSeries:
        """Aggregate snapshots for one player into time-series lists.

        Args:
            player_id: Player slot (0-9).

        Returns:
            A ``PlayerTimeSeries`` with parallel lists indexed by sample number.
        """
        ts = PlayerTimeSeries(player_id=player_id)
        for snap in self.snapshots:
            if snap.player_id != player_id:
                continue
            ts.ticks.append(snap.tick)
            ts.gold_t.append(snap.gold)
            ts.total_earned_gold_t.append(snap.total_earned_gold)
            ts.total_earned_xp_t.append(snap.total_earned_xp)
            ts.net_worth_t.append(snap.net_worth)
            ts.lh_t.append(snap.lh)
            ts.dn_t.append(snap.dn)
            ts.xp_t.append(snap.xp)
            ts.hp_t.append(snap.hp)
            ts.max_hp_t.append(snap.max_hp)
            ts.mana_t.append(snap.mana)
            ts.max_mana_t.append(snap.max_mana)
            ts.x_t.append(snap.x)
            ts.y_t.append(snap.y)
            ts.total_hero_damage_t.append(snap.total_hero_damage)
            ts.total_hero_healing_t.append(snap.total_hero_healing)
            ts.total_deaths_t.append(snap.total_deaths)
            ts.total_stuns_t.append(snap.total_stuns)
        return ts

    def minute_time_series(self, player_id: int) -> PlayerTimeSeries:
        """Aggregate per-minute snapshots for one player into time-series lists.

        Returns a ``PlayerTimeSeries`` sampled at each game-minute boundary
        (every 1800 ticks from game start). ``total_earned_gold_t`` /
        ``total_earned_xp_t`` match OpenDota's cumulative gold/XP semantics;
        ``gold_t`` remains current unspent gold. ``game_times_s`` is the
        authoritative parallel game-relative axis (``0, 60, 120, ...``).

        Only populated when ``minute_snapshots=True`` (the default) and the
        parser fires the game-start event.

        Args:
            player_id: Player slot (0-9).

        Returns:
            A ``PlayerTimeSeries`` with one entry per game minute.
        """
        # Deduplicate by game minute — keep the last snap per minute index.
        # Duplicates arise when on_game_end fires within the same minute as a
        # regular boundary sample, or when entity callbacks fire multiple times
        # at the same tick. Using a dict keyed by minute ensures one entry per
        # minute, with the latest (most accurate) value winning.
        seen: dict[int, PlayerStateSnapshot] = {}  # minute_index → snap
        for i, snap in enumerate(s for s in self._minute_snaps if s.player_id == player_id):
            if snap.game_time_s is not None and snap.game_time_s >= 0:
                minute = snap.game_time_s // 60
            elif self._game_start_tick is not None:
                minute = (snap.tick - self._game_start_tick) // 1800
            else:
                minute = i
            seen[minute] = snap

        ts = PlayerTimeSeries(player_id=player_id)
        for snap in (seen[k] for k in sorted(seen)):
            ts.ticks.append(snap.tick)
            # ``seen`` is keyed by the authoritative game-minute index. Preserve
            # that axis explicitly instead of asking consumers to reconstruct it
            # from absolute replay ticks (whose origin differs across replays).
            if snap.game_time_s is not None and snap.game_time_s >= 0:
                ts.game_times_s.append((snap.game_time_s // 60) * 60)
            elif self._game_start_tick is not None:
                ts.game_times_s.append(max(0, (snap.tick - self._game_start_tick) // 1800) * 60)
            else:
                ts.game_times_s.append(len(ts.game_times_s) * 60)
            ts.gold_t.append(snap.gold)
            ts.total_earned_gold_t.append(snap.total_earned_gold)
            ts.total_earned_xp_t.append(snap.total_earned_xp)
            ts.net_worth_t.append(snap.net_worth)
            ts.lh_t.append(snap.lh)
            ts.dn_t.append(snap.dn)
            ts.xp_t.append(snap.xp)
            ts.hp_t.append(snap.hp)
            ts.max_hp_t.append(snap.max_hp)
            ts.mana_t.append(snap.mana)
            ts.max_mana_t.append(snap.max_mana)
            ts.x_t.append(snap.x)
            ts.y_t.append(snap.y)
            ts.total_hero_damage_t.append(snap.total_hero_damage)
            ts.total_hero_healing_t.append(snap.total_hero_healing)
            ts.total_deaths_t.append(snap.total_deaths)
            ts.total_stuns_t.append(snap.total_stuns)
        return ts


def _hero_npc_name(hero: Entity, entity_names: StringTable | None) -> str | None:
    """Return a hero entity's NPC name from the ``EntityNames`` string table.

    Class names are ambiguous for compound heroes: ``CDOTA_Unit_Hero_QueenOfPain``
    is ``npc_dota_hero_queenofpain``, not ``npc_dota_hero_queen_of_pain``.
    Current replays use ``m_nameStringTableIndex``; older ones
    ``m_nameStringableIndex``. Reference: odota/parser Parse.java
    ``getAbilityEntityStringTableIndex`` (same order).

    Args:
        hero: The hero entity.
        entity_names: The ``EntityNames`` string table, if loaded.

    Returns:
        The NPC name, or ``None`` when it cannot be resolved.
    """
    if entity_names is None:
        return None
    name_fields = hero._resolve_fields(_ENTITY_NAME_FIELDS)
    name_idx = hero._get_int32_resolved(name_fields[0])
    if name_idx is None:
        name_idx = hero._get_int32_resolved(name_fields[1])
    if name_idx is None or name_idx < 0:
        return None
    item = entity_names.items.get(name_idx)
    return item[0] if item is not None else None
