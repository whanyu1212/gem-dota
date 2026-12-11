"""Draft / hero pick extractor for Dota 2 replays.

Polls ``CDOTAGamerulesProxy`` and ``CDOTA_PlayerResource`` during the draft
phase and emits ``DraftEvent`` records in order of assignment:

- **Captains Mode / Captains Draft** (``m_iGameMode`` 2 or 16): reads
  ``m_pGameRules.m_BannedHeroes.0000``–``0013`` (slots 0–6 = Radiant,
  7–13 = Dire) and ``m_pGameRules.m_SelectedHeroes.0000``–``0009``
  (slots 0–4 = Radiant, 5–9 = Dire).
- **All Pick / Ranked All Draft and other modes**: reads global bans from
  ``m_pGameRules.m_vecNewBannedHeroes.0000``–``0031`` (``team=0``, since All
  Pick bans carry no team owner in the replay) and revealed hero picks from
  ``CDOTA_PlayerResource`` (ignoring the ``1_000_000`` blind-pick sentinel and
  deduplicating pre-game hero swaps).

Hero name resolution follows the reference implementation
(odota/parser src/main/java/opendota/Parse.java lines 509-574, 736-739):
for picks, the NPC name is derived from the hero entity class name obtained by
resolving the player's ``m_hSelectedHero`` handle.  The static ``heroes.json``
mapping is used as a fallback for heroes whose entities do not yet exist (bans
or draft-phase picks before the entity spawns).

Reference: odota/parser src/main/java/opendota/Parse.java lines 509-574
"""

from __future__ import annotations

import re
from dataclasses import dataclass
from typing import TYPE_CHECKING

from gem.catalog import HEROES
from gem.schema.sendtable.models import FieldAccessPlan
from gem.state.entities import Entity, EntityOp

if TYPE_CHECKING:
    from gem.parser import ReplayParser
    from gem.results.models import ParsedPlayer

# Build reverse mapping: hero_id (int) → npc_name (str) from bundled data.
# This only covers heroes present in heroes.json (IDs ≤ 155 as of the bundled
# snapshot).  Newer heroes are resolved at parse time from entity class names.
_HERO_ID_TO_NPC: dict[int, str] = {v["id"]: k for k, v in HEROES.items() if "id" in v}

# Converts a hero entity class name to two candidate NPC name forms, matching
# the reference implementation logic:
#   "CDOTA_Unit_Hero_Anti_Mage" → "npc_dota_hero_anti_mage" (lowercase + _)
#   "CDOTA_Unit_Hero_AntiMage"  → "npc_dota_hero_antimage"  (camelCase fold)
_PREFIX = "CDOTA_Unit_Hero_"
_CAMEL_RE = re.compile(r"([A-Z])")


def _class_to_npc_names(class_name: str) -> tuple[str, str]:
    """Return the two candidate NPC names for a hero entity class name."""
    ending = class_name[len(_PREFIX) :]
    name1 = "npc_dota_hero_" + ending.lower()
    name2 = "npc_dota_hero" + _CAMEL_RE.sub(r"_\1", ending).lower()
    return name1, name2


def _class_to_npc(class_name: str) -> str:
    """Resolve a hero entity class name to an NPC name, or empty string."""
    n1, n2 = _class_to_npc_names(class_name)
    return n1 if n1 in HEROES else (n2 if n2 in HEROES else n1)


# Captains Mode / Captains Draft slot counts and Radiant/Dire split points.
_BAN_SLOTS = 14
_RADIANT_BAN_SLOTS = 7
_PICK_SLOTS = 10
_RADIANT_PICK_SLOTS = 5
# Dynamic All Pick ban vector (16 initial bans + any double-pick bans).
_NEW_BAN_SLOTS = 32
# Sentinel written to m_nSelectedHeroID while a Ranked All Pick selection is hidden.
_HIDDEN_HERO_ID = 1_000_000
# DOTA_GAMEMODE_CM (2) and DOTA_GAMEMODE_CD (16) record picks in m_SelectedHeroes.
_CAPTAIN_GAME_MODES = frozenset((2, 16))
_RADIANT = 2
_DIRE = 3

