use std::sync::Arc;

use crate::collectors::{
    CourierSnapshot, HeroVisibilityEvent, PlayerSnapshot, Rune, RuneOutcome, VisibilityState,
    WardEvent, WardType,
};
use crate::state::game_clock::{ClockError, GameClock, GamePause};

use super::{StateConfig, StateConfigError, StateIndex, StateInputs, StateLayers, StateQueryError};

fn make_clock_with_pause() -> GameClock {
    GameClock {
        game_start_tick: Some(1000),
        pauses: vec![
            GamePause {
                start_tick: 1300, // 10s after horn
                end_tick: Some(1600),
            },
            GamePause {
                start_tick: 1900, // 20s after horn, unended
                end_tick: None,
            },
        ],
        ..Default::default()
    }
}

fn make_hero_snap(
    tick: u32,
    player_id: usize,
    hero: &str,
    hp: i64,
    pos: (f64, f64),
    life_state: i64,
    abilities: &[(&str, i64)],
) -> PlayerSnapshot {
    PlayerSnapshot {
        tick,
        player_id,
        npc_name: Arc::from(hero),
        team: if player_id < 5 { 2 } else { 3 },
        level: 6,
        xp: 2000,
        gold: 500,
        net_worth: 4000,
        lh: 40,
        dn: 5,
        hp,
        max_hp: 1000,
        mana: 300.0,
        max_mana: 450.0,
        x: Some(pos.0),
        y: Some(pos.1),
        total_earned_gold: 4500,
        total_earned_xp: 2200,
        life_state,
        ability_levels: abilities
            .iter()
            .map(|(name, lvl)| (Arc::from(*name), *lvl))
            .collect(),
        ..Default::default()
    }
}

#[test]
fn validates_state_config_layer_names() {
    let cfg = StateConfig::try_from_layer_names(["heroes", "wards", "heroes"]).unwrap();
    assert_eq!(cfg.layers, StateLayers::HEROES | StateLayers::WARDS);
    assert_eq!(cfg.layers.names(), vec!["heroes", "wards"]);

    assert_eq!(
        StateConfig::try_from_layer_names(Vec::<&str>::new()),
        Err(StateConfigError::EmptyLayers)
    );
    assert_eq!(
        StateConfig::try_from_layer_names(["heroes", "bogus"]),
        Err(StateConfigError::UnknownLayer("bogus".to_owned()))
    );
}

#[test]
fn hero_lookup_is_strictly_causal_and_tracks_visibility_and_abilities() {
    let snaps = vec![
        make_hero_snap(
            1000,
            0,
            "npc_dota_hero_axe",
            900,
            (100.0, 200.0),
            0,
            &[("axe_berserkers_call", 1)],
        ),
        make_hero_snap(
            1030,
            0,
            "npc_dota_hero_axe",
            700,
            (150.0, 250.0),
            0,
            &[("axe_berserkers_call", 1)],
        ),
        make_hero_snap(
            1060,
            0,
            "npc_dota_hero_axe",
            0,
            (150.0, 250.0),
            2,
            &[("axe_berserkers_call", 2)],
        ),
    ];
    let vis = vec![
        HeroVisibilityEvent {
            tick: 1010,
            player_id: 0,
            hero_name: Arc::from("npc_dota_hero_axe"),
            entity_index: 1,
            entity_serial: 1,
            radiant_state: VisibilityState::Visible,
            dire_state: VisibilityState::Hidden,
        },
        HeroVisibilityEvent {
            tick: 1050,
            player_id: 0,
            hero_name: Arc::from("npc_dota_hero_axe"),
            entity_index: 1,
            entity_serial: 1,
            radiant_state: VisibilityState::Visible,
            dire_state: VisibilityState::Visible,
        },
    ];

    let index = StateIndex::build(
        StateConfig::new(),
        make_clock_with_pause(),
        StateInputs {
            snapshots: &snaps,
            hero_visibility: &vis,
            ..Default::default()
        },
    );

    // Before first snapshot: causal lookup returns no hero.
    assert!(index.at_tick(999).heroes.is_empty());

    // Between 1000 and 1030: uses tick 1000, never peeks forward to 1030.
    let s1 = index.at_tick(1029);
    assert_eq!(s1.heroes.len(), 1);
    let axe = &s1.heroes[0];
    assert_eq!(axe.hp, 900);
    assert_eq!(axe.sample_tick, 1000);
    assert_eq!(axe.sample_age_ticks, 29);
    assert!(axe.alive);
    assert_eq!(axe.radiant_visibility, VisibilityState::Visible);
    assert_eq!(axe.dire_visibility, VisibilityState::Hidden);
    assert_eq!(
        axe.ability_levels,
        vec![(Arc::from("axe_berserkers_call"), 1)]
    );

    // At 1055: uses 1030 snapshot, 1050 visibility, still level 1.
    let s2 = index.at_tick(1055);
    let axe = &s2.heroes[0];
    assert_eq!(axe.hp, 700);
    assert_eq!(axe.sample_tick, 1030);
    assert_eq!(axe.sample_age_ticks, 25);
    assert_eq!(axe.dire_visibility, VisibilityState::Visible);
    assert_eq!(
        axe.ability_levels,
        vec![(Arc::from("axe_berserkers_call"), 1)]
    );

    // At 1060: dead and level 2 ability.
    let s3 = index.at_tick(1060);
    let axe = &s3.heroes[0];
    assert!(!axe.alive);
    assert_eq!(axe.life_state, 2);
    assert_eq!(
        axe.ability_levels,
        vec![(Arc::from("axe_berserkers_call"), 2)]
    );
}

