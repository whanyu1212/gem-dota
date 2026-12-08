//! Unit tests for `gem_core::post_parse` edge cases and invariants.

use std::collections::HashMap;
use std::sync::Arc;

use crate::collectors::{CombatNameUpdate, PlayerSnapshot, StartingItem};
use crate::state::combat_log::{CombatLogEntry, CombatLogSource, CombatLogType};
use crate::state::game_clock::GameClock;

use super::assembly::{assign_lane, build_lane_pos};
use super::combat::{
    MaxHeroHitTime, backfill_pre_horn_times, build_purchase_aggregates, interleave_and_aggregate,
    resolve_max_hero_hit,
};
use super::fights::{FightSnapshot, SnapshotLookup, detect_fights};
use super::smoke_vision::{NpcSnapshotIndex, SmokeExtractor, VisionModifierExtractor};

fn hero_entry(tick: u32, log_type: CombatLogType) -> CombatLogEntry {
    CombatLogEntry {
        tick,
        log_type,
        attacker_is_hero: true,
        target_is_hero: true,
        source: CombatLogSource::S2Direct,
        ..CombatLogEntry::default()
    }
}

#[test]
fn interleaves_starting_items_and_backfills_max_hero_hit() {
    let mut dmg = hero_entry(100, CombatLogType::Damage);
    dmg.attacker_name = Arc::from("npc_dota_hero_axe");
    dmg.target_name = Arc::from("npc_dota_hero_bane");
    dmg.inflictor_name = Arc::from("item_dagon");
    dmg.value = 350;
    dmg.timestamp_s = Some(80.6); // pre-horn: game_time_s is None

    let starting = vec![
        StartingItem {
            tick: 90,
            game_time_s: Some(-20),
            npc_name: "npc_dota_hero_axe".to_owned(),
            item_name: "item_tango".to_owned(),
            combat_log_index: 0,
            target_player_id: Some(0),
        },
        StartingItem {
            tick: 110,
            game_time_s: Some(-19),
            npc_name: "npc_dota_hero_axe".to_owned(),
            item_name: "item_recipe_magic_wand".to_owned(),
            combat_log_index: 1,
            target_player_id: Some(0),
        },
    ];
    let updates = vec![
        CombatNameUpdate {
            combat_log_index: 0,
            npc_name: "npc_dota_hero_axe".to_owned(),
            player_id: 0,
        },
        CombatNameUpdate {
            combat_log_index: 0,
            npc_name: "npc_dota_hero_bane".to_owned(),
            player_id: 5,
        },
    ];

    let mut smoke = SmokeExtractor::default();
    let mut vision = VisionModifierExtractor::default();
    let (mut entries, agg, _names) = interleave_and_aggregate(
        vec![dmg],
        starting,
        updates,
        vec![],
        &mut smoke,
        &mut vision,
    );

    // Order: starting[0], raw[0], starting[1].
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].value_name.as_ref(), "item_tango");
    assert_eq!(entries[1].log_type, CombatLogType::Damage);
    assert_eq!(entries[2].value_name.as_ref(), "item_recipe_magic_wand");

    // Pre-horn backfill: round(80.6) - 100 = 81 - 100 = -19.
    backfill_pre_horn_times(&mut entries, Some(100));
    assert_eq!(entries[1].game_time_s, Some(-19));

    let hit = resolve_max_hero_hit(
        agg.players[0].max_hero_hit.clone(),
        &entries,
        &GameClock::default(),
    )
    .expect("max_hero_hit recorded");
    assert_eq!(hit.time, MaxHeroHitTime::Int(-19));
    assert_eq!(hit.inflictor.as_deref(), Some("dagon"));
    assert_eq!(hit.value, 350);

    // Purchase aggregates keep recipes in `purchase` counts but drop them from filtered_log & times.
    let purchases = build_purchase_aggregates(
        &agg.players[0].purchase_log,
        &entries,
        &GameClock::default(),
    );
    assert_eq!(purchases.filtered_log, vec![0]);
    assert_eq!(purchases.purchase.get("tango"), Some(&1));
    assert_eq!(purchases.purchase.get("recipe_magic_wand"), Some(&1));
    assert!(
        !purchases
            .first_purchase_time
            .contains_key("recipe_magic_wand")
    );
    assert_eq!(purchases.first_purchase_time.get("tango"), Some(&-20));
}

