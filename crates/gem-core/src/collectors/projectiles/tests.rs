use super::*;
use crate::collectors::{EntityCollectors, test_entities};
use crate::replay::{ReplayError, ReplayObserver};
use crate::world::StateConfig;

fn loc(handle: i32) -> Loc {
    Loc {
        handle: Some(handle),
        source_loc: Some(CMsgVector {
            x: Some(0.),
            y: Some(0.),
            ..Default::default()
        }),
        target_loc: Some(CMsgVector {
            x: Some(100.),
            y: Some(0.),
            ..Default::default()
        }),
        target: Some(7),
        move_speed: Some(300),
        launch_tick: Some(4),
        dodgeable: Some(true),
        ..Default::default()
    }
}

fn send(t: &mut Tracker, r: &Replay, id: u32, m: impl Message) {
    t.observe(r, id, &m.encode_to_vec()).unwrap();
}

#[test]
fn opt_in_and_decode_failures() {
    assert!(StateConfig::new().with_tracking_estimates().is_err());
    let cfg = StateConfig::try_from_layer_names(["projectiles"]).unwrap();
    let mut c = EntityCollectors::new([], 150);
    assert!(!c.wants_inner_message(518));
    c = c.with_state(cfg);
    assert!(!c.wants_inner_message(520));
    for id in [471, 472, 473, 518, 519, 571, 622] {
        assert!(c.wants_inner_message(id));
        assert!(
            matches!(c.on_inner_payload(&Replay::default(),id,&[0xff]),Err(ReplayError::Protobuf{type_id,..}) if type_id==id)
        );
        assert_eq!(decode(id, &[]).unwrap(), None);
    }
}

#[test]
fn pause_freezes_flight_without_backdating_or_extending_the_horizon() {
    let mut t = Tracker::new(true);
    let mut r = Replay::default();
    r.tick = 62;
    send(&mut t, &r, LOC, loc(0));
    t.packet_end(&r);
    r.tick = 65;
    send(
        &mut t,
        &r,
        DODGE,
        Dodge {
            entindex: Some(7),
            attacks_only: Some(false),
        },
    );
    r.clock.track_pause(true, Some(63), Some(0), r.tick);
    t.packet_end(&r);
    r.tick = 164;
    t.packet_end(&r);
    let mut prefix = t.history.clone();
    prefix.index(&r);
    r.tick = 165;
    r.clock.track_pause(false, None, Some(80), r.tick);
    t.packet_end(&r);
    r.tick = 180;
    let h = t.finish(&r);
    let at = |tick| h.at(tick, true).estimated_tracking.unwrap();
    assert!(at(61).is_empty());
    assert_eq!(at(62)[0].position, (16384., 16384.));
    assert_eq!(at(65), at(165));
    assert_eq!(at(171)[0].position, (16474., 16384.));
    assert!(at(172).is_empty());
    assert_eq!(h.at(65, true).events.len(), 1);
    assert!(h.at(62, false).estimated_tracking.is_none());
    assert_eq!(at(64)[0].position, (16404., 16384.));
    assert_eq!(at(65)[0].position, (16414., 16384.));
    assert_eq!(prefix.at(164, true), h.at(164, true));
    assert_eq!(at(164), at(65));
    assert!(h.at(181, true).estimated_tracking.unwrap().is_empty());
}

#[test]
fn order_reuse_and_separate_namespaces() {
    let mut t = Tracker::new(true);
    let mut r = Replay::default();
    let create = Create {
        handle: Some(0),
        origin: loc(0).source_loc,
        velocity: Some(CMsgVector2D {
            x: Some(30.),
            y: Some(0.),
        }),
        ..Default::default()
    };
    send(&mut t, &r, CREATE, create.clone());
    send(&mut t, &r, LOC, loc(0));
    send(&mut t, &r, LOC, loc(1));
    send(
        &mut t,
        &r,
        UPDATE,
        Update {
            handle: Some(0),
            control_point: Some(2),
            vector: None,
        },
    );
    t.packet_end(&r);
    r.tick = 2;
    send(&mut t, &r, END, End { handle: Some(0) });
    send(&mut t, &r, CREATE, create.clone());
    send(&mut t, &r, DESTROY, Destroy { handle: Some(0) });
    send(&mut t, &r, LOC, loc(1));
    t.packet_end(&r);
    r.tick = u32::MAX;
    let h = t.finish(&r);
    let before = h.at(1, true);
    assert_eq!(before.linear[0].estimated_position, Some((16385., 16384.)));
    assert_eq!(before.estimated_tracking.unwrap().len(), 2);
    let now = h.at(2, true);
    assert!(now.linear.is_empty());
    assert_eq!(
        now.events.iter().map(|e| e.id).collect::<Vec<_>>(),
        [4, 5, 6, 7]
    );
    let shots = now.estimated_tracking.unwrap();
    assert_eq!(shots.len(), 1);
    assert_eq!(shots[0].launch.id, 7);
}

