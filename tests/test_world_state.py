"""Tests for opt-in world-state reconstruction (ParsedMatch.at and StateConfig)."""

from __future__ import annotations

from dataclasses import FrozenInstanceError, replace
from pathlib import Path

import pytest

import gem
from gem.analysis.abilities import ability_level_at_tick
from gem.analysis.vision import hero_visibility_at
from gem.results.models import VisibilityState
from gem.results.state import (
    DEFAULT_STATE_LAYERS,
    VALID_STATE_LAYERS,
    CourierState,
    GameState,
    HeroState,
    RuneState,
    StateConfig,
    WardState,
)

_FIXTURES = Path(__file__).parent / "fixtures"
_TRUNCATED = _FIXTURES / "ti14_finals_g3_xg_vs_falcons_truncated.dem"


class TestStateConfig:
    def test_defaults_and_from_layers(self) -> None:
        default = StateConfig.default()
        assert default.layers == DEFAULT_STATE_LAYERS
        assert default.layers == VALID_STATE_LAYERS - {"creeps", "projectiles"}

        subset = StateConfig.from_layers("heroes", "wards", "heroes")
        assert subset.layers == frozenset({"heroes", "wards"})

    @pytest.mark.parametrize(
        "layers",
        [
            frozenset(),
            frozenset({"unknown"}),
            frozenset({"heroes", "bogus"}),
        ],
    )
    def test_rejects_empty_or_unknown_layers(self, layers: frozenset[str]) -> None:
        with pytest.raises(ValueError):
            StateConfig(layers=layers)

    def test_parse_rejects_invalid_state_type(self) -> None:
        with pytest.raises(TypeError, match="bool or StateConfig"):
            gem.parse(_TRUNCATED, state="heroes")  # type: ignore[arg-type]


