"""Snapshot and item identity checks for the courier deaths figure."""

from __future__ import annotations

import json
from pathlib import Path

import pytest

import gem
from scripts import export_site_couriers as export


@pytest.mark.parametrize("match_id", export.SCENARIOS)
def test_snapshot_keeps_observations_and_every_in_range_jump(match_id: int) -> None:
    scenario = export.SCENARIOS[match_id]
    data = json.loads((export.DATA / scenario.filename).read_text())
    assert data["match"] == match_id
    assert tuple(c["owner"] for c in data["couriers"]) == scenario.owners
    frames = {f["tick"]: f for f in data["frames"]}
    assert [f["tick"] for f in data["frames"]] == sorted(frames)
    assert set(range(601)) <= {f["s"] for f in frames.values()}
    assert set(scenario.jumps) <= frames.keys()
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
            assert 0 <= state["hp"] <= state["maxHp"]
            assert 0 <= state["mana"] <= state["maxMana"]
    assert all((export.FIGURES / item["icon"]).is_file() for item in data["items"].values())
    if match_id != export.WYVERN:
        assert data["visits"] == data["kills"] == []
        for hero in (*scenario.radiant, *scenario.dire):
            assert (export.FIGURES / "couriers/heroes" / f"{hero}.png").is_file()


def test_same_five_items_survive_until_stash_transfer() -> None:
    data = json.loads((export.DATA / "couriers.json").read_text())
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


def _check_replay(path: Path, filename: str) -> tuple[gem.ParsedMatch, dict[int, dict]]:
    match = gem.parse(path, state=gem.StateConfig.from_layers("heroes", "couriers"))
    data = export._timeline(match)
    assert json.loads(json.dumps(data)) == json.loads((export.DATA / filename).read_text())
    return match, {f["tick"]: f["states"][0] for f in data["frames"]}


def _held_item(match: gem.ParsedMatch, tick: int, owner: int, slot: int) -> gem.InventoryItem:
    hero = match.at(tick=tick).player(owner)
    assert hero and hero.inventory
    return next(i for i in hero.inventory.items if i.slot == slot)


@pytest.mark.integration
@pytest.mark.slow
def test_centaur_tango_and_kill_trade(short_replay_path: Path) -> None:
    match, states = _check_replay(short_replay_path, "couriers-centaur.json")
    assert states[30680]["hp"] == 316
    for tick, charges in [(31016, 3), (31657, 3), (31658, 2)]:
        tango = _held_item(match, tick, 3, 2)
        assert (tango.handle, tango.charges) == (15124210, charges)
    assert any(
        e.tick == 31658
        and e.log_type == "ITEM"
        and e.attacker_name == "npc_dota_hero_centaur"
        and e.inflictor_name == "item_tango"
        for e in match.combat_log
    )
    assert states[31658]["hp"] == 505
    assert states[32804]["hp"] == 5  # Latest sample precedes the death.
    assert [
        (e.tick, e.attacker_name, e.target_name)
        for e in match.combat_log
        if e.log_type == "DEATH" and 32802 <= e.tick <= 32804
    ] == [
        (32802, "npc_dota_hero_centaur", "npc_dota_hero_silencer"),
        (32804, "npc_dota_hero_lycan", "npc_dota_hero_centaur"),
    ]


@pytest.mark.integration
@pytest.mark.slow
def test_earthshaker_bottle_and_first_stick_charge(long_replay_path: Path) -> None:
    match, states = _check_replay(long_replay_path, "couriers-earthshaker.json")
    bottle = _held_item(match, 34311, 1, 2)
    assert (bottle.name, bottle.charges, states[34311]["mana"]) == ("item_bottle", 0, 12)
    for tick, charges in [(34898, 0), (35101, 0), (35102, 1)]:
        stick = _held_item(match, tick, 1, 4)
        assert (stick.handle, stick.charges) == (9832772, charges)
    assert states[35102]["mana"] == 56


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
    monkeypatch.setattr(export, "DATA", tmp_path)
    monkeypatch.setattr(gem, "parse", lambda replay, *, state: gem.ParsedMatch(match_id=1))
    with pytest.raises(ValueError, match="8974053011"):
        export.main(["wrong.dem"])
    assert target.read_text() == "previous"


def test_writes_each_snapshot_and_only_its_extra_icons(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    originals = export.DATA
    icons = export.FIGURES / "couriers"
    figures = tmp_path / "figures"
    monkeypatch.setattr(export, "DATA", tmp_path)
    monkeypatch.setattr(export, "FIGURES", figures)
    for scenario in export.SCENARIOS.values():
        source = originals / scenario.filename
        export._write(json.loads(source.read_text()), icons / "items", icons / "heroes")
        assert (tmp_path / scenario.filename).read_bytes() == source.read_bytes()
    assert not (figures / "readiness").exists()
    for icon in icons.glob("*/*.png"):
        copied = figures / "couriers" / icon.relative_to(icons)
        assert copied.read_bytes() == icon.read_bytes()


def test_export_reuses_art_and_preserves_missing_charge(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    figures = tmp_path / "figures"
    icon = figures / "readiness/items/boots.png"
    icon.parent.mkdir(parents=True)
    icon.write_bytes(b"boots")
    monkeypatch.setattr(export, "FIGURES", figures)
    assert export._art("boots")["icon"] == "readiness/items/boots.png"
    assert export._art("recipe_boots")["icon"] == "readiness/items/boots.png"
    assert export._art("tpscroll")["icon"] == "couriers/items/tpscroll.png"
    item = export._item(gem.CourierItem(0, 11, "item_ward_dispenser", None, 0))
    assert item["charges"] is None and item["secondary"] == 0
