"""Point-in-time world-state query models and configuration.

Reference: gem-original (`crates/gem-core/src/world/`).
"""

from __future__ import annotations

import math
from dataclasses import dataclass
from typing import TYPE_CHECKING, Any, Literal

from gem.catalog import hero_npc_name
from gem.results._native_collectors import _VISIBILITY_STATES
from gem.results.projectiles import ProjectileState, _materialize_projectiles

if TYPE_CHECKING:
    from collections.abc import Iterable

    from gem.results.models import VisibilityState

#: Every world-state layer currently supported by :class:`StateConfig`.
VALID_STATE_LAYERS: frozenset[str] = frozenset(
    {"heroes", "wards", "runes", "couriers", "buildings", "units", "creeps", "projectiles"}
)

#: Default layer set enabled when passing ``state=True`` to :func:`gem.parse`.
DEFAULT_STATE_LAYERS: frozenset[str] = VALID_STATE_LAYERS - {"creeps", "projectiles"}


@dataclass(frozen=True, slots=True)
class StateConfig:
    """Configuration for opt-in point-in-time world-state reconstruction.

    Pass ``state=True`` or a :class:`StateConfig` to :func:`gem.parse` or :func:`gem.parse_many`
    to enable :meth:`~gem.ParsedMatch.at`.

    Attributes:
        layers: Non-empty set of world-state layers to index. Valid names are
            ``"heroes"``, ``"wards"``, ``"runes"``, ``"couriers"``, ``"buildings"``, ``"units"``,
            ``"creeps"`` and ``"projectiles"``. The last two require explicit selection.
        estimate_tracking: Enable approximate fixed-target flights separately from
            observed launches. Requires the projectiles layer. Defaults to False.
        capture_vitals: Retain explicit, visible enemy HP and mana writes for team
            queries. Requires heroes. Defaults to False.
        movement_hz: Optional integer from 5 through 30. Sample living heroes
            and couriers in the selected layers at packet end. Defaults to None.
            The recording limits the effective rate. Try 15 for current replays.
    """

    layers: frozenset[str] = DEFAULT_STATE_LAYERS
    movement_hz: int | None = None
    estimate_tracking: bool = False
    capture_vitals: bool = False

    def __post_init__(self) -> None:
        normalized = frozenset(self.layers)
        object.__setattr__(self, "layers", normalized)
        if not normalized:
            raise ValueError("StateConfig.layers cannot be empty")
        unknown = sorted(normalized - VALID_STATE_LAYERS)
        if unknown:
            valid = ", ".join(sorted(VALID_STATE_LAYERS))
            raise ValueError(f"Unknown state layer(s): {', '.join(unknown)}; expected: {valid}")

        if type(self.capture_vitals) is not bool:
            raise TypeError("capture_vitals must be a bool")
        if self.capture_vitals and "heroes" not in normalized:
            raise ValueError("capture_vitals requires heroes")

        if not isinstance(self.estimate_tracking, bool):
            raise TypeError("estimate_tracking must be a bool")
        if self.estimate_tracking and "projectiles" not in normalized:
            raise ValueError("estimate_tracking requires projectiles")

        if self.movement_hz is not None:
            if type(self.movement_hz) is not int or not 5 <= self.movement_hz <= 30:
                raise ValueError("movement_hz must be an integer from 5 to 30")
            if normalized.isdisjoint({"heroes", "couriers"}):
                raise ValueError("movement_hz requires the heroes or couriers layer")

    @classmethod
    def default(cls) -> StateConfig:
        """Return the six default layers without creeps, projectiles or movement sampling."""
        return cls()

    @classmethod
    def from_layers(
        cls,
        *layers: str,
        movement_hz: int | None = None,
        estimate_tracking: bool = False,
        capture_vitals: bool = False,
    ) -> StateConfig:
        """Build a :class:`StateConfig` from explicit layer names.

        Args:
            *layers: One or more layer names from :data:`VALID_STATE_LAYERS`.
            movement_hz: Optional movement rate for heroes or couriers.
            capture_vitals: Retain visible enemy vitals with the heroes layer.
            estimate_tracking: Include tracking estimates with the projectiles layer.

        Returns:
            A validated :class:`StateConfig`.

        Raises:
            ValueError: If no layers are given or any layer name is unknown.
        """
        return cls(
            layers=frozenset(layers),
            movement_hz=movement_hz,
            estimate_tracking=estimate_tracking,
            capture_vitals=capture_vitals,
        )


