"""Compare native entity collector records with the Python extractors."""

from __future__ import annotations

from dataclasses import astuple
from pathlib import Path

import pytest

from gem.catalog.map import load_neutral_camp_centers
from gem.combat.log import CombatLogSource
from gem.extractors._cells import od_cell_index
from gem.extractors._snapshots import _pos
from gem.extractors.courier import CourierExtractor
from gem.extractors.draft import _HERO_ID_TO_NPC, DraftExtractor
from gem.extractors.gold_ledger import BuybackSpendTracker
from gem.extractors.intervals import IntervalExtractor
from gem.extractors.neutral_camps import _SPAWNER_CLASS, NeutralCampExtractor
from gem.extractors.objectives import ObjectivesExtractor
from gem.extractors.players import PlayerExtractor
from gem.extractors.runes import RuneExtractor
from gem.extractors.visibility import VisibilityExtractor
from gem.extractors.wards import _WARD_CLASSES
from gem.parser import ReplayParser
from gem.results.assembly import _player_slot_to_player_id, _radiant_adv_from_intervals
from gem.results.derived import building_status
from gem.results.permanent_buffs import permanent_buff_flags
from gem.state.entities import Entity, EntityOp

_FIXTURES = Path(__file__).parent / "fixtures"
_TRUNCATED = _FIXTURES / "ti14_finals_g3_xg_vs_falcons_truncated.dem"
_FULL = sorted((_FIXTURES / "opendota").glob("*.dem"))


def _ledger_values(values):
    if values is None:
        return None
    required, optional = values
    return list(required), list(optional)


class _RawEntityReference:
    """Capture the Python callback data that precedes the finalized events."""

    def __init__(self, parser: ReplayParser) -> None:
        self.parser = parser
        self.wards = []
        self.spawner_positions = {}
        parser._on_entity_filtered(self._on_ward, class_names=_WARD_CLASSES)
        parser._on_entity_filtered(self._on_spawner, class_names=(_SPAWNER_CLASS,))

    def _on_ward(self, entity: Entity, op: EntityOp) -> None:
        if op.has(EntityOp.DELETED):
            return
        life_state = entity.get_int32("m_lifeState")
        if life_state is None:
            life_state = 0 if op.has(EntityOp.CREATED) else 2
        if life_state == 0:
            self.wards.append(
                (
                    self.parser.tick,
                    entity.get_index(),
                    entity.get_serial(),
                    int(op),
                    "sentry" if "TrueSight" in entity.get_class_name() else "observer",
                    entity.get_int32("m_iTeamNum"),
                    _pos(entity),
                    entity.get_uint32("m_hOwnerEntity"),
                )
            )

    def _on_spawner(self, entity: Entity, op: EntityOp) -> None:
        if not op.has(EntityOp.DELETED) and entity.get_index() not in self.spawner_positions:
            self.spawner_positions[entity.get_index()] = _pos(entity)


def _assert_objectives_and_visibility(native, objectives, visibility):
    objective_fields = (
        "tower_kills",
        "barracks_kills",
        "roshan_kills",
        "tormentor_kills",
        "aegis_events",
        "shrine_kills",
        "banner_plants",
        "courier_deaths",
    )
    assert native.objectives() == {
        name: [astuple(event) for event in getattr(objectives, name)] for name in objective_fields
    }
    for label, actual, expected in (
        ("hero", native.hero_visibility(), visibility.events),
        ("entity", native.entity_visibility(), visibility.entity_events),
    ):
        for index, (row, event) in enumerate(zip(actual, expected, strict=False)):
            assert row == astuple(event), (label, index)
        assert len(actual) == len(expected), label


