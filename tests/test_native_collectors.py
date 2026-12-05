"""Compare native entity collector records with the Python extractors."""

from __future__ import annotations

from dataclasses import astuple
from pathlib import Path

import pytest

from gem.extractors.courier import CourierExtractor
from gem.extractors.draft import _HERO_ID_TO_NPC, DraftExtractor
from gem.extractors.gold_ledger import BuybackSpendTracker
from gem.extractors.intervals import IntervalExtractor
from gem.extractors.runes import RuneExtractor
from gem.parser import ReplayParser

_FIXTURES = Path(__file__).parent / "fixtures"
_TRUNCATED = _FIXTURES / "ti14_finals_g3_xg_vs_falcons_truncated.dem"
_FULL = sorted((_FIXTURES / "opendota").glob("*.dem"))


def _ledger_values(values):
    if values is None:
        return None
    required, optional = values
    return list(required), list(optional)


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
    for collector in (draft, courier, runes, buybacks, intervals):
        collector.attach(reference)
    reference.parse()

    native = native_schema.parse_collectors(path, list(_HERO_ID_TO_NPC.items()))
    tick, error, partial = native.progress()
    assert tick == reference.tick
    assert (error is None) == (reference.parse_error is None), error
    assert partial == reference.truncated_at_tick

    draft.finalize()
    assert native.draft() == [astuple(event) for event in draft.draft_events]
    assert native.courier() == [astuple(sample) for sample in courier.snapshots]
    assert native.runes() == [astuple(rune) for rune in runes.finalize()]
    assert native.buybacks() == [astuple(spend) for spend in buybacks.spends]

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
    if path.stem in {"8974053011", "9101479361"}:
        midas_values = [values[1][1] for *_, values in ledger_minutes if values is not None]
        assert midas_values
        if path.stem == "8974053011":
            assert all(value is None for value in midas_values)
        else:
            assert any(value is not None for value in midas_values)