@dataclass(frozen=True, slots=True)
class InventoryItem:
    """An occupied hero slot at a replay packet boundary.

    Attributes:
        slot: Raw slot index, shared with ``ParsedPlayer.final_items``.
        handle: Replay entity handle including its serial. Identifies an item across moves.
        name: EntityNames key such as ``"item_blink"``, or ``None`` if unresolved.
        charges: Raw primary charge count, or ``None`` if unavailable. Zero is observed.
        secondary_charges: Independent secondary count (e.g. ward dispensers), or
            ``None`` if unavailable.
    """

    slot: int
    handle: int
    name: str | None
    charges: int | None
    secondary_charges: int | None

    @property
    def location(self) -> Literal["main", "backpack", "stash", "tp", "neutral"]:
        """Return the inventory area for this slot."""
        if 0 <= self.slot <= 5:
            return "main"
        if 6 <= self.slot <= 8:
            return "backpack"
        if 9 <= self.slot <= 14:
            return "stash"
        if self.slot == 15:
            return "tp"
        if self.slot == 16:
            return "neutral"
        raise ValueError(f"Unknown hero inventory slot {self.slot}")


@dataclass(frozen=True, slots=True)
class HeroInventory:
    """Last observed inventory change at or before the query tick.

    Slots 0–5 are main inventory, 6–8 backpack, 9–14 stash, 15 TP and 16 neutral.
    A slot absent from both ``items`` and ``unknown_slots`` was observed empty.

    Attributes:
        observed_tick: Packet tick when this inventory first took its current values.
            Multiple packets at one tick resolve to the final packet.
        age_ticks: Ticks since that change, independent of the hero sample age.
        items: Occupied slots in slot order, including unresolved handles.
        unknown_slots: Slots whose handles were unavailable in the replay.
    """

    observed_tick: int
    age_ticks: int
    items: tuple[InventoryItem, ...]
    unknown_slots: tuple[int, ...]


@dataclass(frozen=True, slots=True)
class Cooldown:
    """Last packet observation of a learned ability or occupied item slot.

    Attributes:
        kind: Slot namespace, either ``"ability"`` or ``"item"``.
        slot: Raw ability slot (0–31) or inventory slot (0–16).
        handle: Entity handle including the serial, also used by `InventoryItem`.
        name: EntityNames key or ``None`` if unresolved.
        remaining_s: Observed ``m_fCooldown`` in seconds. No time is subtracted
            between observations. Zero does not imply the hero can cast or use it.
        length_s: Independently observed, quantized ``m_flCooldownLength`` in seconds.
            Either field can be ``None`` when missing or invalid.
        observed_tick: Last packet tick when this slot's identity or either
            cooldown value changed. Independent of hero samples and charges.
        age_ticks: Replay ticks since that change, including pauses.
    """

    kind: Literal["ability", "item"]
    slot: int
    handle: int
    name: str | None
    remaining_s: float | None
    length_s: float | None
    observed_tick: int
    age_ticks: int


@dataclass(frozen=True, slots=True)
class Movement:
    """Latest selected packet-end XY for one active, living entity.

    Sampling uses replay ticks, including pauses. It never interpolates.
    A sample can repeat unchanged coordinates. The first valid position
    after a gap, new binding or respawn starts a fresh history.

    Attributes:
        handle: Full entity handle including the serial.
        position: World (x, y) at the selected packet.
        sample_tick: Actual packet tick selected at or before the query.
        sample_age_ticks: Query tick minus sample_tick.
        position_tick: Latest observed XY change or new binding as of that sample.
    """

    handle: int
    position: tuple[float, float]
    sample_tick: int
    sample_age_ticks: int
    position_tick: int


@dataclass(frozen=True, slots=True)
class HeroFacing:
    """Last packet observation of hero yaw.

    Attributes:
        yaw_degrees: World yaw in [0, 360), measured from +X towards +Y.
        observed_tick: Tick of the last change to yaw or hero binding.
        age_ticks: Replay ticks since that change, including pauses.
    """

    yaw_degrees: float
    observed_tick: int
    age_ticks: int


@dataclass(frozen=True, slots=True)
class HeroTimer:
    """Observed hero timer and its derived countdown at the query tick.

    Attributes:
        deadline_s: Raw engine seconds, including initial zero and the respawn
            reset value -1. An old deadline can persist after a buyback.
        remaining_s: Pause-aware seconds left, clamped at zero. An observed
            living hero has zero respawn time. Unknown inputs give None.
            Zero alone establishes neither revival nor buyback eligibility.
        observed_tick: Last change to the deadline, source binding or, for
            respawn, packet-level alive status.
        age_ticks: Replay ticks since that change, including pauses.
    """

    deadline_s: float
    remaining_s: float | None
    observed_tick: int
    age_ticks: int