_PLAYER_RESOURCE_DRAFT_FIELDS = FieldAccessPlan(
    tuple(
        field_name
        for slot in range(_PICK_SLOTS)
        for field_name in (
            f"m_vecPlayerTeamData.{slot:04d}.m_nSelectedHeroID",
            f"m_vecPlayerTeamData.{slot:04d}.m_hSelectedHero",
            f"m_vecPlayerData.{slot:04d}.m_iPlayerTeam",
        )
    )
)
_GAMERULES_DRAFT_FIELDS = FieldAccessPlan(
    (
        "m_pGameRules.m_iGameMode",
        *(f"m_pGameRules.m_BannedHeroes.{slot:04d}" for slot in range(_BAN_SLOTS)),
        *(f"m_pGameRules.m_SelectedHeroes.{slot:04d}" for slot in range(_PICK_SLOTS)),
        *(f"m_pGameRules.m_vecNewBannedHeroes.{slot:04d}" for slot in range(_NEW_BAN_SLOTS)),
    )
)


@dataclass
class DraftEvent:
    """A single hero ban or pick in the draft.

    Attributes:
        tick: Game tick when the assignment was detected.
        slot_index: Draft slot index — 0-13 for Captains Mode bans, 0-9 for picks,
            or the vector index for All Pick bans.
        hero_id: Dota 2 internal hero ID.
        hero_name: NPC hero name (e.g. ``"npc_dota_hero_axe"``), or ``""`` if unknown.
        is_pick: True for a pick, False for a ban.
        team: Team number (2=Radiant, 3=Dire) that made this pick/ban, or 0 for
            unattributed global bans (such as All Pick / Ranked All Draft bans).
    """

    tick: int
    slot_index: int
    hero_id: int
    hero_name: str
    is_pick: bool
    team: int = 0


def resolve_pick_team(event: DraftEvent, players: list[ParsedPlayer]) -> int:
    """Resolve the team (2=Radiant, 3=Dire, or 0=unattributed) for a draft event.

    In Captains Mode, ``DraftEvent.team`` is derived from the team-partitioned
    ``CDOTAGamerulesProxy`` slots (0–6 Radiant / 7–13 Dire for bans, 0–4 Radiant /
    5–9 Dire for picks).  In All Pick modes, picks carry the player's team while
    global bans have ``team == 0`` (no team owner in the replay).

    For picks, the post-game player roster is checked first so coach-slot or
    replay-layout edge cases still resolve to the hero's actual team.

    Resolution order:
    1. For picks: look up ``event.hero_name`` in the player roster → use
       ``player.team`` (most accurate).
    2. Fall back to ``event.team`` if it is a valid team number (2 or 3).
    3. For picks without a roster match or team: infer from ``slot_index``
       (0–4 = Radiant, 5–9 = Dire).
    4. For unattributed bans (``event.team == 0``): return ``0``.

    Args:
        event: A ``DraftEvent`` (pick or ban).
        players: The ``ParsedMatch.players`` list.

    Returns:
        Team number: 2 for Radiant, 3 for Dire, or 0 when a ban has no team
        attribution (e.g. global All Pick bans).
    """
    if event.is_pick and event.hero_name:
        hero_to_team = {p.hero_name: p.team for p in players if p.hero_name}
        team = hero_to_team.get(event.hero_name)
        if team in (_RADIANT, _DIRE):
            return team
    if event.team in (_RADIANT, _DIRE):
        return event.team
    if event.is_pick:
        return _RADIANT if event.slot_index < _RADIANT_PICK_SLOTS else _DIRE
    return 0