class TestWorldStateAPI:
    def test_default_parse_disables_state_index(self) -> None:
        match = gem.parse(_TRUNCATED)
        assert match.state_layers == frozenset()
        with pytest.raises(RuntimeError, match="state=True"):
            match.at(tick=1000)

    def test_opt_in_parse_on_truncated_fixture_preserves_serialization(self) -> None:
        baseline = gem.parse(_TRUNCATED)
        with_state = gem.parse(_TRUNCATED, state=True)

        assert with_state.state_layers == DEFAULT_STATE_LAYERS
        assert with_state == baseline
        assert gem.to_dict(with_state) == gem.to_dict(baseline)
        assert gem.to_json(with_state) == gem.to_json(baseline)

        state = with_state.at(tick=2000)
        assert isinstance(state, GameState)
        assert state.tick == 2000
        assert state.layers == DEFAULT_STATE_LAYERS
        with pytest.raises(FrozenInstanceError):
            state.tick = 0  # type: ignore[misc]

        for hero in state.heroes:
            assert isinstance(hero, HeroState)
            assert hero.movement is None
            assert hero.sample_tick <= state.tick
            assert hero.sample_age_ticks == state.tick - hero.sample_tick
            assert hero.alive == (hero.life_state == 0)

        for ward in state.wards:
            assert isinstance(ward, WardState)
            assert ward.placed_tick <= state.tick

        for rune in state.runes:
            assert isinstance(rune, RuneState)
            assert rune.spawn_tick <= state.tick

        for courier in state.couriers:
            assert isinstance(courier, CourierState)
            assert courier.movement is None
            assert courier.sample_tick <= state.tick

    def test_layer_subsetting_omits_disabled_layers(self) -> None:
        cfg = StateConfig.from_layers("heroes")
        match = gem.parse(_TRUNCATED, state=cfg)

        assert match.state_layers == frozenset({"heroes"})
        state = match.at(tick=2000)
        assert state.layers == frozenset({"heroes"})
        assert state.wards == ()
        assert state.runes == ()
        assert state.couriers == ()
        assert state.buildings == ()
        assert state.glyphs == ()
        assert state.units == ()
        assert state.glyph(2) is None

    def test_glyph_lookup_uses_team_number(self) -> None:
        dire = gem.GlyphState(3, 12, 1, 400.0, 120.0, 12)
        state = gem.GameState(
            12, None, "--:--", frozenset({"buildings"}), (), (), (), (), glyphs=(dire,)
        )
        assert state.glyph(2) is None
        assert state.glyph(3) is dire
        with pytest.raises(FrozenInstanceError):
            dire.charges = 0  # type: ignore[misc]

    def test_building_lookup_requires_a_unique_exact_name(self) -> None:
        state = gem.GameState(0, None, "--:--", frozenset({"buildings"}), (), (), (), ())
        assert state.building("dota_goodguys_fort") is None
        fort = gem.BuildingState(
            handle=2,
            name="dota_goodguys_fort",
            kind="ancient",
            lane=None,
            tier=None,
            tier4_side=None,
            barracks_type=None,
            team=2,
            health=None,
            max_health=None,
            life_state=None,
            position=None,
            first_observed_tick=0,
            observed_tick=0,
            age_ticks=0,
            destroyed=None,
            destroyed_tick=None,
        )
        single = replace(state, buildings=(fort,))
        assert single.building("dota_goodguys_fort") is fort
        assert single.building("fort") is None
        duplicate = replace(state, buildings=(fort, replace(fort, handle=3)))
        assert duplicate.building("dota_goodguys_fort") is None

    def test_at_validates_arguments(self) -> None:
        match = gem.parse(_TRUNCATED, state=True)

        with pytest.raises(ValueError, match="either"):
            match.at()
        with pytest.raises(ValueError, match="either"):
            match.at("00:00", tick=100)
        with pytest.raises(ValueError, match="tick must be"):
            match.at(tick=-1)
        with pytest.raises(ValueError, match="tick must be"):
            match.at(tick=0x1_0000_0000)
        with pytest.raises(TypeError, match="tick must be an int"):
            match.at(tick=True)
        with pytest.raises(TypeError, match="tick must be an int"):
            match.at(tick=1.5)  # type: ignore[arg-type]
        with pytest.raises(TypeError, match="timestamp must be"):
            match.at(True)  # type: ignore[arg-type]
        with pytest.raises(ValueError, match="finite"):
            match.at(float("nan"))
        with pytest.raises(ValueError, match="finite"):
            match.at(float("inf"))
        with pytest.raises(ValueError, match="finite"):
            match.at(float("-inf"))
        with pytest.raises(ValueError, match="representable range"):
            match.at(10**400)
        with pytest.raises(ValueError):
            match.at("not-a-timestamp")
        # Truncated fixture ends before horn, so clock-based lookup raises ValueError.
        with pytest.raises(ValueError, match="cannot resolve"):
            match.at("00:00")
        with pytest.raises(ValueError, match="cannot resolve"):
            match.at(30.0)

    def test_game_state_hero_and_player_lookup(self) -> None:
        axe = HeroState(
            player_id=2,
            hero_name="npc_dota_hero_axe",
            team=2,
            level=6,
            xp=2000,
            gold=500,
            net_worth=4000,
            total_earned_gold=4500,
            total_earned_xp=2200,
            last_hits=40,
            denies=5,
            hp=900,
            max_hp=1000,
            mana=300.0,
            max_mana=450.0,
            position=(100.0, 200.0),
            life_state=0,
            alive=True,
            radiant_visibility=VisibilityState.VISIBLE,
            dire_visibility=VisibilityState.HIDDEN,
            ability_levels={"axe_berserkers_call": 2},
            sample_tick=1000,
            sample_age_ticks=10,
        )
        state = GameState(
            tick=1010,
            game_time_s=0.33,
            game_time_str="00:00",
            layers=frozenset({"heroes"}),
            heroes=(axe,),
            wards=(),
            runes=(),
            couriers=(),
        )
        assert axe.inventory is None
        assert axe.cooldowns == ()
        assert axe.active_modifiers is None
        assert axe.teleport is None
        assert axe.facing is axe.respawn is axe.buyback_cooldown is None
        assert state.hero("Axe") is axe
        assert state.hero("axe") is axe
        assert state.hero("npc_dota_hero_axe") is axe
        assert state.hero("Anti-Mage") is None
        bex = replace(axe, hero_name="npc_dota_hero_bex")
        bex_state = replace(state, heroes=(bex,))
        assert bex_state.hero("Bex & Bogg") is bex
        assert bex_state.hero("Bex and Bogg") is bex
        assert bex_state.hero("Bogg") is None
        assert state.player(2) is axe
        assert state.player(0) is None