@dataclass(frozen=True, slots=True)
class ActiveModifier:
    """One instance reported on a canonical hero by the ActiveModifiers table.

    Attributes:
        name: ModifierNames key, or None if unresolved.
        parent_handle: Full hero handle, including the entity serial.
        index: Modifier index on the parent, distinct from the string-table row.
        serial_num: Instance serial. Use with parent_handle and index.
        first_observed_tick: First live observation of this instance.
        observed_tick: Latest payload at or before the query, including repeats.
        stack_count: Reported stacks. Zero is explicit and None means omitted.
        caster_handle: Full caster handle, if supplied.
        caster_player_id: Player slot if the caster was a canonical hero at observation.
        ability_handle: Full ability or item handle, if supplied.
        ability_name: EntityNames key resolved at observation, if available.
        ability_level: Reported ability level, if supplied.
        creation_time_s: Raw engine game time in seconds. Can change on refresh.
        duration_s: Reported duration in seconds. Does not determine removal.
        aura_owner_handle: Full aura owner handle, if supplied.
        aura_within_range: Reported in-range flag, if supplied.
    """

    name: str | None
    parent_handle: int
    index: int
    serial_num: int
    first_observed_tick: int
    observed_tick: int
    stack_count: int | None
    caster_handle: int | None
    caster_player_id: int | None
    ability_handle: int | None
    ability_name: str | None
    ability_level: int | None
    creation_time_s: float | None
    duration_s: float | None
    aura_owner_handle: int | None
    aura_within_range: bool | None


@dataclass(frozen=True, slots=True)
class Teleport:
    """One observed ``modifier_teleporting`` on a canonical hero.

    Coordinates use the same world frame as ``HeroState.position``. A channel
    may end early or land elsewhere, especially when targeting a moving unit.
    Membership follows the live modifier row even if the item disappears first.

    Attributes:
        parent_handle: Full hero handle, including the entity serial.
        index: Modifier index on the hero.
        serial_num: Instance serial. Use with parent_handle and index.
        first_observed_tick: First live observation of this instance.
        observed_tick: Latest modifier payload through the query tick.
        ability_handle: Full source handle, if reported.
        ability_name: Source resolved at observation. Travel boots also use item_tpscroll.
        creation_time_s: Reported start in engine game seconds, if available.
        channel_time_s: Positive reported channel length in seconds, if available.
        reported_start: Reported world (x, y) at cast, if available.
        planned_destination: Reported world (x, y) for the channel, if available.
        target_handle: Full unit handle from a matching live Travel marker, if unique.
        elapsed_s: Pause-aware seconds since creation, or None without a usable clock or start.
        remaining_s: Nominal seconds left if uninterrupted, or None without timing evidence.
    """

    parent_handle: int
    index: int
    serial_num: int
    first_observed_tick: int
    observed_tick: int
    ability_handle: int | None
    ability_name: str | None
    creation_time_s: float | None
    channel_time_s: float | None
    reported_start: tuple[float, float] | None
    planned_destination: tuple[float, float] | None
    target_handle: int | None
    elapsed_s: float | None
    remaining_s: float | None


@dataclass(frozen=True, slots=True)
class HeroState:
    """Causal snapshot of one canonical player hero at a queried tick.

    Attributes:
        player_id: Player slot ``0``-``9``.
        hero_name: Hero NPC name (e.g. ``"npc_dota_hero_axe"``).
        team: Team number (``2`` Radiant, ``3`` Dire, ``0`` unknown).
        level: Hero level at ``sample_tick``.
        xp: Hero XP at ``sample_tick``.
        gold: Spendable gold at ``sample_tick``.
        net_worth: Net worth at ``sample_tick``.
        total_earned_gold: Cumulative earned gold at ``sample_tick``.
        total_earned_xp: Cumulative earned XP at ``sample_tick``.
        last_hits: Last-hit count at ``sample_tick``.
        denies: Deny count at ``sample_tick``.
        hp: Current health at ``sample_tick``.
        max_hp: Maximum health at ``sample_tick``.
        mana: Current mana at ``sample_tick``.
        max_mana: Maximum mana at ``sample_tick``.
        position: World ``(x, y)`` coordinates, or ``None`` when unavailable.
        life_state: Raw engine ``m_lifeState`` (``0`` alive, ``1`` dying, ``2`` dead).
        alive: ``True`` when ``life_state == 0``.
        radiant_visibility: Replay-confirmed visibility to Radiant at the query tick.
        dire_visibility: Replay-confirmed visibility to Dire at the query tick.
        ability_levels: Learned ability levels as of the query tick.
        inventory: Packet-level inventory, or ``None`` without a usable observation
            for this hero. Independent of purchase events and dense samples.
        cooldowns: Packet observations for abilities with positive level and
            occupied hero item slots. Absence of an entry gives no cooldown evidence.
        active_modifiers: Observed instances at the query tick, including passives and
            duplicates. None means unknown and an empty tuple means observed empty.
        teleport: Observed TP plan, or None when absent, ambiguous or unknown.
            Check active_modifiers to distinguish missing observations.
        movement: Independent packet-end position if enabled and available.
            Uses packet-level life state, which can differ from ``alive``.
        facing: Observed yaw, or None without a canonical rotation.
        respawn: Respawn timer using packet-level life state, or None if absent.
        buyback_cooldown: Timer from the player's team row, or None if unresolved.
        sample_tick: Replay tick of the underlying hero sample (``<= state.tick``).
        sample_age_ticks: Elapsed replay ticks since ``sample_tick``.
    """

    player_id: int
    hero_name: str
    team: int
    level: int
    xp: int
    gold: int
    net_worth: int
    total_earned_gold: int
    total_earned_xp: int
    last_hits: int
    denies: int
    hp: int
    max_hp: int
    mana: float
    max_mana: float
    position: tuple[float, float] | None
    life_state: int
    alive: bool
    radiant_visibility: VisibilityState
    dire_visibility: VisibilityState
    ability_levels: dict[str, int]
    sample_tick: int
    sample_age_ticks: int
    inventory: HeroInventory | None = None
    cooldowns: tuple[Cooldown, ...] = ()
    facing: HeroFacing | None = None
    respawn: HeroTimer | None = None
    buyback_cooldown: HeroTimer | None = None
    active_modifiers: tuple[ActiveModifier, ...] | None = None
    teleport: Teleport | None = None
    movement: Movement | None = None


