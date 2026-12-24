"""Immutable projectile views from gem-core.

Reference: SteamTracking/Protobufs dota2/dota_usermessages.proto.
"""

from __future__ import annotations

from dataclasses import dataclass
from typing import Any


@dataclass(frozen=True, slots=True)
class LinearLaunch:
    """Observed linear creation (471). The associated entity need not be the caster.

    The replay-local event ID distinguishes repeated handles. Origin is world XY,
    with native height kept separately. Velocity and acceleration use game seconds.
    """

    event_id: int
    observed_tick: int
    handle: int
    entity_index: int | None
    entity_handle: int | None
    origin: tuple[float, float] | None
    origin_z: float | None
    velocity: tuple[float, float] | None
    acceleration: tuple[float, float] | None
    max_speed: float | None
    distance: float | None
    particle_index: int | None


@dataclass(frozen=True, slots=True)
class TrackingLaunch:
    """Observed tracking launch (518 or 519), independent of estimated flight.

    Use observed_tick to join replay data. launch_tick is the raw engine tick.
    Locations are explicit world XY from the message. Source and target handles
    identify entities, and ability_class is the resolved network class when known.
    A false attack flag can include items. Raw timing parameters can be zero.
    """

    event_id: int
    observed_tick: int
    handle: int
    from_location: bool
    launch_tick: int | None
    source_handle: int | None
    source_attachment: int | None
    target_handle: int | None
    target_projectile_handle: int | None
    ability_handle: int | None
    ability_class: str | None
    source_position: tuple[float, float] | None
    target_position: tuple[float, float] | None
    speed: int | None
    is_attack: bool | None
    dodgeable: bool | None
    particle_system_handle: int | None
    expire_time: float | None
    max_impact_time: float | None


@dataclass(frozen=True, slots=True)
class ProjectileDestroy:
    """Explicit linear (472) or tracking (571) destruction, with no outcome implied."""

    event_id: int
    observed_tick: int
    handle: int
    tracking: bool


@dataclass(frozen=True, slots=True)
class ProjectileDodge:
    """Target-slot dodge signal (473). It identifies no individual projectile."""

    event_id: int
    observed_tick: int
    entity_index: int
    attacks_only: bool | None


@dataclass(frozen=True, slots=True)
class ProjectileControlPoint:
    """Linear particle control update (622) with a raw, effect-specific vector."""

    event_id: int
    observed_tick: int
    handle: int
    control_point: int | None
    vector: tuple[float, float, float] | None


@dataclass(frozen=True, slots=True)
class LinearFlight:
    """Open linear interval with pause-aware, constant-velocity world XY if supported."""

    launch: LinearLaunch
    estimated_position: tuple[float, float] | None


@dataclass(frozen=True, slots=True)
class TrackingEstimate:
    """Straight-line estimate toward a fixed launch-time destination in world XY.

    Uses explicit message coordinates or entity centers at packet end. A departing
    source may use the same handle's pre-delta center. Estimates imply neither
    actual flight nor impact.
    """

    launch: TrackingLaunch
    origin: tuple[float, float]
    destination: tuple[float, float]
    position: tuple[float, float]
    source_before_delta: bool


ProjectileEvent = (
    LinearLaunch | TrackingLaunch | ProjectileDestroy | ProjectileDodge | ProjectileControlPoint
)


@dataclass(frozen=True, slots=True)
class ProjectileState:
    """Projectile evidence and opt-in estimates at one replay tick.

    Attributes:
        events: Messages observed on this exact tick in dispatch order, including
            starts and ends of zero-length intervals.
        linear: Open linear flights in creation order, excluding the destroy tick.
        estimated_tracking: Fixed-target estimates, or None when not requested.
    """

    events: tuple[ProjectileEvent, ...]
    linear: tuple[LinearFlight, ...]
    estimated_tracking: tuple[TrackingEstimate, ...] | None

    @property
    def launches(self) -> tuple[TrackingLaunch, ...]:
        """Return only tracking launches observed on this exact tick."""
        return tuple(e for e in self.events if isinstance(e, TrackingLaunch))


def _event(row: tuple[Any, ...]) -> ProjectileEvent:
    kind, fields, *rest = row
    match kind:
        case "linear":
            return LinearLaunch(*fields)
        case "tracking":
            return TrackingLaunch(*fields, *rest[0])
        case "destroy":
            return ProjectileDestroy(*fields)
        case "dodge":
            return ProjectileDodge(*fields)
        case "control":
            return ProjectileControlPoint(*fields)
        case _:
            raise ValueError(f"Unknown projectile record {kind!r}")


def _materialize_projectiles(raw: tuple[Any, ...] | None) -> ProjectileState | None:
    if raw is None:
        return None
    events, linear, estimates = raw
    return ProjectileState(
        events=tuple(_event(e) for e in events),
        linear=tuple(LinearFlight(LinearLaunch(*e[1]), position) for e, position in linear),
        estimated_tracking=None
        if estimates is None
        else tuple(
            TrackingEstimate(TrackingLaunch(*e[1], *e[2]), *geometry) for e, *geometry in estimates
        ),
    )