def _hero(match: gem.ParsedMatch, tick: int, pid: int) -> HeroState:
    hero = match.at(tick=tick).player(pid)
    assert hero
    return hero


def test_unknown_and_observed_empty_modifiers_are_distinct() -> None:
    from gem.results.state import _materialize_modifiers

    assert _materialize_modifiers(None) is None
    assert _materialize_modifiers([]) == ()


def _check_buildings(match: gem.ParsedMatch) -> None:
    assert match.at(tick=19827).buildings == ()
    opening = match.at(tick=19828)
    assert len(opening.buildings) == 40
    north = "npc_dota_watch_tower_top"
    outpost = opening.building(north)
    assert isinstance(outpost, gem.BuildingState)
    assert outpost.kind == "outpost" and outpost.team == 2
    assigned = match.at(tick=19830).building(north)
    assert assigned and assigned.team == 3 and assigned.handle == outpost.handle
    for tick, team in [(58287, 2), (58288, 3), (61638, 2)]:
        south = match.at(tick=tick).building("npc_dota_watch_tower_bottom")
        assert south and south.team == team and south.position == (12288, 15936)

    t4 = [b for b in opening.buildings if b.team == 2 and b.tier == 4]
    assert {b.tier4_side for b in t4} == {"top", "bot"}
    assert all(b.lane is None for b in t4)
    bot = opening.building("dota_goodguys_tower1_bot")
    assert bot and bot.position == (21243.875, 10004.75)

    name = "dota_goodguys_tower1_mid"
    for tick, changed, hp, life in [
        (36457, 36454, 8, 0),
        (36458, 36458, 0, 1),
        (36760, 36760, 0, 2),
        (36910, 36760, 0, 2),
    ]:
        tower = match.at(tick=tick).building(name)
        assert tower and (tower.tier, tower.lane, tower.max_health) == (1, "mid", 1800)
        assert (tower.health, tower.life_state) == (hp, life)
        assert tower.destroyed_tick == (36458 if hp == 0 else None)
        assert (tower.first_observed_tick, tower.observed_tick) == (19828, changed)
        assert tower.age_ticks == tick - changed
    # The old tower slot now contains an unrelated ability with another serial.
    end = match.at(tick=83438)
    old = end.building("dota_goodguys_tower3_bot")
    assert old and old.handle == 9896630 and old.destroyed_tick == 79052
    assert len(end.buildings) == 40


def _check_teleports(match: gem.ParsedMatch) -> None:
    # A fight opens mid-channel. The later early ending must not shorten the countdown.
    assert _hero(match, 36326, 4).teleport is None
    tp = _hero(match, 36276, 4).teleport
    assert isinstance(tp, gem.Teleport)
    assert tp.first_observed_tick == tp.observed_tick == 36178
    assert tp.ability_name == "item_tpscroll"
    assert tp.ability_handle == 16646358
    assert tp.target_handle is None
    assert tp.reported_start == pytest.approx((22349.65088, 11466.69238))
    assert tp.planned_destination == pytest.approx((9266.63867, 18078.52185))
    assert tp.creation_time_s == 1216.5
    assert tp.channel_time_s == 5
    assert tp.elapsed_s == pytest.approx(3.3)
    assert tp.remaining_s == pytest.approx(1.7)
    assert _hero(match, 36177, 4).teleport is None
    with pytest.raises(FrozenInstanceError):
        tp.remaining_s = 0  # type: ignore[misc]

    repeated = _hero(match, 27340, 3).teleport
    assert repeated and (repeated.first_observed_tick, repeated.observed_tick) == (27312, 27340)
    assert repeated.elapsed_s == pytest.approx(28 / 30)
    assert _hero(match, 27342, 3).teleport is None