def _assert_player_snapshots(native, players, starting_items):
    for minute, expected in ((False, players.snapshots), (True, players._minute_snaps)):
        assert native.player_snapshot_len(minute) == len(expected), ("minute", minute)
        batch_size = 256
        for start in range(0, len(expected), batch_size):
            batch = native.player_snapshots(start, batch_size, minute)
            for offset, (actual, row) in enumerate(
                zip(batch, expected[start : start + batch_size], strict=True)
            ):
                assert actual == vars(row), (minute, start + offset, row.tick, row.player_id)
                assert list(actual["items"]) == list(row.items)
                assert list(actual["ability_levels"]) == list(row.ability_levels)

    terminal_heroes = []
    for player_id in range(10):
        candidates = [sample for sample in players.snapshots if sample.player_id == player_id]
        if candidates:
            last = next(
                (sample for sample in reversed(candidates) if sample.npc_name), candidates[-1]
            )
            terminal_heroes.append((player_id, last.npc_name, last.team))

    assert native.player_records() == {
        "terminal_heroes": terminal_heroes,
        "scoreboard": players.scoreboard,
        "kill_ticks": players.kill_ticks,
        "death_ticks": players.death_ticks,
        "assist_ticks": players.assist_ticks,
        "starting_items": [
            (entry.tick, entry.game_time_s, entry.target_name, entry.value_name)
            for entry in starting_items
        ],
        "first_snapshot_tick": players.first_snapshot_tick,
        "lane_samples": [
            (
                player,
                seconds,
                x,
                y,
                (od_cell_index(x, expanded=seconds >= 0), od_cell_index(y, expanded=seconds >= 0)),
            )
            for player, seconds, x, y in players.lane_samples
        ],
        "interval_samples": players.interval_samples,
    }


def _assert_interval_records(native, reference):
    assert native.interval_snapshots() == [
        (
            row.tick,
            row.time_s,
            row.player_id,
            row.player_slot,
            row.team,
            row.team_slot,
            row.hero_name,
            (
                row.gold,
                row.xp,
                row.lh,
                row.dn,
                row.net_worth,
                row.camps_stacked,
                row.tower_damage,
                row.hero_damage,
            ),
            _ledger_values(row.ledger),
        )
        for row in reference.all_snapshots
    ]
    expected = []
    for player_id in range(10):
        counts = reference.team_counters(player_id)
        scalars = reference.player_resource_scalars(player_id)
        expected.append(
            (
                counts["camps_stacked"],
                counts["creeps_stacked"],
                counts["obs_placed"],
                counts["sen_placed"],
                counts["rune_pickups"],
                counts["tower_kills"],
                scalars["teamfight_participation"],
                scalars["firstblood_claimed"],
            )
        )
    assert native.interval_players() == expected
    assert native.interval_advantage() == _radiant_adv_from_intervals(reference)


def _assert_postgame_records(native, objectives, details):
    masks = building_status(objectives.tower_kills, objectives.barracks_kills)
    flags = {}
    if details is not None:
        if len(details.tower_status) >= 2:
            masks["tower_status_radiant"], masks["tower_status_dire"] = details.tower_status[:2]
        for player in details.players:
            if not player.HasField("player_slot"):
                continue
            player_id = _player_slot_to_player_id(player.player_slot)
            if player_id is not None:
                flags[player_id] = permanent_buff_flags(
                    buff.permanent_buff
                    for buff in player.permanent_buffs
                    if buff.HasField("permanent_buff")
                )
    assert native.building_status() == (
        masks["tower_status_radiant"],
        masks["tower_status_dire"],
        masks["barracks_status_radiant"],
        masks["barracks_status_dire"],
    )
    assert native.permanent_buffs() == [
        (pid, values["aghanims_scepter"], values["aghanims_shard"], values["moonshard"])
        for pid, values in sorted(flags.items())
    ]