#[test]
fn wards_and_runes_use_half_open_lifetimes_and_couriers_group_by_frame() {
    let wards = vec![
        WardEvent {
            tick: 1000,
            player_id: 4,
            placer: "npc_dota_hero_lion".to_owned(),
            placer_backfilled: false,
            ward_type: WardType::Observer,
            team: 2,
            x: Some(10.0),
            y: Some(20.0),
            expires_tick: Some(2000),
            killed_tick: Some(1500),
            killer: "npc_dota_hero_rubick".to_owned(),
            left_attacker: None,
            left_player_id: None,
        },
        WardEvent {
            tick: 1200,
            player_id: 9,
            placer: "npc_dota_hero_rubick".to_owned(),
            placer_backfilled: false,
            ward_type: WardType::Sentry,
            team: 3,
            x: Some(30.0),
            y: Some(40.0),
            expires_tick: None,
            killed_tick: None,
            killer: String::new(),
            left_attacker: None,
            left_player_id: None,
        },
    ];
    let runes = vec![Rune {
        spawn_tick: 1000,
        rune_type: 5,
        x: Some(0.0),
        y: Some(0.0),
        end_tick: Some(1200),
        outcome: RuneOutcome::PickedUp,
        player_id: Some(0),
        used_tick: None,
    }];
    let couriers = vec![
        CourierSnapshot {
            tick: 1000,
            team: 2,
            state: 0,
            flying: false,
            x: Some(-5000.0),
            y: Some(-5000.0),
        },
        CourierSnapshot {
            tick: 1000,
            team: 3,
            state: 1,
            flying: false,
            x: Some(5000.0),
            y: Some(5000.0),
        },
        CourierSnapshot {
            tick: 1150,
            team: 2,
            state: 3,
            flying: true,
            x: Some(100.0),
            y: Some(200.0),
        },
    ];

    let index = StateIndex::build(
        StateConfig::new(),
        make_clock_with_pause(),
        StateInputs {
            wards: &wards,
            runes: &runes,
            couriers: &couriers,
            ..Default::default()
        },
    );

    // Anonymous frames are queryable, but cannot supply stable courier IDs.
    for name in ["couriers", "courier_samples"] {
        assert!(
            index
                .export_page(name, 0, StateLayers::DEFAULT, false)
                .is_none()
        );
    }

    // At 1100: ward 1 active, rune active, courier frame 1000 (2 couriers, age 100).
    let s1 = index.at_tick(1100);
    assert_eq!(s1.wards.len(), 1);
    assert_eq!(s1.wards[0].age_ticks, 100);
    assert_eq!(s1.wards[0].placer.as_ref(), "npc_dota_hero_lion");
    assert_eq!(s1.runes.len(), 1);
    assert_eq!(s1.runes[0].age_ticks, 100);
    assert_eq!(s1.couriers.len(), 2);
    assert_eq!(s1.couriers[0].sample_tick, 1000);
    assert_eq!(s1.couriers[0].sample_age_ticks, 100);

    // At 1200: rune ended (half-open), ward 2 placed, courier frame 1150.
    let s2 = index.at_tick(1200);
    assert_eq!(s2.wards.len(), 2);
    assert!(s2.runes.is_empty());
    assert_eq!(s2.couriers.len(), 1);
    assert!(s2.couriers[0].flying);
    assert_eq!(s2.couriers[0].sample_age_ticks, 50);

    // At 1500: ward 1 killed (half-open), ward 2 still active.
    let s3 = index.at_tick(1500);
    assert_eq!(s3.wards.len(), 1);
    assert_eq!(s3.wards[0].ward_type, WardType::Sentry);
}

