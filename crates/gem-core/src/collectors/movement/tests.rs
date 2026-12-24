use super::*;
use crate::world::{StateConfig, StateConfigError};

#[test]
fn rate_requires_a_mobile_layer_and_stays_opt_in() {
    assert_eq!(StateConfig::new().movement_hz(), None);
    for hz in [0, 4, 31, 255] {
        assert_eq!(
            StateConfig::new().with_movement(hz),
            Err(StateConfigError::InvalidMovementRate)
        );
    }
    for hz in 5..=30 {
        for layer in [StateLayers::HEROES, StateLayers::COURIERS] {
            let config = StateConfig::try_new(layer)
                .unwrap()
                .with_movement(hz)
                .unwrap();
            assert_eq!(config.movement_hz(), Some(hz));
        }
    }
    assert_eq!(
        StateConfig::try_new(StateLayers::UNITS)
            .unwrap()
            .with_movement(15),
        Err(StateConfigError::MissingMovementLayer)
    );
}

#[test]
fn fractional_schedule_uses_actual_packets_without_drift_or_backfill() {
    let mut tracker = MovementTracker::new(7, StateLayers::HEROES);
    for t in (0..=30).step_by(2) {
        tracker.due(t);
    }
    assert_eq!(tracker.history.ticks, [0, 6, 10, 14, 18, 22, 26, 30]);
    assert!(tracker.due(30));
    assert!(tracker.due(101));
    assert_eq!(tracker.history.sample_at(100), 30);
    assert_eq!(tracker.history.ticks.len(), 9);
    let mut full = MovementTracker::new(30, StateLayers::COURIERS);
    for t in [0, 1, 2, 3, u32::MAX] {
        assert!(full.due(t));
    }
    assert_eq!(full.history.sample_at(4), 3);
}

#[test]
fn changes_wait_for_the_selected_packet_and_keep_their_original_tick() {
    let mut track = Track::default();
    track.observe(2, false, 1, None, (1., 2.));
    track.observe(4, false, 1, None, (5., 6.));
    track.observe(6, true, 1, None, (5., 6.));
    track.observe(12, true, 1, None, (5., 6.));
    assert!(track.at(1, 0, None).is_none());
    assert_eq!(
        track.at(5, 0, None),
        Some(Movement {
            handle: 1,
            position: (1., 2.),
            sample_tick: 2,
            position_tick: 2
        })
    );
    assert_eq!(
        track.at(13, 12, None),
        Some(Movement {
            handle: 1,
            position: (5., 6.),
            sample_tick: 12,
            position_tick: 4
        })
    );
    assert_eq!(track.segments[0].points.len(), 2);
    track.observe(14, false, 1, None, (7., 8.));
    track.observe(16, false, 1, None, (5., 6.));
    track.observe(18, true, 1, None, (5., 6.));
    assert_eq!(track.at(17, 12, None).unwrap().position_tick, 4);
    assert_eq!(track.at(18, 18, None).unwrap().position_tick, 16);
}

#[test]
fn rebinding_and_life_gaps_interrupt_even_unscheduled_samples() {
    let mut track = Track::default();
    let name: Arc<str> = "axe".into();
    track.observe(1, false, 1, Some(&name), (1., 2.));
    track.observe(2, false, 1, Some(&name), (7., 8.));
    track.close(3);
    track.observe(4, false, 1, Some(&name), (1., 2.));
    track.observe(5, false, 16385, Some(&name), (3., 4.));
    track.observe(5, false, 16385, Some(&name), (5., 6.));
    assert!(track.at(3, 0, Some("axe")).is_none());
    assert!(track.at(4, 0, Some("lina")).is_none());
    assert_eq!(track.at(4, 0, Some("axe")).unwrap().position_tick, 4);
    assert_eq!(
        track.at(5, 0, Some("axe")),
        Some(Movement {
            handle: 16385,
            position: (5., 6.),
            sample_tick: 5,
            position_tick: 5
        })
    );
}

use crate::collectors::{
    EntityCollectors,
    test_entities::{message, replay},
};
use crate::replay::{Replay, ReplayObserver};

fn setup() -> (Replay, EntityCollectors) {
    let r = replay(
        &[
            "CDOTA_Unit_Courier",
            "CDOTAPlayerController",
            "CDOTA_Unit_Hero_Axe",
        ],
        &[
            "m_lifeState",
            "CBodyComponent.m_cellX",
            "CBodyComponent.m_cellY",
            "CBodyComponent.m_vecX",
            "CBodyComponent.m_vecY",
            "m_nPlayerID",
            "m_hAssignedHero",
        ],
    );
    let mut c =
        EntityCollectors::new([], 150).with_state(StateConfig::new().with_movement(5).unwrap());
    c.on_schema(r.entity_manager.as_ref().unwrap().schema());
    (r, c)
}