def _check_active_modifiers(match: gem.ParsedMatch) -> None:
    def instances(tick: int, pid: int, name: str) -> list[gem.ActiveModifier]:
        modifiers = _hero(match, tick, pid).active_modifiers
        assert modifiers is not None
        return [m for m in modifiers if m.name == name]

    # Sign-on row 939 already contains this future instance.
    tango = "modifier_tango_heal"
    assert not instances(25986, 0, tango)
    assert not instances(26853, 0, tango)
    assert instances(26854, 0, tango)[0].serial_num == 1591
    assert not instances(27334, 0, tango)

    # Row 289 moves to Winter Wyvern without removing Dark Willow explicitly.
    smoke = "modifier_smoke_of_deceit"
    assert instances(23187, 8, smoke)[0].serial_num == 533
    assert not instances(23188, 8, smoke)
    spear = "modifier_huskar_burning_spear_debuff"
    for tick, stacks in [(24400, 1), (24451, 1), (24452, 2), (24592, 3)]:
        (debuff,) = instances(tick, 2, spear)
        assert (debuff.first_observed_tick, debuff.serial_num) == (24400, 824)
        assert debuff.stack_count == stacks
        assert debuff.caster_player_id == 6
    copies = instances(32566, 1, "modifier_abyssal_underlord_atrophy_aura_creep_buff")
    assert len(copies) == len({m.serial_num for m in copies}) == 10
    assert instances(35724, 9, "modifier_stunned")[0].observed_tick == 35724
    assert not instances(35754, 9, "modifier_stunned")


def _check_respawn_and_buyback(match: gem.ParsedMatch) -> None:
    # Lifestealer dies between dense samples. Expiry precedes observed revival.
    before, death, expired, revived = [_hero(match, t, 4) for t in (26435, 26436, 26797, 26800)]
    assert before.respawn and before.respawn.deadline_s == before.respawn.remaining_s == 0
    assert before.alive and death.alive and before.sample_tick == death.sample_tick
    assert death.respawn == gem.HeroTimer(903.800048828125, pytest.approx(12, abs=0.001), 26436, 0)
    assert expired.respawn == gem.HeroTimer(903.800048828125, 0, 26436, 361)
    assert revived.respawn == gem.HeroTimer(-1, 0, 26800, 0)

    # Bounty Hunter buys back. The engine leaves the previous deadline in place.
    dead, bought, later = [_hero(match, t, 3) for t in (56575, 56576, 56577)]
    assert dead.respawn and dead.respawn.remaining_s == pytest.approx(23.3, abs=0.001)
    assert bought.respawn == gem.HeroTimer(dead.respawn.deadline_s, 0, 56576, 0)
    assert dead.buyback_cooldown and dead.buyback_cooldown.remaining_s == 0
    assert bought.buyback_cooldown == gem.HeroTimer(2376.466796875, pytest.approx(480), 56576, 0)
    assert later.buyback_cooldown == gem.HeroTimer(
        2376.466796875, pytest.approx(479.9668), 56576, 1
    )
    assert _hero(match, 70977, 3).buyback_cooldown == gem.HeroTimer(2376.466796875, 0, 56576, 14401)
    second = _hero(match, 84214, 3).buyback_cooldown
    assert second and second.observed_tick == 84214 and second.remaining_s == pytest.approx(480)


@pytest.mark.integration
@pytest.mark.slow
def test_hero_timers_freeze_during_pause(performance_baseline_replay_path: Path) -> None:
    match = gem.parse(performance_baseline_replay_path, state=StateConfig.from_layers("heroes"))
    for pid, field, observed in [(8, "respawn", 96926), (3, "buyback_cooldown", 89434)]:
        start, end, after = [getattr(_hero(match, t, pid), field) for t in (98223, 98385, 98386)]
        assert start.observed_tick == end.observed_tick == observed
        assert start.remaining_s == end.remaining_s > 0
        assert end.age_ticks - start.age_ticks == 162
        assert after.remaining_s == pytest.approx(end.remaining_s - 1 / 30)


def _cooldown(match: gem.ParsedMatch, tick: int, pid: int, name: str) -> gem.Cooldown:
    hero = match.at(tick=tick).player(pid)
    assert hero
    return next(cd for cd in hero.cooldowns if cd.name == name)