@pytest.mark.parametrize(
    "path",
    [
        _TRUNCATED,
        *(pytest.param(path, marks=[pytest.mark.integration, pytest.mark.slow]) for path in _FULL),
    ],
    ids=lambda path: path.stem,
)
def test_native_collector_records(native_schema, path):
    reference = ReplayParser(path)
    draft = DraftExtractor()
    courier = CourierExtractor()
    runes = RuneExtractor()
    buybacks = BuybackSpendTracker()
    intervals = IntervalExtractor()
    camps = NeutralCampExtractor()
    raw = _RawEntityReference(reference)
    objectives = ObjectivesExtractor()
    players = PlayerExtractor()
    visibility = VisibilityExtractor(players)
    for collector in (
        draft,
        courier,
        runes,
        buybacks,
        intervals,
        camps,
        objectives,
        players,
        visibility,
    ):
        collector.attach(reference)
    starting_items = []

    def capture_starting_item(entry):
        if entry.log_type == "PURCHASE" and entry.source is CombatLogSource.UNKNOWN:
            starting_items.append(entry)

    reference.on_combat_log_entry(capture_starting_item)
    reference.parse()

    native = native_schema.parse_collectors(
        path,
        list(_HERO_ID_TO_NPC.items()),
        camp_centres=[(camp_id, *pos) for camp_id, pos in load_neutral_camp_centers().items()],
    )
    tick, error, partial = native.progress()
    assert tick == reference.tick
    assert (error is None) == (reference.parse_error is None), error
    assert partial == reference.truncated_at_tick

    draft.finalize()
    assert native.draft() == [astuple(event) for event in draft.draft_events]
    assert native.courier() == [astuple(sample) for sample in courier.snapshots]
    assert native.runes() == [astuple(rune) for rune in runes.finalize()]
    assert native.buybacks() == [astuple(spend) for spend in buybacks.spends]

    assert native.wards() == raw.wards
    assert native.neutral_spawners() == [
        (index, raw.spawner_positions[index], camp_id, camps._spawner_types[index])
        for index, camp_id in camps._spawner_camp.items()
    ]
    creeps, stacks = camps.finalize()
    assert native.neutral_creeps() == [
        (creep.camp_id, creep.spawned_tick, creep.died_tick) for creep in creeps
    ]
    assert native.camp_stacks() == [
        (stack.tick, stack.camp_id, stack.camp_type, stack.creeps_before, stack.waves_alive)
        for stack in stacks
    ]
    assert native.stack_credits() == [astuple(credit) for credit in camps.credits]
    _assert_objectives_and_visibility(native, objectives, visibility)
    _assert_player_snapshots(native, players, starting_items)
    _assert_interval_records(native, intervals)
    _assert_postgame_records(native, objectives, reference.match_details)

    ledger_minutes = native.gold_minutes()
    expected_minutes = [
        (
            sample.tick,
            sample.time_s,
            sample.player_id,
            sample.team,
            sample.team_slot,
            _ledger_values(sample.ledger),
        )
        for sample in intervals.all_snapshots
    ]
    assert len(ledger_minutes) == len(expected_minutes)
    for actual, expected in zip(ledger_minutes, expected_minutes, strict=True):
        assert actual == expected
    final = native.gold_final()
    assert [(player, tick, time, ledger) for tick, time, player, _, _, ledger in final] == [
        (player, tick, time, _ledger_values(ledger))
        for player, (tick, time, ledger) in intervals.final_ledgers.items()
    ]
    for _, _, player, team, slot, _ in final:
        assert intervals.player_for_team_slot(team, slot) == player

    if path == _TRUNCATED:
        assert partial is not None
        assert native.draft()
    else:
        assert partial is None
        assert native.courier() and native.runes() and ledger_minutes
        assert raw.wards and raw.spawner_positions and creeps
        assert objectives.tower_kills and visibility.events and visibility.entity_events
        assert players._minute_snaps and players.scoreboard and players.interval_samples
        assert native.interval_advantage()
        assert any(snapshot.items and snapshot.ability_levels for snapshot in players.snapshots)
    if path.stem == "9097868416":
        (tormentor,) = objectives.tormentor_kills
        assert tormentor.killer_player_id == -1
        assert tormentor.drops == ["horn_of_battle_greater"]
    if path.stem in {"8974053011", "9101479361"}:
        midas_values = [values[1][1] for *_, values in ledger_minutes if values is not None]
        assert midas_values
        if path.stem == "8974053011":
            assert all(value is None for value in midas_values)
        else:
            assert any(value is not None for value in midas_values)