#[test]
fn snapshot_binary_search_breaks_ties_to_first_sample() {
    let mk = |tick, x| PlayerSnapshot {
        tick,
        player_id: 0,
        npc_name: Arc::from("npc_dota_hero_axe"),
        team: 2,
        x: Some(x),
        y: Some(0.0),
        ..PlayerSnapshot::default()
    };
    let snaps = vec![mk(100, 1.0), mk(100, 2.0), mk(200, 3.0)];
    let idx = NpcSnapshotIndex::build(&snaps);
    // Equidistant between 100 and 200 -> first sample at tick 100 wins.
    assert_eq!(
        idx.snapshot_at_tick("npc_dota_hero_axe", 150).unwrap().x,
        Some(1.0)
    );
    // Duplicate ticks at 100 -> first sample at tick 100 wins.
    assert_eq!(
        idx.snapshot_at_tick("npc_dota_hero_axe", 100).unwrap().x,
        Some(1.0)
    );

    let fight_lookup = SnapshotLookup::new(vec![
        FightSnapshot {
            tick: 100,
            x: Some(1.0),
            y: Some(0.0),
            total_earned_xp: 10,
        },
        FightSnapshot {
            tick: 100,
            x: Some(2.0),
            y: Some(0.0),
            total_earned_xp: 20,
        },
        FightSnapshot {
            tick: 200,
            x: Some(3.0),
            y: Some(0.0),
            total_earned_xp: 30,
        },
    ]);
    assert_eq!(fight_lookup.nearest(150).unwrap().x, Some(1.0));
}

#[test]
fn overlapping_spatial_fights_route_events_via_sweep_cursor() {
    // Two simultaneous deaths >3000 units apart open two overlapping spatial fights.
    let mut d1 = hero_entry(1000, CombatLogType::Death);
    d1.target_name = Arc::from("npc_dota_hero_axe");
    let mut d2 = hero_entry(1010, CombatLogType::Death);
    d2.target_name = Arc::from("npc_dota_hero_bane");
    let mut dmg = hero_entry(1005, CombatLogType::Damage);
    dmg.attacker_name = Arc::from("npc_dota_hero_lion");
    dmg.target_name = Arc::from("npc_dota_hero_bane");
    dmg.value = 250;

    let hero_to_slot = HashMap::from([
        ("npc_dota_hero_axe".to_owned(), 0),
        ("npc_dota_hero_lion".to_owned(), 1),
        ("npc_dota_hero_bane".to_owned(), 5),
    ]);
    let slot_to_team = HashMap::from([(0, 2), (1, 2), (5, 3)]);
    let mut snaps: [Vec<FightSnapshot>; 10] = std::array::from_fn(|_| Vec::new());
    // Axe dies at (0, 0); Bane and Lion fight at (8000, 8000).
    snaps[0].push(FightSnapshot {
        tick: 1000,
        x: Some(0.0),
        y: Some(0.0),
        total_earned_xp: 100,
    });
    snaps[1].push(FightSnapshot {
        tick: 1005,
        x: Some(8000.0),
        y: Some(8000.0),
        total_earned_xp: 200,
    });
    snaps[5].push(FightSnapshot {
        tick: 1010,
        x: Some(8000.0),
        y: Some(8000.0),
        total_earned_xp: 300,
    });
    let lookups = snaps.map(SnapshotLookup::new);

    let fights = detect_fights(&[d1, dmg, d2], &hero_to_slot, &lookups, &slot_to_team);
    assert_eq!(fights.len(), 2);
    // Fight 0 is at (0, 0) (Axe died -> Dire kill); Lion is too far so 0 damage credited.
    assert_eq!(fights[0].dire_kills, 1);
    assert_eq!(fights[0].players[1].damage_dealt, 0);
    // Fight 1 is at (8000, 8000) (Bane died -> Radiant kill); Lion's 250 damage lands here.
    assert_eq!(fights[1].radiant_kills, 1);
    assert_eq!(fights[1].players[1].damage_dealt, 250);
    assert_eq!(fights[1].players[5].damage_taken, 250);
}

#[test]
fn lane_assignment_maps_radiant_bot_to_safe_lane() {
    // Cell (170, 80) -> col = 106 (>= 100) -> LANE_BOT -> Radiant ROLE_SAFE (1).
    let samples = vec![(60, 170.0 * 128.0, 80.0 * 128.0); 10];
    let lane_pos = build_lane_pos(&samples);
    let (lane, role, roaming) = assign_lane(&lane_pos, 2);
    assert_eq!((lane, role, roaming), (1, 1, false));
}

