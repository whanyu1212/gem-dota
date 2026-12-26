//! Exercise real entity delta paths and inject packet-end visibility boundaries.
use super::*;
use crate::collectors::{
    EntityCollectors,
    test_entities::{message, replay},
};
use crate::replay::ReplayObserver;
use crate::world::{StateConfig, StateConfigError};

#[test]
fn capture_requires_explicit_consent_and_heroes() {
    assert!(!StateConfig::new().capture_vitals());
    let config = StateConfig::try_from_layer_names(["wards"]).unwrap();
    assert_eq!(config.with_vitals(), Err(StateConfigError::MissingHeroes));
    assert!(
        EntityCollectors::new([], 150)
            .with_state(StateConfig::new())
            .vitals
            .is_none()
    );
}

fn setup() -> (Replay, EntityCollectors) {
    let r = replay(
        &["CDOTA_Unit_Hero_Axe"],
        &["m_iHealth", "m_iMaxHealth", "m_flMana", "m_flMaxMana"],
    );
    let mut c =
        EntityCollectors::new([], 150).with_state(StateConfig::new().with_vitals().unwrap());
    c.on_schema(r.entity_manager.as_ref().unwrap().schema());
    (r, c)
}

fn packet(r: &Replay, c: &mut EntityCollectors, tick: u32, row: Option<usize>) {
    let hero = r.entity_manager.as_ref().unwrap().find(1).unwrap();
    let tracker = c.vitals.as_mut().unwrap();
    if !tracker.accept_packet(tick) {
        return;
    }
    let current = row.map(|index| {
        (
            Binding {
                hero: hero.handle(),
                resource: (4, index, 0),
            },
            hero,
        )
    });
    tracker.record_slot(0, tick, current);
    tracker.writes.clear();
}

#[test]
fn fog_and_reveal_within_one_tick_discard_retained_fields() {
    let (mut r, mut c) = setup();
    message(&mut r, &mut c, 1, 2, 0, 1, &[20, 100, 10, 50]);
    packet(&r, &mut c, 9, Some(0));
    message(&mut r, &mut c, 1, 0, 0, 1, &[70, 120, 45, 60]);
    packet(&r, &mut c, 10, None);
    packet(&r, &mut c, 10, Some(0));
    message(&mut r, &mut c, 1, 0, 0, 1, &[0]);
    packet(&r, &mut c, 11, Some(0));
    message(&mut r, &mut c, 1, 0, 0, 1, &[0]);
    packet(&r, &mut c, 12, Some(0));
    r.tick = 12;
    let h = c.finish_for_match(&r).vitals.unwrap();
    assert_eq!(h.at(3, 0, 8), None);
    assert_eq!(
        h.at(3, 0, 9),
        Some(HeroVitals {
            hp: Some((9, 20)),
            max_hp: Some((9, 100)),
            mana: Some((9, 10.)),
            max_mana: Some((9, 50.))
        })
    );
    assert_eq!(h.at(3, 0, 10), None);
    for tick in [11, 12] {
        assert_eq!(
            h.at(3, 0, tick),
            Some(HeroVitals {
                hp: Some((tick, 0)),
                ..Default::default()
            })
        );
    }
    assert_eq!(h.at(2, 0, 9), None);
    assert_eq!(h.at(3, 0, 13), None);
}

#[test]
fn same_tick_writes_survive_only_with_continuous_identity() {
    let (mut r, mut c) = setup();
    message(&mut r, &mut c, 1, 2, 0, 1, &[10, 100, 5]);
    packet(&r, &mut c, 1, Some(0));
    message(&mut r, &mut c, 1, 0, 0, 1, &[11]);
    packet(&r, &mut c, 1, Some(0));
    packet(&r, &mut c, 2, Some(1));
    message(&mut r, &mut c, 1, 0, 0, 1, &[12, 100]);
    packet(&r, &mut c, 3, Some(1));
    message(&mut r, &mut c, 1, 2, 0, 1, &[13]);
    packet(&r, &mut c, 4, Some(1));
    message(&mut r, &mut c, 1, 2, 0, 2, &[]);
    packet(&r, &mut c, 5, Some(1));
    let h = c.vitals.unwrap().finish(5);
    assert_eq!(
        h.at(3, 0, 1),
        Some(HeroVitals {
            hp: Some((1, 11)),
            max_hp: Some((1, 100)),
            mana: Some((1, 5.)),
            max_mana: None
        })
    );
    assert_eq!(h.at(3, 0, 2), None);
    assert_eq!(h.at(3, 0, 3).unwrap().max_hp, Some((3, 100)));
    assert_eq!(
        h.at(3, 0, 4),
        Some(HeroVitals {
            hp: Some((4, 13)),
            ..Default::default()
        })
    );
    assert_eq!(h.at(3, 0, 5), None);
}

#[test]
fn changing_layers_after_configuration_disables_capture() {
    let mut config = StateConfig::new().with_vitals().unwrap();
    config.layers = crate::world::StateLayers::WARDS;
    assert!(!config.capture_vitals());
}

#[test]
fn regressing_packets_cannot_backdate_or_carry_forward_writes() {
    let (mut r, mut c) = setup();
    message(&mut r, &mut c, 1, 2, 0, 1, &[10, 100]);
    packet(&r, &mut c, 10, Some(0));
    message(&mut r, &mut c, 1, 0, 0, 1, &[20]);
    packet(&r, &mut c, 20, Some(0));
    message(&mut r, &mut c, 1, 0, 0, 1, &[15]);
    packet(&r, &mut c, 15, None);
    packet(&r, &mut c, 16, Some(0));
    message(&mut r, &mut c, 1, 0, 0, 1, &[30]);
    packet(&r, &mut c, 30, Some(0));
    let h = c.vitals.unwrap().finish(30);
    assert_eq!(h.at(3, 0, 14).unwrap().hp, Some((10, 10)));
    assert_eq!(h.at(3, 0, 16), None);
    assert_eq!(h.at(3, 0, 20), None);
    assert_eq!(h.at(3, 0, 30).unwrap().hp, Some((30, 30)));
    assert_eq!(h.at(3, 0, 30).unwrap().max_hp, None);
}