@dataclass(frozen=True, slots=True)
class WardState:
    """Causal snapshot of one active ward at a queried tick.

    ``placer`` is the hero name resolved from the owner at placement, or
    ``""`` when unresolved. The player slot can still be known. Later name
    backfills appear only in the retrospective ``ParsedMatch.wards`` records.

    Ward lifetimes are half-open ``[placed_tick, end_tick)``, where ``end_tick``
    is the earlier of ``killed_tick`` and ``expires_tick``. Future kill or expiry
    ticks are deliberately omitted to preserve strict causality; see
    ``ParsedMatch.wards`` for complete retrospective ward lifecycles.
    """

    placed_tick: int
    ward_type: str
    team: int
    player_id: int
    placer: str
    position: tuple[float, float] | None
    age_ticks: int


@dataclass(frozen=True, slots=True)
class RuneState:
    """Snapshot of one active map rune at a queried tick (half-open lifetime)."""

    spawn_tick: int
    rune_type: int
    position: tuple[float, float] | None
    age_ticks: int


@dataclass(frozen=True, slots=True)
class CourierItem:
    """One occupied raw courier slot, without hero inventory area labels.

    Attributes:
        slot: Zero-based index in the courier's item vector.
        handle: Full item handle, including the serial, preserved across transfers.
        name: EntityNames key when resolved.
        charges: Observed primary charges, including zero, or ``None`` if unknown.
        secondary_charges: Independent secondary charges, or ``None`` if unknown.
    """

    slot: int
    handle: int
    name: str | None
    charges: int | None
    secondary_charges: int | None


@dataclass(frozen=True, slots=True)
class CourierInventory:
    """Packet-end contents of raw courier slots 0–24 on patches 7.41 and 7.42.

    Attributes:
        observed_tick: Tick when the contents or item details last changed.
        age_ticks: Ticks since that observation.
        items: Occupied slots in order, including unresolved handles.
        unknown_slots: Unobserved slots. Slots absent from both tuples were empty.
    """

    observed_tick: int
    age_ticks: int
    items: tuple[CourierItem, ...]
    unknown_slots: tuple[int, ...]


@dataclass(frozen=True, slots=True)
class CourierState:
    """One courier entity as of the query tick.

    Team, courier action state, flight and position are sampled. Owner, health
    and life state share a packet-level observation. Inventory has its own age.

    Attributes:
        handle: Full courier handle, including the serial.
        owner_player_id: Direct nonnegative ``m_nPlayerOwnerID``, when available.
        hp: Current observed health, including zero.
        max_hp: Observed maximum health.
        life_state: Raw ``m_lifeState``, distinct from the sampled action ``state``.
        status_tick: Last packet tick when owner, HP, max HP or life state changed.
        status_age_ticks: Ticks since that observation.
        movement: Independent packet-end position if enabled and available.
        inventory: Carried items, or ``None`` if no slots could be read.
    """

    team: int
    state: int
    flying: bool
    position: tuple[float, float] | None
    sample_tick: int
    sample_age_ticks: int
    handle: int | None = None
    owner_player_id: int | None = None
    hp: int | None = None
    max_hp: int | None = None
    life_state: int | None = None
    status_tick: int | None = None
    status_age_ticks: int | None = None
    inventory: CourierInventory | None = None
    movement: Movement | None = None

    @property
    def alive(self) -> bool | None:
        """Derive aliveness from life state alone, preserving unknown readings."""
        return None if self.life_state is None else self.life_state == 0