#[test]
fn detect_fights_breaks_equal_start_tick_ties_by_close_order() {
    // Fight A opens at tick 100 (start_tick clamped to 0), Fight B opens at tick 120
    // (also start_tick = 0) >3000 units away. Fight A gets another death at tick 200.
    // At tick 600, Fight B's cooldown expires first, so Fight B must precede Fight A.
    let mut d_a1 = hero_entry(100, CombatLogType::Death);
    d_a1.target_name = Arc::from("npc_dota_hero_axe");
    let mut d_b1 = hero_entry(120, CombatLogType::Death);
    d_b1.target_name = Arc::from("npc_dota_hero_bane");
    let mut d_a2 = hero_entry(200, CombatLogType::Death);
    d_a2.target_name = Arc::from("npc_dota_hero_lion");
    let mut d_later = hero_entry(600, CombatLogType::Death);
    d_later.target_name = Arc::from("npc_dota_hero_axe");

    let hero_to_slot = HashMap::from([
        ("npc_dota_hero_axe".to_owned(), 0),
        ("npc_dota_hero_lion".to_owned(), 1),
        ("npc_dota_hero_bane".to_owned(), 5),
    ]);
    let slot_to_team = HashMap::from([(0, 2), (1, 2), (5, 3)]);
    let mut snaps: [Vec<FightSnapshot>; 10] = std::array::from_fn(|_| Vec::new());
    snaps[0].push(FightSnapshot {
        tick: 100,
        x: Some(0.0),
        y: Some(0.0),
        total_earned_xp: 0,
    });
    snaps[1].push(FightSnapshot {
        tick: 200,
        x: Some(0.0),
        y: Some(0.0),
        total_earned_xp: 0,
    });
    snaps[5].push(FightSnapshot {
        tick: 120,
        x: Some(8000.0),
        y: Some(8000.0),
        total_earned_xp: 0,
    });
    let lookups = snaps.map(SnapshotLookup::new);

    let fights = detect_fights(
        &[d_a1, d_b1, d_a2, d_later],
        &hero_to_slot,
        &lookups,
        &slot_to_team,
    );
    assert_eq!(fights.len(), 2);
    // Fight B closed first (at tick 600), so it sorts before Fight A on start_tick=0 tie.
    assert_eq!(fights[0].first_death_tick, 120);
    assert_eq!(fights[1].first_death_tick, 100);
}

#[test]
fn vision_pending_removals_preserve_reinsertion_order() {
    let mk = |tick, is_add, target, caster| CombatLogEntry {
        tick,
        log_type: if is_add {
            CombatLogType::ModifierAdd
        } else {
            CombatLogType::ModifierRemove
        },
        inflictor_name: Arc::from("modifier_bounty_hunter_track"),
        target_name: Arc::from(target),
        attacker_name: Arc::from(caster),
        source: CombatLogSource::S2Direct,
        ..CombatLogEntry::default()
    };

    let mut ext = VisionModifierExtractor::default();
    // Key K1 (axe): two distinct casters, one unnamed ambiguous remove -> pending=[K1].
    ext.on_entry(&mk(10, true, "npc_dota_hero_axe", "npc_dota_hero_rubick"));
    ext.on_entry(&mk(
        20,
        true,
        "npc_dota_hero_axe",
        "npc_dota_hero_bounty_hunter",
    ));
    ext.on_entry(&mk(30, false, "npc_dota_hero_axe", ""));
    // Key K2 (bane): two unnamed-caster adds, one ambiguous remove -> pending=[K1, K2].
    ext.on_entry(&mk(40, true, "npc_dota_hero_bane", ""));
    ext.on_entry(&mk(50, true, "npc_dota_hero_bane", ""));
    ext.on_entry(&mk(60, false, "npc_dota_hero_bane", ""));
    // Resolve K1's pending removal by closing the bounty_hunter add uniquely.
    ext.on_entry(&mk(
        70,
        false,
        "npc_dota_hero_axe",
        "npc_dota_hero_bounty_hunter",
    ));
    // Re-open ambiguity on K1 -> Python dict re-insertion orders pending=[K2, K1].
    ext.on_entry(&mk(80, true, "npc_dota_hero_axe", ""));
    ext.on_entry(&mk(90, true, "npc_dota_hero_axe", ""));
    ext.on_entry(&mk(100, false, "npc_dota_hero_axe", ""));

    let index = NpcSnapshotIndex::build(&[]);
    let (_events, issues) = ext.finalize(&index, None);
    assert_eq!(issues.len(), 2);
    assert_eq!(issues[0].target_name, "npc_dota_hero_bane");
    assert_eq!(issues[1].target_name, "npc_dota_hero_axe");
}