def _check_courier_transfers(match: gem.ParsedMatch) -> None:
    def carried(tick: int) -> gem.CourierInventory:
        c = next(c for c in match.at(tick=tick).couriers if c.handle == 8110598)
        assert c.owner_player_id == 9 and c.inventory
        return c.inventory

    def hero_slot(tick: int) -> int | None:
        hero = match.at(tick=tick).player(9)
        assert hero and hero.inventory
        return next((i.slot for i in hero.inventory.items if i.handle == 5096464), None)

    ward = gem.CourierItem(0, 5096464, "item_ward_sentry", 1, 0)
    assert hero_slot(23075) == 9 and not carried(23075).items
    assert hero_slot(23076) is None and carried(23076).items == (ward,)
    assert hero_slot(25185) is None and ward in carried(25185).items
    assert hero_slot(25186) == 7 and carried(25186) == gem.CourierInventory(25186, 0, (), ())
    assert carried(33916).items[-1] == gem.CourierItem(4, 1099454, "item_ward_dispenser", 1, 1)


@pytest.mark.integration
@pytest.mark.slow
def test_world_state_matches_full_replay_timelines() -> None:
    path = _FIXTURES / "opendota" / "8974053011.dem"
    if not path.is_file():
        pytest.skip(f"Local replay fixture unavailable: {path.name}")

    match = gem.parse(path, state=True)
    assert match.game_clock is not None
    (copy,) = [u for u in match.at(tick=38426).units if u.handle == 16402686]
    assert copy.kind == "illusion" and copy.unit_name is None
    assert copy.class_name == "CDOTA_Unit_Hero_Life_Stealer"
    assert copy.owner_player_id == 7 and copy.replicated_hero_handle == 12633575
    assert copy.illusion_caster_handle == 12633575
    _check_courier_transfers(match)
    _check_buildings(match)
    # Legacy glyph resets are observable later than the triggering tower death.
    assert match.at(tick=1).glyph(2) is None
    before = match.at(tick=36458).glyph(2)
    after = match.at(tick=36488).glyph(2)
    assert before and after
    assert before.charges is before.active_end_s is None
    assert before.last_use_tick == after.last_use_tick == 34264
    assert before.cooldown_end_s == pytest.approx(1452.70007)
    assert after.cooldown_end_s == pytest.approx(1226.86670)
    assert after.observed_tick == 36488
    # The recorded 7 s duration ends on the next observed packet here.
    for tick, active in [(77665, False), (77666, True), (77876, True), (77877, False)]:
        fort = match.at(tick=tick).building("dota_goodguys_fort")
        assert fort and fort.glyph_active is active
        assert fort.glyph_applied_tick == (77666 if active else None)
    assert match.at(300.0) == match.at("05:00")

    for ts in ("-00:30", "00:00", "05:00", "15:00", "25:00"):
        state = match.at(ts)
        expected_tick = match.game_clock.tick_at_timestamp(ts)
        assert expected_tick is not None
        assert state.tick == expected_tick
        assert state.game_time_str == match.game_clock.format_tick(expected_tick)
        assert len(state.heroes) == 10

        for hero in state.heroes:
            pp = match.players[hero.player_id]
            assert hero.hero_name == pp.hero_name
            assert hero.sample_tick <= state.tick
            assert hero.sample_age_ticks == state.tick - hero.sample_tick
            assert hero.sample_age_ticks <= 35
            assert isinstance(hero.inventory, gem.HeroInventory)
            assert hero.inventory.observed_tick <= state.tick
            assert hero.inventory.age_ticks == state.tick - hero.inventory.observed_tick
            assert hero.inventory.unknown_slots == ()
            assert hero.radiant_visibility == hero_visibility_at(
                match, player_id=hero.player_id, observing_team=2, tick=state.tick
            )
            assert hero.dire_visibility == hero_visibility_at(
                match, player_id=hero.player_id, observing_team=3, tick=state.tick
            )
            if hero.sample_tick in pp.times:
                for ability_name, lvl in hero.ability_levels.items():
                    assert lvl == ability_level_at_tick(pp, ability_name, hero.sample_tick)

        expected_active_wards = [
            w
            for w in match.wards
            if w.tick <= state.tick
            and (
                (w.killed_tick is None or state.tick < w.killed_tick)
                and (w.expires_tick is None or state.tick < w.expires_tick)
            )
        ]
        assert len(state.wards) == len(expected_active_wards)

        expected_active_runes = [
            r
            for r in match.runes
            if r.spawn_tick <= state.tick and (r.end_tick is None or state.tick < r.end_tick)
        ]
        assert len(state.runes) == len(expected_active_runes)

    _check_respawn_and_buyback(match)
    _check_active_modifiers(match)
    _check_teleports(match)

    # A 1,076-tick pause does not consume the observed TP cooldown.
    tp = _cooldown(match, 20715, 0, "item_tpscroll")
    paused = _cooldown(match, 21790, 0, "item_tpscroll")
    assert paused.remaining_s == tp.remaining_s == pytest.approx(70.50045)
    assert paused.observed_tick == tp.observed_tick == 20714
    assert paused.age_ticks == 1076
    assert _cooldown(match, 21792, 0, "item_tpscroll").remaining_s == pytest.approx(70.40045)

    bkb = "item_black_king_bar"
    assert _cooldown(match, 75351, 6, bkb).remaining_s == 0
    used = _cooldown(match, 75355, 6, bkb)
    assert used == gem.Cooldown("item", 1, 9570567, bkb, 95, pytest.approx(95.0029), 75352, 3)
    assert _cooldown(match, 75356, 6, bkb).remaining_s == pytest.approx(94.9)
    assert _cooldown(match, 78205, 6, bkb).remaining_s == 0

    # The same Ghost Scepter moves from stash to main between two dense samples.
    before, at, after = [match.at(tick=t).player(1) for t in (67627, 67628, 67629)]
    assert before and at and after
    assert before.sample_tick == at.sample_tick == after.sample_tick < 67628
    assert before.inventory and at.inventory and after.inventory
    ghost = next(i for i in before.inventory.items if i.name == "item_ghost")
    assert (ghost.slot, ghost.location) == (9, "stash")
    assert at.inventory.observed_tick == after.inventory.observed_tick == 67628
    assert at.inventory.items == after.inventory.items
    assert [(i.slot, i.location) for i in at.inventory.items if i.handle == ghost.handle] == [
        (2, "main")
    ]