@dataclass(frozen=True, slots=True)
class CreepState:
    """One living lane or siege creep observed at the query tick.

    Pair ``handle`` with ``life_start_tick`` within a match. A converted creep
    can also appear in ``GameState.units`` under that same key.

    Attributes:
        handle: Full entity handle including the serial.
        class_name: Network lane or siege creep class.
        first_seen_tick: First observation, often while waiting to spawn.
        life_start_tick: First observed living tick. Visibility also requires confirmed spawn.
        kind: Observed role, or None if the replay evidence is incomplete.
        unit_name: UnitNames label when available, absent on 7.41.
        upgrade_tier: Tier from a recognized label. Mega includes special waves.
        spawn_team: First observed team of this life.
        team: Current team, including changes during conversion.
        hp: Current observed health.
        max_hp: Current observed maximum health.
        status_tick: Latest change to health or identity in this visible interval.
        position: Last observed world XY, unavailable while attached to a parent.
        position_tick: Tick of the latest XY change in this interval when known.
        parent_handle: Scene node parent, separate from the owner.
        owner_handle: Direct network owner, when present.
        owner_player_id: Player resolved from a live controller or canonical hero.
        control_mask: Raw player control bits, including zero.
        dominated: A live domination marker was observed.
        infested: A live Life Stealer creep control marker was observed.
    """

    handle: int
    class_name: str
    first_seen_tick: int
    life_start_tick: int
    kind: Literal["melee", "ranged", "flagbearer", "siege"] | None
    unit_name: str | None
    upgrade_tier: Literal["base", "upgraded", "mega"] | None
    spawn_team: int
    team: int
    hp: int | None
    max_hp: int | None
    status_tick: int
    position: tuple[float, float] | None
    position_tick: int | None
    parent_handle: int | None
    owner_handle: int | None
    owner_player_id: int | None
    control_mask: int | None
    dominated: bool
    infested: bool


@dataclass(frozen=True, slots=True)
class UnitState:
    """One supported unit observed alive at the query tick.

    Attributes:
        handle: Full entity handle including its serial. A handle can be reused
            for another life. Pair it with ``life_start_tick`` within a match.
        class_name: Network class, also available when no unit name is sent.
        kind: Summon, illusion, clone, projection, Tempest Double, split unit or converted creep.
            A dominated summon retains its original kind.
        unit_name: Replay UnitNames label when available (absent on 7.41).
        first_seen_tick: First observation of the entity, possibly before conversion.
        life_start_tick: First observed living tick of this life, not a predicted spawn.
        summoned_flag: Raw summoned flag when present.
        clone_flag: Raw clone flag when present.
        illusion_flag: Raw illusion flag, often absent even on confirmed illusions.
        team: Current team, 2 for Radiant or 3 for Dire.
        owner_handle: Direct network owner, which may be a controller or hero.
        owner_player_id: Player resolved from the current owner, if unambiguous.
        owner_npc_handle: Optional separate NPC owner field.
        player_owner_id: Raw player owner field. Can survive a transfer unchanged.
        player_id: Raw hero player field. A reused copy can retain a previous ID.
        control_mask: Player control bits, including zero and shared control.
        dominated: Whether a live dominated marker was observed.
        infested: Whether a live Life Stealer creep control marker was observed.
        replicated_hero_handle: Reported model source, independent of ownership.
        illusion_label: Nonempty label on the current illusion modifier, if sent.
        illusion_caster_handle: Raw modifier caster, which may itself be a copy.
        hp: Observed health, without clamping to maximum health.
        max_hp: Observed maximum health.
        status_tick: Latest change to the unit's non-position fields.
        position: Latest observed world coordinates in this visible interval.
        position_tick: Tick of the latest position change, when available.
    """

    handle: int
    class_name: str
    kind: Literal[
        "summon", "illusion", "clone", "projection", "tempest_double", "split", "converted"
    ]
    unit_name: str | None
    first_seen_tick: int
    life_start_tick: int
    summoned_flag: bool | None
    clone_flag: bool | None
    illusion_flag: bool | None
    team: int
    owner_handle: int | None
    owner_player_id: int | None
    owner_npc_handle: int | None
    player_owner_id: int | None
    player_id: int | None
    control_mask: int | None
    dominated: bool
    infested: bool
    replicated_hero_handle: int | None
    illusion_label: str | None
    illusion_caster_handle: int | None
    hp: int | None
    max_hp: int | None
    status_tick: int
    position: tuple[float, float] | None
    position_tick: int | None