#[test]
fn replacement_at_skipped_tick_starts_new_positions_even_with_identical_handles() {
    let (mut r, mut c) = setup();
    r.tick = 6;
    message(&mut r, &mut c, 1, 2, 1, 0, &[0, 0, 0, 0, 0, 0, 2]);
    for (tick, x) in [(6, 1), (8, 3)] {
        r.tick = tick;
        message(&mut r, &mut c, 2, 2, 2, 0, &[0, 1, 1, x, 2, 0]);
        message(&mut r, &mut c, 3, 2, 0, 0, &[0, 1, 1, x, 2, 0]);
        c.on_packet_end(&r);
    }
    let h = &c.movement.as_ref().unwrap().history;
    for (tick, x) in [(7, 129.), (9, 131.)] {
        let hero = h.hero_at(0, "npc_dota_hero_axe", tick).unwrap();
        let courier = h.courier_at(0, tick).unwrap();
        for movement in [hero, courier] {
            assert_eq!(movement.position, (x, 130.));
            assert_eq!(movement.sample_tick, tick - 1);
            assert_eq!(movement.position_tick, tick - 1);
        }
    }
    r.tick = 10;
    message(&mut r, &mut c, 2, 1, 2, 0, &[]);
    message(&mut r, &mut c, 3, 3, 0, 0, &[]);
    c.on_packet_end(&r);
    let h = &c.movement.as_ref().unwrap().history;
    assert!(h.hero_at(0, "npc_dota_hero_axe", 10).is_none());
    assert!(h.courier_at(0, 10).is_none());
}

#[test]
fn regression_empty_packets_and_slot_reset_do_not_advance_schedule() {
    let (mut r, mut c) = setup();
    for tick in [6, 4, 12, 14, 18] {
        r.tick = tick;
        if tick == 18 {
            r.entity_manager
                .as_mut()
                .unwrap()
                .on_server_info(&crate::proto::CsvcMsgServerInfo {
                    max_classes: Some(3),
                    ..Default::default()
                })
                .unwrap();
        } else if tick != 12 {
            message(
                &mut r,
                &mut c,
                3,
                if tick == 6 { 2 } else { 0 },
                0,
                0,
                &[0, 1, 1, tick, 2],
            );
        }
        c.on_packet_end(&r);
    }
    let h = &c.movement.as_ref().unwrap().history;
    assert_eq!(h.ticks, [6, 14]);
    assert_eq!(h.courier_at(0, 12).unwrap().sample_tick, 6);
    assert!(h.courier_at(0, 18).is_none());
}

#[test]
fn observations_use_visible_packets_and_never_fall_back_across_lifetimes() {
    let mut history = MovementHistory {
        ticks: vec![2, 8, 14, 20],
        ..Default::default()
    };
    let track = &mut history.heroes[3];
    let name = "axe".into();
    let handle = (7 << INDEX_BITS) | 5;
    track.observe(2, true, handle, Some(&name), (10., 20.));
    track.observe(8, true, handle, Some(&name), (10., 20.));
    track.observe(10, false, handle, Some(&name), (30., 40.));
    track.observe(14, true, handle, Some(&name), (30., 40.));
    track.close(16);
    track.observe(18, false, handle, Some(&name), (50., 60.));

    let sample = |start, through| history.hero_observation(3, (5, 7), start, through);
    assert_eq!(sample(4, 7), None);
    assert_eq!(sample(4, 8), Some((8, (10., 20.))));
    assert_eq!(sample(4, 13), Some((8, (10., 20.))));
    assert_eq!(sample(12, 14), Some((14, (30., 40.))));
    assert_eq!(sample(12, 16), None);
    assert_eq!(sample(12, 17), None);
    assert_eq!(sample(18, 18), Some((18, (50., 60.))));
    assert_eq!(history.hero_observation(3, (6, 7), 2, 8), None);
    assert_eq!(history.hero_observation(3, (5, 8), 2, 8), None);
    assert_eq!(history.hero_observation(4, (5, 7), 2, 8), None);
    assert_eq!(history.hero_observation(PLAYERS, (5, 7), 2, 8), None);
}