@pytest.mark.parametrize(
    ("slot", "location"),
    [
        (0, "main"),
        (5, "main"),
        (6, "backpack"),
        (8, "backpack"),
        (9, "stash"),
        (14, "stash"),
        (15, "tp"),
        (16, "neutral"),
    ],
)
def test_inventory_slot_areas(slot: int, location: str) -> None:
    item = gem.InventoryItem(slot, 123, None, None, None)
    assert item.location == location
    with pytest.raises(FrozenInstanceError):
        item.charges = 0  # type: ignore[misc]


@pytest.mark.integration
@pytest.mark.slow
def test_inventory_changes_between_samples_on_742(short_replay_path: Path) -> None:
    match = gem.parse(short_replay_path, state=StateConfig.from_layers("heroes"))

    opening = _hero(match, 40384, 7)
    assert opening.active_modifiers is not None
    teleport = next(m for m in opening.active_modifiers if m.name == "modifier_teleporting")
    assert isinstance(teleport, gem.ActiveModifier)
    assert teleport.parent_handle == teleport.caster_handle == 442771
    assert teleport.first_observed_tick == teleport.observed_tick == 40298
    assert teleport.duration_s == 3.0
    assert teleport.ability_name == "item_tpscroll"
    assert opening.teleport and opening.teleport.remaining_s == pytest.approx(0.1, abs=0.001)
    # Invoker's incoming marker is on a moving creep outside the heroes layer.
    assert _hero(match, 61930, 6).teleport is None
    for tick in (61929, 61840):
        channel = _hero(match, tick, 6).teleport
        assert channel and channel.target_handle == 5639108
        assert channel.planned_destination == pytest.approx((10904.9072, 20087.7688))
    assert _hero(match, 61839, 6).teleport is None

    def items(tick: int) -> dict[int, gem.InventoryItem]:
        hero = match.at(tick=tick).player(0)
        assert hero and hero.inventory
        return {item.slot: item for item in hero.inventory.items}

    before, turn, after = [_hero(match, tick, 5) for tick in (24103, 24104, 24115)]
    assert before.sample_tick == turn.sample_tick == after.sample_tick
    assert before.facing and before.facing.yaw_degrees != 187.03125
    assert turn.facing == gem.HeroFacing(187.03125, 24104, 0)
    assert after.facing == gem.HeroFacing(187.03125, 24104, 11)

    # The first pre-horn cast starts and expires on packet boundaries.
    wolves = "lycan_summon_wolves"
    assert not any(cd.name == wolves for h in match.at(tick=24093).heroes for cd in h.cooldowns)
    assert _cooldown(match, 24113, 5, wolves).remaining_s == 0
    cast = _cooldown(match, 24115, 5, wolves)
    assert (cast.kind, cast.slot, cast.remaining_s) == ("ability", 0, 30)
    assert (cast.observed_tick, cast.age_ticks) == (24114, 1)
    assert _cooldown(match, 24116, 5, wolves).remaining_s == pytest.approx(29.9)
    assert _cooldown(match, 25013, 5, wolves).remaining_s > 0
    assert _cooldown(match, 25014, 5, wolves).remaining_s == 0

    smoke = items(59733)[5]
    assert smoke.name == "item_smoke_of_deceit"
    assert items(59734)[8].handle == smoke.handle
    moved = _cooldown(match, 59734, 0, "item_smoke_of_deceit")
    assert (moved.slot, moved.handle, moved.observed_tick) == (8, smoke.handle, 59734)
    assert items(70775)[8].handle == smoke.handle
    assert smoke.handle not in {item.handle for item in items(70776).values()}

    ward_before, ward_after = items(71407)[1], items(71408)[1]
    assert ward_before.name == "item_ward_dispenser"
    assert ward_before.handle == ward_after.handle
    assert ward_before.charges == ward_after.charges == 1
    assert (ward_before.secondary_charges, ward_after.secondary_charges) == (2, 1)
    assert items(71865)[15].charges == 3
    assert items(71866)[15].charges == 4
    assert match.post_game_tick is not None
    assert items(match.post_game_tick)[15].name == "item_tpscroll"
    assert items(match.post_game_tick)[16].location == "neutral"
    for hero in match.at(tick=match.post_game_tick).heroes:
        assert hero.inventory
        assert {i.slot: i.name for i in hero.inventory.items} == match.players[
            hero.player_id
        ].final_items