@dataclass(frozen=True, slots=True)
class BuildingState:
    """One observed map building, including its terminal state after destruction.

    Attributes:
        handle: Full entity handle including the serial.
        name: Exact map name from EntityNames, or ``None`` while unresolved.
        kind: Building class, independent of team and location.
        lane: Lane suffix for T1–T3 towers and barracks, when known.
        tier: Observed tower level from 1 to 4, otherwise ``None``.
        tier4_side: Map suffix identifying one of the two towers beside an Ancient.
        barracks_type: Melee or ranged for recognized barracks names.
        team: Current team number, which can change on outposts.
        health: Latest observed HP, including zero. Missing readings are ``None``.
        max_health: Observed maximum HP, when available.
        life_state: Raw life state (0 alive, 1 dying, 2 dead). An Ancient can
            still report 0 on its destruction tick.
        position: Observed XY in the same world units as hero positions.
        first_observed_tick: First packet observation of this building.
        observed_tick: Most recent change to the building's reported fields.
        age_ticks: Query tick minus ``observed_tick``.
        destroyed: True once zero HP was observed, False with positive HP,
            or ``None`` when health is unknown and no zero has been observed.
        destroyed_tick: First observed zero HP through the query, otherwise ``None``.
        glyph_active: Whether a live glyph modifier covers this building.
            Unknown until live modifier coverage, false after destruction.
        glyph_applied_tick: First observation of the current glyph, if active.
        backdoor_ability: Observed ``backdoor_protection`` or
            ``backdoor_protection_in_base`` ability, independent of its effect.
            For destroyed buildings, this is the observation at zero HP.
        backdoor_active: Whether the building has the active backdoor modifier.
            Unknown without live modifier coverage, false after destruction.
        backdoor_applied_tick: First observation of the current backdoor effect.
        protection_observed_tick: Latest change to protection or ability evidence,
            independent of the building's ordinary ``observed_tick``.
    """

    handle: int
    name: str | None
    kind: Literal["tower", "barracks", "ancient", "fountain", "outpost"]
    lane: Literal["top", "mid", "bot"] | None
    tier: int | None
    tier4_side: Literal["top", "bot"] | None
    barracks_type: Literal["melee", "ranged"] | None
    team: int | None
    health: int | None
    max_health: int | None
    life_state: int | None
    position: tuple[float, float] | None
    first_observed_tick: int
    observed_tick: int
    age_ticks: int
    destroyed: bool | None
    destroyed_tick: int | None
    glyph_active: bool | None = None
    glyph_applied_tick: int | None = None
    backdoor_ability: str | None = None
    backdoor_active: bool | None = None
    backdoor_applied_tick: int | None = None
    protection_observed_tick: int | None = None


@dataclass(frozen=True, slots=True)
class GlyphState:
    """Team glyph observations from chat events and GameRules.

    Deadlines use absolute engine seconds. A positive cooldown can coexist
    with a remaining charge. Read each building's ``glyph_active`` for its effect.

    Attributes:
        team: Radiant (2) or Dire (3).
        last_use_tick: Most recent observed team use at or before the query.
        charges: Available charges when reported. Absent on 7.41.
        cooldown_end_s: Reported cooldown or next recharge deadline, including
            zero when the replay sends zero.
        active_end_s: Last reported glyph end deadline, which can remain
            populated after expiry. Absent on 7.41.
        observed_tick: Latest change to these team observations.
    """

    team: int
    last_use_tick: int | None
    charges: int | None
    cooldown_end_s: float | None
    active_end_s: float | None
    observed_tick: int


@dataclass(frozen=True, slots=True)
class GameState:
    """Immutable point-in-time match snapshot returned by :meth:`gem.ParsedMatch.at`.

    All observations are strictly causal (recorded at or before ``tick``).

    Attributes:
        tick: Queried replay tick.
        game_time_s: Pause-aware game time in seconds relative to the horn, or
            ``None`` when the horn was not observed.
        game_time_str: Formatted signed ``MM:SS`` clock reading (``"--:--"`` if
            unavailable).
        layers: Layers enabled in the backing state index.
        heroes: Active hero snapshots in player-slot order.
        wards: Active observer and sentry wards.
        runes: Active runes currently on the map.
        couriers: Courier entities present at ``tick``.
        buildings: Observed map buildings in first-seen order, including destroyed
            buildings. Empty before observation or when the layer is disabled.
        units: Supported living summons, copies and converted units in first-tracked
            order. Empty with the units layer disabled.
        creeps: Living lane and siege creeps in interval start order. Empty unless
            explicitly selected, and beyond the end of the recording.
        projectiles: Exact-tick events, active linear flights and separately requested
            tracking estimates. None when the layer is disabled.
        glyphs: Observed team glyph records in team order with the buildings layer.
    """

    tick: int
    game_time_s: float | None
    game_time_str: str
    layers: frozenset[str]
    heroes: tuple[HeroState, ...]
    wards: tuple[WardState, ...]
    runes: tuple[RuneState, ...]
    couriers: tuple[CourierState, ...]
    buildings: tuple[BuildingState, ...] = ()
    glyphs: tuple[GlyphState, ...] = ()
    units: tuple[UnitState, ...] = ()
    creeps: tuple[CreepState, ...] = ()
    projectiles: ProjectileState | None = None

    def glyph(self, team: int) -> GlyphState | None:
        """Look up the latest glyph evidence for a team.

        Args:
            team: Radiant (2) or Dire (3).

        Returns:
            The team's glyph record, or ``None`` without an observation.
        """
        return next((g for g in self.glyphs if g.team == team), None)

    def building(self, name: str) -> BuildingState | None:
        """Look up a building by its exact map entity name.

        Args:
            name: Map name such as ``"dota_goodguys_tower1_mid"``.

        Returns:
            The unique matching building, or ``None`` if absent or ambiguous.
        """
        matches = [b for b in self.buildings if b.name == name]
        return matches[0] if len(matches) == 1 else None

    def hero(self, hero: str) -> HeroState | None:
        """Look up a hero snapshot by display name, NPC name, or bare suffix.

        Args:
            hero: Display name (``"Axe"``, ``"Anti-Mage"``), full NPC name
                (``"npc_dota_hero_axe"``), or bare suffix (``"axe"``).

        Returns:
            Matching :class:`HeroState`, or ``None`` if absent.
        """
        npc = (
            hero
            if hero.startswith("npc_dota_hero_")
            else (hero_npc_name(hero) or f"npc_dota_hero_{hero.lower()}")
        )
        return next((h for h in self.heroes if h.hero_name == npc), None)

    def player(self, player_id: int) -> HeroState | None:
        """Look up a hero snapshot by player slot (``0``-``9``).

        Args:
            player_id: Player slot index.

        Returns:
            Matching :class:`HeroState`, or ``None`` if absent.
        """
        return next((h for h in self.heroes if h.player_id == player_id), None)