#[test]
fn opendota_teamfights_consume_aegis_reincarnation() {
    use super::fights::detect_opendota_teamfights_from_intervals;
    use crate::collectors::IntervalSample;

    let hero_to_slot = HashMap::from([
        ("npc_dota_hero_axe".to_owned(), 0),
        ("npc_dota_hero_bane".to_owned(), 5),
        ("npc_dota_hero_lion".to_owned(), 6),
        ("npc_dota_hero_lina".to_owned(), 7),
    ]);
    let mk_death = |tick, gt, target, killer| {
        let mut e = hero_entry(tick, CombatLogType::Death);
        e.game_time_s = Some(gt);
        e.target_name = Arc::from(target);
        e.attacker_name = Arc::from(killer);
        e.damage_source_name = Arc::from(killer);
        e
    };
    // 3 real deaths + 1 Aegis reincarnation death for Axe (picked up at t=90).
    let log = vec![
        mk_death(3000, 100, "npc_dota_hero_axe", "npc_dota_hero_bane"),
        mk_death(3030, 101, "npc_dota_hero_axe", "npc_dota_hero_bane"),
        mk_death(3060, 102, "npc_dota_hero_bane", "npc_dota_hero_axe"),
        mk_death(3090, 103, "npc_dota_hero_lion", "npc_dota_hero_axe"),
    ];
    let intervals = vec![
        IntervalSample {
            tick: 2580,
            game_time_s: 86,
            player_id: 0,
            x: Some(1280.0),
            y: Some(2560.0),
            total_earned_xp: Some(1000),
            life_state: Some(0),
        },
        IntervalSample {
            tick: 3030,
            game_time_s: 101,
            player_id: 0,
            x: Some(1280.0),
            y: Some(2560.0),
            total_earned_xp: Some(1100),
            life_state: Some(0),
        },
        IntervalSample {
            tick: 3540,
            game_time_s: 118,
            player_id: 0,
            x: Some(1280.0),
            y: Some(2560.0),
            total_earned_xp: Some(1500),
            life_state: Some(0),
        },
    ];

    let tfs = detect_opendota_teamfights_from_intervals(
        &log,
        &hero_to_slot,
        &GameClock::default(),
        &intervals,
        &[(90, 0)],
    );
    assert_eq!(tfs.len(), 1);
    // First Axe death at t=100 was consumed by Aegis; fight starts at 101 - 15 = 86.
    assert_eq!(tfs[0].start, 86);
    assert_eq!(tfs[0].end, 118);
    assert_eq!(tfs[0].deaths, 3);
    assert_eq!(tfs[0].players[0].xp_start, Some(1000));
    assert_eq!(tfs[0].players[0].xp_end, Some(1500));
    assert_eq!(tfs[0].players[0].deaths, 1);
}

#[test]
fn non_hero_kills_and_assists_pair_same_tick_deaths() {
    use super::combat::{CombatHeroNames, credit_non_hero_kills, populate_assists_log};
    use crate::collectors::CounterRise;

    let mut names = CombatHeroNames::default();
    names.insert("npc_dota_hero_axe".to_owned(), 0);
    names.insert("npc_dota_hero_lion".to_owned(), 1);
    names.insert("npc_dota_hero_bane".to_owned(), 5);

    let mut tower_death = hero_entry(500, CombatLogType::Death);
    tower_death.attacker_is_hero = false;
    tower_death.attacker_name = Arc::from("npc_dota_goodguys_tower1_mid");
    tower_death.target_name = Arc::from("npc_dota_hero_bane");
    tower_death.game_time_s = Some(10);
    tower_death.assist_players = vec![1];

    let entries = vec![tower_death];
    let mut kills_logs: [Vec<usize>; 10] = std::array::from_fn(|_| Vec::new());
    let mut teams = [0i64; 10];
    teams[0] = 2;
    teams[1] = 2;
    teams[5] = 3;
    let kill_ticks = vec![CounterRise {
        tick: 500,
        player_id: 0,
        delta: 1,
    }];
    let death_ticks = vec![CounterRise {
        tick: 500,
        player_id: 5,
        delta: 1,
    }];
    let assist_ticks = vec![CounterRise {
        tick: 500,
        player_id: 1,
        delta: 1,
    }];

    credit_non_hero_kills(
        &mut kills_logs,
        &teams,
        &entries,
        &names,
        &kill_ticks,
        &death_ticks,
    );
    assert_eq!(kills_logs[0], vec![0]);

    let heroes: [String; 10] = std::array::from_fn(|_| String::new());
    let assists = populate_assists_log(
        &heroes,
        &teams,
        &entries,
        &names,
        &assist_ticks,
        &death_ticks,
        None,
        &GameClock::default(),
    );
    assert_eq!(assists[1].len(), 1);
    assert_eq!(assists[1][0].victim, "npc_dota_hero_bane");
    assert!(!assists[1][0].ambiguous);
}