def test_courier_unknown_readings_are_distinct_from_zero() -> None:
    from gem.results.state import _materialize_courier

    sample = (2, 4, False, None, 10, 15, 16389)
    unknown = _materialize_courier((*sample, None, None, None), 25)
    assert unknown.status_tick is unknown.status_age_ticks is None
    assert unknown.hp is unknown.alive is unknown.inventory is None
    cargo = (18, [(6, 42, None, 0, None)], [1, 2])
    status = (21, 0, 0, 6, 1)
    courier = _materialize_courier((*sample, status, cargo, None), 25)
    assert courier.owner_player_id == courier.hp == 0
    assert courier.alive is False
    assert (courier.status_tick, courier.status_age_ticks) == (21, 4)
    assert courier.inventory == gem.CourierInventory(
        18, 7, (gem.CourierItem(6, 42, None, 0, None),), (1, 2)
    )


@pytest.mark.integration
@pytest.mark.slow
def test_courier_only_layer_tracks_damage_death_and_return(short_replay_path: Path) -> None:
    match = gem.parse(short_replay_path, state=StateConfig.from_layers("couriers"))

    def courier(tick: int) -> CourierState:
        state = match.at(tick=tick)
        assert not state.heroes
        return next(c for c in state.couriers if c.handle == 3737030)

    assert not any(c.handle == 3737030 for c in match.at(tick=24049).couriers)
    assert courier(24050).owner_player_id == 3
    assert match.courier_deaths[0].tick == 28252
    tango = gem.CourierItem(0, 15124210, "item_tango", 3, 0)
    for tick, hp, life, observed in [
        (28251, 3, 0, 28224),
        (28252, 0, 1, 28252),
        (28292, 0, 2, 28292),
        (29751, 0, 2, 28292),
        (29752, 8, 0, 29752),
    ]:
        c = courier(tick)
        assert (c.hp, c.max_hp, c.life_state, c.alive) == (hp, 8, life, life == 0)
        assert (c.status_tick, c.status_age_ticks) == (observed, tick - observed)
        assert c.inventory == gem.CourierInventory(27244, tick - 27244, (tango,), ())
    assert courier(28251).sample_tick == courier(28252).sample_tick < 28252
    assert courier(31016).inventory == gem.CourierInventory(31016, 0, (), ())
    recipe = next(c for c in match.at(tick=29126).couriers if c.handle == 9355609)
    assert recipe.inventory and recipe.inventory.items[-1] == gem.CourierItem(
        6, 133163, "item_recipe_wraith_band", 0, 0
    )