class DraftExtractor:
    """Detects hero picks and bans from ``CDOTAGamerulesProxy`` and ``CDOTA_PlayerResource``.

    Hero names for picks are resolved by following the ``m_hSelectedHero``
    handle from ``CDOTA_PlayerResource`` to the hero entity class name, then
    converting the class name to an NPC name (e.g. ``CDOTA_Unit_Hero_Sven``
    → ``npc_dota_hero_sven``).  This matches the reference implementation and
    works for heroes not present in the bundled ``heroes.json``.

    Bans have no hero entity; their names are resolved from a live
    ``hero_id → npc_name`` map built from picked heroes, with the static
    ``heroes.json`` mapping as a final fallback.

    Attach to a ``ReplayParser`` before calling ``parse()``:

    Example:
        >>> extractor = DraftExtractor()
        >>> extractor.attach(parser)
        >>> parser.parse()
        >>> picks = [e for e in extractor.draft_events if e.is_pick]

    Attributes:
        draft_events: All detected ``DraftEvent`` objects in order of detection.
    """

    draft_events: list[DraftEvent]

    def __init__(self) -> None:
        self._parser: ReplayParser | None = None
        self._grp: Entity | None = None
        # Track which (is_pick, slot_index, hero_id) tuples have been emitted
        # for Captains Mode / Captains Draft slots.
        self._seen: set[tuple[bool, int, int]] = set()
        # Dedup global All Pick bans and non-captain player picks by hero_id so
        # vector shifts or pre-game hero swaps never emit duplicate events.
        self._seen_new_bans: set[int] = set()
        self._seen_player_picks: set[int] = set()
        self._game_mode: int | None = None
        self._has_captain_picks: bool = False
        self.draft_events = []
        # Live hero_id → npc_name map built from hero entities at parse time.
        # Populated by _on_entity when CDOTA_PlayerResource provides handles.
        self._live_id_to_npc: dict[int, str] = {}

    def attach(self, parser: ReplayParser) -> None:
        """Register callbacks with the parser.

        Args:
            parser: The ``ReplayParser`` instance to attach to.
        """
        self._parser = parser
        parser._on_entity_filtered(
            self._on_entity,
            class_names=("CDOTAGamerulesProxy", "CDOTA_PlayerResource"),
        )

    def _resolve_name(self, hero_id: int) -> str:
        """Resolve a hero_id to an NPC name.

        Resolution order:
        1. Live map built from hero entity class names (most accurate; populated
           by ``_update_live_map`` once hero entities spawn in the game phase).
        2. Static ``heroes.json`` lookup, for heroes without a spawned entity.
        """
        if hero_id in self._live_id_to_npc:
            return self._live_id_to_npc[hero_id]
        return _HERO_ID_TO_NPC.get(hero_id, "")

    def _uses_player_picks(self) -> bool:
        return (
            not self._has_captain_picks
            and self._game_mode is not None
            and self._game_mode > 0
            and self._game_mode not in _CAPTAIN_GAME_MODES
        )

    def _in_draft_window(self) -> bool:
        return (
            self._parser is None
            or self._parser.game_start_tick is None
            or self._parser.tick <= self._parser.game_start_tick
        )

    def _observe_player_picks(self, pr: Entity) -> None:
        """Record revealed hero picks from CDOTA_PlayerResource in non-captain modes."""
        tick = self._parser.tick if self._parser else 0
        fields = pr._resolve_fields(_PLAYER_RESOURCE_DRAFT_FIELDS)
        for slot in range(_PICK_SLOTS):
            offset = slot * 3
            hero_id = pr._get_int32_resolved(fields[offset])
            if hero_id is None or hero_id <= 0 or hero_id >= _HIDDEN_HERO_ID:
                continue
            if hero_id in self._seen_player_picks:
                continue
            self._seen_player_picks.add(hero_id)
            raw_team = pr._get_int32_resolved(fields[offset + 2])
            if raw_team in (_RADIANT, _DIRE):
                team = raw_team
            else:
                team = _RADIANT if slot < _RADIANT_PICK_SLOTS else _DIRE
            self.draft_events.append(
                DraftEvent(
                    tick=tick,
                    slot_index=slot,
                    hero_id=hero_id,
                    hero_name=self._resolve_name(hero_id),
                    is_pick=True,
                    team=team,
                )
            )

    def _update_live_map(self, pr: Entity) -> None:
        """Scan CDOTA_PlayerResource handles and update the live hero_id → npc map."""
        if self._parser is None or self._parser.entity_manager is None:
            return
        em = self._parser.entity_manager
        fields = pr._resolve_fields(_PLAYER_RESOURCE_DRAFT_FIELDS)
        for i in range(_PICK_SLOTS):
            offset = i * 3
            hid = pr._get_int32_resolved(fields[offset])
            if hid is None or hid <= 0 or hid >= _HIDDEN_HERO_ID or hid in self._live_id_to_npc:
                continue
            handle = pr._get_uint32_resolved(fields[offset + 1])
            if handle is None:
                continue
            hero_entity = em.find_by_handle(handle)
            if hero_entity is None:
                continue
            cls = hero_entity.get_class_name()
            if cls.startswith(_PREFIX):
                npc = _class_to_npc(cls)
                self._live_id_to_npc[hid] = npc

    def _on_entity(self, entity: Entity, op: EntityOp) -> None:
        cls = entity.get_class_name()
        if cls == "CDOTA_PlayerResource" and not op.has(EntityOp.DELETED):
            if self._in_draft_window() and self._uses_player_picks():
                self._observe_player_picks(entity)
            self._update_live_map(entity)
            return
        if cls != "CDOTAGamerulesProxy":
            return
        if op.has(EntityOp.DELETED):
            self._grp = None
            return
        self._grp = entity
        # The marker is set before this callback, so finish its tick to retain
        # draft fields arriving with or immediately after the start update.
        if not self._in_draft_window():
            return
        self._check_draft(entity)

    def _check_draft(self, entity: Entity) -> None:
        tick = self._parser.tick if self._parser else 0
        fields = entity._resolve_fields(_GAMERULES_DRAFT_FIELDS)
        game_mode = entity._get_int32_resolved(fields[0])
        if game_mode is not None and game_mode > 0:
            self._game_mode = game_mode

        # Captains Mode / Captains Draft bans: m_pGameRules.m_BannedHeroes.0000-0013.
        # Slots 0-6 always belong to Radiant (2) and 7-13 to Dire (3).
        for i in range(_BAN_SLOTS):
            hero_id = entity._get_int32_resolved(fields[1 + i])
            if hero_id is None or hero_id <= 0:
                continue
            key = (False, i, hero_id)
            if key in self._seen:
                continue
            self._seen.add(key)
            team = _RADIANT if i < _RADIANT_BAN_SLOTS else _DIRE
            self.draft_events.append(
                DraftEvent(
                    tick=tick,
                    slot_index=i,
                    hero_id=hero_id,
                    hero_name=self._resolve_name(hero_id),
                    is_pick=False,
                    team=team,
                )
            )

        # Captains Mode / Captains Draft picks: m_pGameRules.m_SelectedHeroes.0000-0009.
        # Slots 0-4 always belong to Radiant (2) and 5-9 to Dire (3).
        pick_offset = 1 + _BAN_SLOTS
        for i in range(_PICK_SLOTS):
            hero_id = entity._get_int32_resolved(fields[pick_offset + i])
            if hero_id is None or hero_id <= 0:
                continue
            key = (True, i, hero_id)
            if key in self._seen:
                continue
            self._seen.add(key)
            self._has_captain_picks = True
            team = _RADIANT if i < _RADIANT_PICK_SLOTS else _DIRE
            self.draft_events.append(
                DraftEvent(
                    tick=tick,
                    slot_index=i,
                    hero_id=hero_id,
                    hero_name=self._resolve_name(hero_id),
                    is_pick=True,
                    team=team,
                )
            )

        # All Pick / Ranked All Draft bans: m_pGameRules.m_vecNewBannedHeroes.0000-0031.
        # These are global/unattributed in the replay stream (team=0).
        new_ban_offset = pick_offset + _PICK_SLOTS
        for i in range(_NEW_BAN_SLOTS):
            hero_id = entity._get_int32_resolved(fields[new_ban_offset + i])
            if hero_id is None or hero_id <= 0 or hero_id >= _HIDDEN_HERO_ID:
                continue
            if hero_id in self._seen_new_bans:
                continue
            self._seen_new_bans.add(hero_id)
            self.draft_events.append(
                DraftEvent(
                    tick=tick,
                    slot_index=i,
                    hero_id=hero_id,
                    hero_name=self._resolve_name(hero_id),
                    is_pick=False,
                    team=0,
                )
            )

    def finalize(self) -> None:
        """Re-resolve all hero names using the fully-populated live map.

        During the draft phase hero entities have not yet spawned, so picks are
        recorded with whatever the static fallback yields, which misses heroes
        newer than the bundled ``heroes.json``.  Call this after
        ``parser.parse()`` completes so that the live map (populated once hero
        entities appear) takes priority and corrects any mismatches.
        """
        for event in self.draft_events:
            resolved = self._resolve_name(event.hero_id)
            if resolved:
                event.hero_name = resolved