#[test]
fn unsafe_geometry_never_generates_estimates() {
    let mut t = Tracker::new(true);
    let mut r = Replay::default();
    for (i, mut shot) in [loc(1), loc(2), loc(3), loc(4)].into_iter().enumerate() {
        match i {
            0 => shot.move_speed = Some(0),
            1 => shot.source_loc.as_mut().unwrap().x = Some(f32::MAX),
            2 => shot.source_loc.as_mut().unwrap().y = Some(f32::NAN),
            _ => shot.target_loc = shot.source_loc,
        }
        send(&mut t, &r, LOC, shot);
    }
    send(
        &mut t,
        &r,
        CREATE,
        Create {
            handle: Some(0),
            origin: loc(0).source_loc,
            velocity: Some(CMsgVector2D {
                x: Some(1.),
                y: Some(0.),
            }),
            acceleration: Some(CMsgVector2D {
                x: Some(4.),
                y: Some(0.),
            }),
            ..Default::default()
        },
    );
    t.packet_end(&r);
    r.tick = 10;
    let h = t.finish(&r);
    assert_eq!(h.at(0, true).events.len(), 5);
    let state = h.at(1, true);
    assert_eq!(state.linear[0].estimated_position, None);
    assert!(state.estimated_tracking.unwrap().is_empty());
    assert!(h.at(11, true).linear.is_empty());
}

#[test]
fn ability_resolution_waits_for_entity_deltas_and_checks_serial() {
    let mut r = test_entities::replay(&["Ability"], &["m_iHealth"]);
    let mut c = EntityCollectors::new([], 150)
        .with_state(StateConfig::try_from_layer_names(["projectiles"]).unwrap());
    for serial in [1, 2] {
        let shot = Shot {
            handle: Some(serial),
            ability: Some(3 | ((serial as u32) << 14)),
            ..Default::default()
        };
        c.on_inner_payload(&r, SHOT, &shot.encode_to_vec()).unwrap();
    }
    test_entities::message(&mut r, &mut c, 3, 2, 0, 1, &[7]);
    c.on_packet_end(&r);
    let state = c.finish_for_match(&r).projectiles.unwrap().at(0, false);
    let names: Vec<_> = state
        .events
        .iter()
        .map(|e| match &e.data {
            Evidence::Tracking(s) => s.ability_class.as_deref(),
            _ => panic!(),
        })
        .collect();
    assert_eq!(names, [Some("Ability"), None]);
}

#[test]
fn failed_packet_cannot_extend_the_observed_horizon() {
    let mut t = Tracker::new(false);
    let mut r = Replay::default();
    r.tick = 10;
    send(
        &mut t,
        &r,
        CREATE,
        Create {
            handle: Some(3),
            ..Default::default()
        },
    );
    t.packet_end(&r);
    r.tick = 12;
    send(&mut t, &r, DESTROY, Destroy { handle: Some(3) });
    let source = t.observe(&r, SHOT, &[0xff]).unwrap_err();
    r.parse_error = Some(ReplayError::Protobuf {
        layer: "inner",
        type_id: SHOT,
        source,
    });
    let h = t.finish(&r);
    assert_eq!(h.at(10, false).linear.len(), 1);
    assert_eq!(h.at(11, false), ProjectileState::default());
    assert_eq!(h.at(12, false), ProjectileState::default());
}

#[test]
fn tracking_requires_the_right_serial_and_uses_packet_end_coordinates() {
    let mut r = test_entities::replay(
        &["Unit"],
        &[
            "CBodyComponent.m_cellX",
            "CBodyComponent.m_cellY",
            "CBodyComponent.m_vecX",
            "CBodyComponent.m_vecY",
        ],
    );
    let cfg = StateConfig::try_from_layer_names(["projectiles"])
        .unwrap()
        .with_tracking_estimates()
        .unwrap();
    let mut c = EntityCollectors::new([], 150).with_state(cfg);
    c.on_schema(r.entity_manager.as_ref().unwrap().schema());
    test_entities::message(&mut r, &mut c, 3, 2, 0, 1, &[100, 100, 1, 2]);
    for (handle, target) in [(1, 4), (2, 4 | (1 << 14))] {
        let shot = Shot {
            handle: Some(handle),
            source: Some(3 | (1 << 14)),
            target: Some(target),
            move_speed: Some(300),
            ..Default::default()
        };
        c.on_inner_payload(&r, SHOT, &shot.encode_to_vec()).unwrap();
    }
    test_entities::message(&mut r, &mut c, 3, 0, 0, 1, &[100, 100, 11, 12]);
    test_entities::message(&mut r, &mut c, 4, 2, 0, 1, &[101, 100, 3, 4]);
    c.on_packet_end(&r);
    let state = c.finish_for_match(&r).projectiles.unwrap().at(0, true);
    assert_eq!(state.events.len(), 2);
    let estimates = state.estimated_tracking.unwrap();
    assert_eq!(estimates.len(), 1);
    assert_eq!(estimates[0].launch.id, 1);
    assert_eq!(estimates[0].origin, (12811., 12812.));
    assert_eq!(estimates[0].destination, (12931., 12804.));
    assert!(!estimates[0].source_before_delta);
}