#[test]
fn timestamp_queries_respect_pauses_and_layer_subsetting() {
    let snaps = vec![make_hero_snap(
        1630,
        0,
        "npc_dota_hero_axe",
        850,
        (10.0, 20.0),
        0,
        &[],
    )];
    let wards = vec![WardEvent {
        tick: 1000,
        player_id: 4,
        placer: "npc_dota_hero_lion".to_owned(),
        placer_backfilled: false,
        ward_type: WardType::Observer,
        team: 2,
        x: Some(1.0),
        y: Some(2.0),
        expires_tick: None,
        killed_tick: None,
        killer: String::new(),
        left_attacker: None,
        left_player_id: None,
    }];

    let cfg = StateConfig::try_new(StateLayers::HEROES).unwrap();
    let index = StateIndex::build(
        cfg,
        make_clock_with_pause(),
        StateInputs {
            snapshots: &snaps,
            wards: &wards,
            ..Default::default()
        },
    );

    // 11s post-horn lands at tick 1630 because of the 300-tick pause at 1300..1600.
    let state = index.at_timestamp("00:11").unwrap();
    assert_eq!(state.tick, 1630);
    assert_eq!(index.resolve_timestamp("00:11"), Ok(state.tick));
    assert_eq!(index.resolve_seconds(11.0), Ok(state.tick));
    assert_eq!(state.game_time_str, "00:11");
    assert_eq!(state.heroes.len(), 1);
    assert!(state.wards.is_empty()); // wards layer disabled

    // Blocked by unended pause at 1900 (20s).
    assert_eq!(
        index.at_timestamp("00:21"),
        Err(StateQueryError::UnresolvedTime)
    );
    // Negative resolved tick, NaN, and infinity.
    assert_eq!(
        index.at_seconds(-100.0),
        Err(StateQueryError::TickOutOfRange(-2000))
    );
    assert_eq!(
        index.at_seconds(f64::NAN),
        Err(StateQueryError::Clock(ClockError::Nan))
    );
    assert_eq!(
        index.at_seconds(f64::INFINITY),
        Err(StateQueryError::Clock(ClockError::Overflow))
    );
    assert_eq!(
        index.at_seconds(f64::NEG_INFINITY),
        Err(StateQueryError::Clock(ClockError::Overflow))
    );
}

#[test]
fn merges_minute_snapshots_and_handles_out_of_order_and_duplicate_ticks() {
    // Out-of-order inputs: tick 100 -> tick 150 (same abilities) -> tick 120 (different abilities),
    // plus a minute snapshot at 1000 and duplicate-tick empty ability snapshot at 120.
    let snaps = vec![
        make_hero_snap(100, 0, "npc_dota_hero_axe", 900, (1.0, 2.0), 0, &[("a", 1)]),
        make_hero_snap(150, 0, "npc_dota_hero_axe", 800, (3.0, 4.0), 0, &[("a", 1)]),
        make_hero_snap(120, 0, "npc_dota_hero_axe", 850, (2.0, 3.0), 0, &[("b", 1)]),
        make_hero_snap(120, 0, "", 840, (2.5, 3.5), 0, &[]),
    ];
    let minute_snaps = vec![make_hero_snap(
        1000,
        0,
        "npc_dota_hero_axe",
        1000,
        (9.0, 9.0),
        0,
        &[("a", 2)],
    )];

    let index = StateIndex::build(
        StateConfig::new(),
        make_clock_with_pause(),
        StateInputs {
            snapshots: &snaps,
            minute_snapshots: &minute_snaps,
            ..Default::default()
        },
    );

    // At 120: duplicate-tick HP (840) wins, non-empty abilities [("b", 1)] preserved.
    let s120 = index.at_tick(120);
    assert_eq!(s120.heroes[0].hp, 840);
    assert_eq!(s120.heroes[0].ability_levels, vec![(Arc::from("b"), 1)]);

    // At 150: must reflect tick 150's [("a", 1)], not tick 120's [("b", 1)].
    let s150 = index.at_tick(150);
    assert_eq!(s150.heroes[0].hp, 800);
    assert_eq!(s150.heroes[0].ability_levels, vec![(Arc::from("a"), 1)]);

    // At 00:00 (tick 1000): minute snapshot is present with zero lag.
    let s0 = index.at_timestamp("00:00").unwrap();
    assert_eq!(s0.tick, 1000);
    assert_eq!(s0.heroes[0].sample_tick, 1000);
    assert_eq!(s0.heroes[0].sample_age_ticks, 0);
    assert_eq!(s0.heroes[0].ability_levels, vec![(Arc::from("a"), 2)]);
}