def resolve_state_layers(state: bool | StateConfig) -> list[str] | None:
    """Convert ``parse(..., state=...)`` into validated Rust layer names or ``None``."""
    if isinstance(state, bool):
        return sorted(DEFAULT_STATE_LAYERS) if state else None
    if isinstance(state, StateConfig):
        return sorted(state.layers)
    raise TypeError(f"state must be bool or StateConfig, got {type(state).__name__}")


def _materialize_inventory(raw: Any, tick: int) -> HeroInventory | None:
    if raw is None:
        return None
    observed_tick, items, unknown_slots = raw
    return HeroInventory(
        observed_tick=observed_tick,
        age_ticks=tick - observed_tick,
        items=tuple(InventoryItem(*item) for item in items),
        unknown_slots=tuple(unknown_slots),
    )


def _materialize_movement(
    raw: tuple[int, tuple[float, float], int, int] | None, tick: int
) -> Movement | None:
    if raw is None:
        return None
    handle, position, sample, changed = raw
    return Movement(handle, position, sample, tick - sample, changed)


def _materialize_courier(raw: Any, tick: int) -> CourierState:
    team, state, flying, position, sample_tick, sample_age, handle, status, cargo, movement = raw
    observed, owner, hp, max_hp, life = status or (None,) * 5
    inventory = None
    if cargo is not None:
        changed, items, unknown = cargo
        inventory = CourierInventory(
            changed, tick - changed, tuple(CourierItem(*item) for item in items), tuple(unknown)
        )
    return CourierState(
        team=team,
        state=state,
        flying=flying,
        position=position,
        sample_tick=sample_tick,
        sample_age_ticks=sample_age,
        handle=handle,
        owner_player_id=owner,
        hp=hp,
        max_hp=max_hp,
        life_state=life,
        status_tick=observed,
        status_age_ticks=None if observed is None else tick - observed,
        inventory=inventory,
        movement=_materialize_movement(movement, tick),
    )


def _materialize_timer(raw: tuple[float, float | None, int] | None, tick: int) -> HeroTimer | None:
    if raw is None:
        return None
    deadline, remaining, observed = raw
    return HeroTimer(deadline, remaining, observed, tick - observed)


def _materialize_modifiers(
    rows: list[tuple[Any, ...]] | None,
) -> tuple[ActiveModifier, ...] | None:
    return None if rows is None else tuple(ActiveModifier(*row) for row in rows)


