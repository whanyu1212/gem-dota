"""Snapshot and item identity checks for the courier deaths figure."""

from __future__ import annotations

import json
from pathlib import Path

import pytest

import gem
from scripts import export_site_couriers as export


def test_snapshot_keeps_observations_and_every_in_range_jump() -> None:
    data = json.loads(export.DATA.read_text())
    frames = {f["tick"]: f for f in data["frames"]}
    assert [f["tick"] for f in data["frames"]] == sorted(frames)
    assert set(range(601)) <= {f["s"] for f in frames.values()}
    assert all(k["tick"] in frames for k in data["kills"])
    for owner, courier in enumerate(data["couriers"]):
        assert all(e["tick"] in frames for e in courier["events"])
        for trace in courier["traces"].values():
            assert all(step["tick"] in frames or step["time"].startswith("-") for step in trace)
        for tick, frame in frames.items():
            state = frame["states"][owner]
            assert state["sample"] <= tick
            assert state["inventory"] <= tick
            assert str(state["inventory"]) in courier["inventories"]
    assert all((export.FIGURES / item["icon"]).is_file() for item in data["items"].values())


def test_same_five_items_survive_until_stash_transfer() -> None:
    data = json.loads(export.DATA.read_text())
    wyvern = data["couriers"][1]
    assert (wyvern["owner"], wyvern["handle"]) == (9, 8110598)
    frames = {f["tick"]: f for f in data["frames"]}
    dead, later = (frames[t]["states"][1] for t in (33916, 35716))
    assert not dead["alive"] and later["alive"]
    assert dead["inventory"] == later["inventory"] == 33546
    items = wyvern["inventories"]["33546"]
    assert [item["slot"] for item in items] == list(range(5))
    ward = items[4]
    assert (ward["key"], ward["charges"], ward["secondary"]) == ("ward_dispenser", 1, 1)
    assert {"tick": 36022, "kind": "stash"} in wyvern["events"]
    for item in items:
        trace = wyvern["traces"][str(item["handle"])]
        assert next(s["location"] for s in trace if s["tick"] >= 33916) == "stash"


@pytest.mark.parametrize(
    "slot,handle,kind",
    [(2, 11, "delivery"), (7, 11, "delivery"), (9, 11, "stash"), (2, 11 + 2**14, "clear")],
)
def test_transfer_needs_the_same_full_handle(slot: int, handle: int, kind: str) -> None:
    hero = gem.HeroInventory(30, 0, (gem.InventoryItem(slot, handle, "item_boots", 0, 0),), ())
    assert export._transfer({11}, set(), hero) == kind


def test_one_packet_swap_and_untracked_item_keep_separate_paths() -> None:
    item = gem.CourierItem(0, 11, "item_boots", 0, 0)
    boots = gem.InventoryItem(9, 11, "item_boots", 0, 0)
    other = gem.CourierItem(0, 12, "item_boots", 0, 0)
    empty = gem.HeroInventory(31, 0, (), ())
    changes = [
        (30, gem.CourierInventory(30, 0, (), ()), gem.HeroInventory(30, 0, (boots,), ())),
        (31, gem.CourierInventory(31, 0, (item,), ()), empty),
        (32, gem.CourierInventory(32, 0, (other,), ()), empty),
    ]
    traces = export._traces(changes, gem.GameClock(game_start_tick=0))
    assert [(s["tick"], s["location"], s["slot"]) for s in traces[11]] == [
        (30, "stash", 9),
        (31, "courier", 0),
        (32, "unknown", None),
    ]
    assert traces[12] == [{"tick": 32, "time": "00:01", "location": "courier", "slot": 0}]
    with pytest.raises(ValueError, match="Ambiguous item"):
        export._traces([(31, changes[1][1], changes[0][2])], gem.GameClock(game_start_tick=0))


@pytest.mark.parametrize("name", [None, "item_../../fake"])
def test_unresolved_or_unsafe_icon_name_fails(name: str | None) -> None:
    with pytest.raises(ValueError, match="Invalid or unresolved"):
        export._item(gem.CourierItem(0, 11, name, None, 0))


def test_wrong_replay_does_not_replace_snapshot(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    target = tmp_path / "couriers.json"
    target.write_text("previous")
    monkeypatch.setattr(export, "DATA", target)
    monkeypatch.setattr(gem, "parse", lambda replay, *, state: gem.ParsedMatch(match_id=1))
    with pytest.raises(ValueError, match="8974053011"):
        export.main(["wrong.dem"])
    assert target.read_text() == "previous"


def test_export_reuses_art_and_preserves_missing_charge(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    figures = tmp_path / "figures"
    icon = figures / "readiness/items/boots.png"
    icon.parent.mkdir(parents=True)
    icon.write_bytes(b"boots")
    monkeypatch.setattr(export, "FIGURES", figures)
    assert export._art("boots")["icon"] == "readiness/items/boots.png"
    assert export._art("tpscroll")["icon"] == "couriers/items/tpscroll.png"
    item = export._item(gem.CourierItem(0, 11, "item_ward_dispenser", None, 0))
    assert item["charges"] is None and item["secondary"] == 0