@pytest.mark.integration
@pytest.mark.slow
def test_buildings_only_follow_ancient_and_postgame_recovery(short_replay_path: Path) -> None:
    match = gem.parse(short_replay_path, state=StateConfig.from_layers("buildings"))
    opening = match.at("00:00")
    assert opening.layers == {"buildings"}
    assert not (opening.heroes or opening.wards or opening.runes or opening.couriers)
    assert len(opening.buildings) == len({b.name for b in opening.buildings}) == 40
    assert opening.building("npc_dota_lantern") is None
    _check_protection(match)
    mid = opening.building("dota_goodguys_tower1_mid")
    assert mid and mid.position == (15150, 15152)
    for tick, hp, life in [(72239, 4500, 0), (72240, 0, 0), (72242, 0, 0), (72244, 0, 2)]:
        fort = match.at(tick=tick).building("dota_goodguys_fort")
        assert fort and fort.kind == "ancient"
        assert (fort.health, fort.life_state) == (hp, life)
        assert fort.destroyed is (hp == 0)
        assert fort.destroyed_tick == (72240 if hp == 0 else None)
    for tick, hp in [(83064, 2200), (72242, 396), (72246, 397)]:
        rax = match.at(tick=tick).building("good_rax_melee_top")
        assert rax and (rax.kind, rax.barracks_type, rax.lane) == ("barracks", "melee", "top")
        assert (rax.health, rax.max_health) == (hp, 2200)


def _check_protection(match: gem.ParsedMatch) -> None:
    name = "dota_goodguys_tower2_bot"
    for tick, start in [(24048, None), (24502, 24502), (49494, None), (50068, 50068)]:
        b = match.at(tick=tick).building(name)
        assert b and b.backdoor_ability == "backdoor_protection"
        assert b.backdoor_active is (start is not None)
        assert b.backdoor_applied_tick == start
        assert b.protection_observed_tick == tick

    before = match.at(tick=34421)
    cast = match.at(tick=34422)
    ready = before.glyph(2)
    used = cast.glyph(2)
    assert isinstance(used, gem.GlyphState)
    assert ready and ready.charges == 1 and ready.last_use_tick is None
    assert used.charges == 0 and used.last_use_tick == 34422
    assert used.cooldown_end_s == ready.cooldown_end_s == pytest.approx(1444.03345)
    assert used.active_end_s == pytest.approx(1166.76672)
    assert cast.glyph(3) == before.glyph(3)
    assert sum(b.glyph_active is True for b in cast.buildings) == 19
    assert sum(b.backdoor_active is True for b in cast.buildings) == 30
    assert all(b.glyph_active is False for b in match.at(tick=34632).buildings)
    fort = cast.building("dota_goodguys_fort")
    assert fort and fort.backdoor_ability == "backdoor_protection_in_base"
    assert (fort.glyph_applied_tick, fort.backdoor_applied_tick) == (34422, 24502)
    assert fort.protection_observed_tick == 34422 and fort.observed_tick < 34422
    dead = match.at(tick=60144).building(name)
    assert dead and dead.destroyed and dead.backdoor_active is False
    assert dead.glyph_active is False