def _materialize_game_state(raw: tuple[Any, ...]) -> GameState:
    (
        tick,
        game_time_s,
        game_time_str,
        layer_names,
        raw_heroes,
        raw_wards,
        raw_runes,
        raw_couriers,
        raw_buildings,
        raw_glyphs,
        raw_units,
        raw_creeps,
        raw_projectiles,
    ) = raw

    heroes = tuple(
        HeroState(
            player_id=h[0],
            hero_name=h[1],
            team=h[2],
            level=h[3],
            xp=h[4],
            gold=h[5],
            net_worth=h[6],
            total_earned_gold=h[7],
            total_earned_xp=h[8],
            last_hits=h[9],
            denies=h[10],
            hp=h[11],
            max_hp=h[12],
            mana=h[13],
            max_mana=h[14],
            position=h[15],
            life_state=h[16],
            alive=h[17],
            radiant_visibility=h[18],
            dire_visibility=h[19],
            ability_levels=dict(h[20]),
            sample_tick=h[21],
            sample_age_ticks=h[22],
            inventory=_materialize_inventory(h[23], tick),
            cooldowns=tuple(
                Cooldown(kind, slot, handle, name, remaining, length, observed, tick - observed)
                for kind, slot, handle, name, remaining, length, observed in h[24]
            ),
            facing=HeroFacing(h[25][0], h[25][1], tick - h[25][1]) if h[25] is not None else None,
            respawn=_materialize_timer(h[26], tick),
            buyback_cooldown=_materialize_timer(h[27], tick),
            active_modifiers=_materialize_modifiers(h[28]),
            teleport=Teleport(*h[29]) if h[29] is not None else None,
            movement=_materialize_movement(h[30], tick),
        )
        for h in raw_heroes
    )
    wards = tuple(
        WardState(
            placed_tick=w[0],
            ward_type=w[1],
            team=w[2],
            player_id=w[3],
            placer=w[4],
            position=w[5],
            age_ticks=w[6],
        )
        for w in raw_wards
    )
    runes = tuple(
        RuneState(
            spawn_tick=r[0],
            rune_type=r[1],
            position=r[2],
            age_ticks=r[3],
        )
        for r in raw_runes
    )
    couriers = tuple(_materialize_courier(c, tick) for c in raw_couriers)
    return GameState(
        tick=tick,
        game_time_s=game_time_s,
        game_time_str=game_time_str,
        layers=frozenset(layer_names),
        heroes=heroes,
        wards=wards,
        runes=runes,
        couriers=couriers,
        buildings=tuple(
            BuildingState(*identity, *status, *protection)
            for identity, status, protection in raw_buildings
        ),
        glyphs=tuple(GlyphState(*row) for row in raw_glyphs),
        projectiles=_materialize_projectiles(raw_projectiles),
        creeps=tuple(
            CreepState(*identity, *vitals, *ownership) for identity, vitals, ownership in raw_creeps
        ),
        units=tuple(
            UnitState(*identity, *ownership, *copy, *vitals)
            for identity, ownership, copy, vitals in raw_units
        ),
    )


def _query_target(
    state_index: Any, timestamp: str | int | float | None, tick: int | None
) -> int | float | str:
    """Validate both query paths. Only explicit replay ticks stay integers."""
    if state_index is None:
        raise RuntimeError(
            "World-state index is not enabled for this match; parse with "
            "gem.parse(path, state=True) or gem.parse(path, state=StateConfig(...))"
        )
    if (timestamp is None) == (tick is None):
        raise ValueError("Pass either a timestamp/game_time_s or tick=..., not both or neither")

    if tick is not None:
        if isinstance(tick, bool) or not isinstance(tick, int):
            raise TypeError(f"tick must be an int, got {type(tick).__name__}")
        tick = int.__index__(tick)
        if tick < 0 or tick > 0xFFFF_FFFF:
            raise ValueError(f"tick must be in 0..=4294967295, got {tick}")
        return tick

    if isinstance(timestamp, str):
        return timestamp

    if isinstance(timestamp, bool) or not isinstance(timestamp, (int, float)):
        raise TypeError(f"timestamp must be str, int, or float, got {type(timestamp).__name__}")
    try:
        seconds = float(timestamp)
    except OverflowError as err:
        raise ValueError(f"timestamp seconds outside representable range: {timestamp!r}") from err
    if not math.isfinite(seconds):
        raise ValueError(f"timestamp seconds must be finite, got {timestamp!r}")
    return seconds


def _resolve_team_tick(
    state_index: Any, timestamp: str | int | float | None, tick: int | None
) -> int:
    target = _query_target(state_index, timestamp, tick)
    if "heroes" not in state_index.layers:
        raise RuntimeError("Team queries require the heroes state layer")
    if isinstance(target, str):
        return int(state_index.resolve_timestamp(target))
    if isinstance(target, float):
        return int(state_index.resolve_seconds(target))
    return target


def query_state_index(
    state_index: Any,
    timestamp: str | int | float | None = None,
    *,
    tick: int | None = None,
) -> GameState:
    """Query a native Rust ``StateIndex`` by timestamp, game seconds, or explicit replay tick."""
    target = _query_target(state_index, timestamp, tick)
    if isinstance(target, str):
        raw = state_index.at_timestamp(target, _VISIBILITY_STATES)
    elif isinstance(target, float):
        raw = state_index.at_seconds(target, _VISIBILITY_STATES)
    else:
        raw = state_index.at_tick(target, _VISIBILITY_STATES)
    return _materialize_game_state(raw)


def state_index_layers(state_index: Any) -> frozenset[str]:
    """Return enabled layer names for a native state index, or an empty set when disabled."""
    if state_index is None:
        return frozenset()
    raw: Iterable[str] = state_index.layers
    return frozenset(raw)