#[test]
fn hero_name_is_causal_across_swaps_and_empty_abilities_preserve_last_known() {
    let snaps = vec![
        make_hero_snap(
            100,
            0,
            "npc_dota_hero_axe",
            700,
            (1.0, 2.0),
            0,
            &[("axe_berserkers_call", 1)],
        ),
        // Later tick with unresolved empty ability levels should retain last known abilities.
        make_hero_snap(130, 0, "", 680, (2.0, 3.0), 0, &[]),
        // Pre-horn hero swap to Sven at tick 200.
        make_hero_snap(
            200,
            0,
            "npc_dota_hero_sven",
            720,
            (3.0, 4.0),
            0,
            &[("sven_storm_bolt", 1)],
        ),
    ];

    let index = StateIndex::build(
        StateConfig::new(),
        make_clock_with_pause(),
        StateInputs {
            snapshots: &snaps,
            ..Default::default()
        },
    );

    // Pre-swap tick 100 must see Axe, not future Sven.
    let s100 = index.at_tick(100);
    assert_eq!(s100.heroes[0].hero_name.as_ref(), "npc_dota_hero_axe");
    assert_eq!(
        s100.heroes[0].ability_levels,
        vec![(Arc::from("axe_berserkers_call"), 1)]
    );

    // Tick 130 with empty name & empty abilities carries forward Axe and its learned ability.
    let s130 = index.at_tick(130);
    assert_eq!(s130.heroes[0].hero_name.as_ref(), "npc_dota_hero_axe");
    assert_eq!(
        s130.heroes[0].ability_levels,
        vec![(Arc::from("axe_berserkers_call"), 1)]
    );

    // Post-swap tick 200 sees Sven and Sven's abilities.
    let s200 = index.at_tick(200);
    assert_eq!(s200.heroes[0].hero_name.as_ref(), "npc_dota_hero_sven");
    assert_eq!(
        s200.heroes[0].ability_levels,
        vec![(Arc::from("sven_storm_bolt"), 1)]
    );
}

#[test]
fn inventory_is_causal_across_samples_moves_and_observation_gaps() {
    use crate::collectors::{HeroInventory, InventoryHistory, InventoryItem};

    let hero = "npc_dota_hero_axe";
    let snap = |tick, name| make_hero_snap(tick, 0, name, 100, (0.0, 0.0), 0, &[]);
    let mut histories: Box<[InventoryHistory; 10]> = Box::default();
    let log = &mut histories[0];
    let mut inventory = HeroInventory {
        hero_name: hero.into(),
        ..Default::default()
    };
    log.observe(101, Some(&inventory));
    let mut item = InventoryItem {
        slot: 9,
        handle: 123,
        name: Some("item_ward_dispenser".into()),
        charges: Some(1),
        secondary_charges: Some(2),
    };
    inventory.items.push(item.clone());
    log.observe(102, Some(&inventory));
    inventory.items[0].slot = 6;
    log.observe(103, Some(&inventory));
    inventory.items[0].slot = 0;
    log.observe(103, Some(&inventory));
    log.observe(104, Some(&inventory));
    inventory.items[0].charges = Some(0);
    log.observe(105, Some(&inventory));
    inventory.items[0].secondary_charges = Some(1);
    log.observe(106, Some(&inventory));
    inventory.items.clear();
    log.observe(107, Some(&inventory));
    log.observe(108, None);
    log.observe(109, Some(&inventory));
    log.observe(109, None);
    log.observe(109, Some(&inventory));
    log.observe(100, None); // A regressing tick cannot backdate a live table.

    let index = StateIndex::build(
        StateConfig::new(),
        GameClock::default(),
        StateInputs {
            snapshots: &[snap(100, hero), snap(110, "npc_dota_hero_lina")],
            minute_snapshots: &[snap(104, hero)],
            ..Default::default()
        },
    )
    .with_inventories(Some(histories));
    let at = |tick| index.at_tick(tick).heroes.remove(0).inventory;
    assert_eq!(at(100), None);
    assert_eq!(at(101), Some((101, inventory.clone())));
    assert_eq!(at(102).unwrap().1.items, [item.clone()]);
    item.slot = 0;
    assert_eq!(at(103).unwrap().1.items, [item.clone()]);
    assert_eq!(at(104), at(103));
    item.charges = Some(0);
    assert_eq!(at(105).unwrap().1.items, [item.clone()]);
    item.secondary_charges = Some(1);
    assert_eq!(at(106).unwrap().1.items, [item]);
    assert_eq!(at(107), Some((107, inventory.clone())));
    assert_eq!(at(108), None);
    assert_eq!(at(109), Some((109, inventory)));
    assert_eq!(at(110), None);
}
