use super::*;
use crate::binary::test_bits::Bits;
use crate::collectors::{
    EntityCollectors,
    test_entities::{message, replay},
};
use crate::proto::{
    CdotaModifierBuffTableEntry as Buff, CsvcMsgCreateStringTable, CsvcMsgServerInfo,
};
use crate::replay::{Replay, ReplayObserver};
use crate::state::string_table::TableEntry;
use prost::Message;

struct Fixture {
    r: Replay,
    c: EntityCollectors,
}

const HERO: u32 = 0;
const CONTROLLER: u32 = 1;
const CREEP: u32 = 2;
const LIVE: &[u32] = &[0, 2, 3, 51, 50];

impl Fixture {
    fn new() -> Self {
        let mut r = replay(
            &[
                "CDOTA_Unit_Hero_ChaosKnight",
                "CDOTAPlayerController",
                "CDOTA_BaseNPC_Creep_Lane",
            ],
            &[
                "m_lifeState",
                "m_iTeamNum",
                "m_hOwnerEntity",
                "m_iHealth",
                "m_iMaxHealth",
                "m_bIsClone",
                "m_nPlayerID",
                "m_hAssignedHero",
            ],
        );
        for (name, keys) in [
            ("ActiveModifiers", &["0"][..]),
            (
                "ModifierNames",
                &[
                    "modifier_illusion",
                    "modifier_dominated",
                    "modifier_unrelated",
                    "modifier_dazzle_nothl_projection_soul_clone",
                ][..],
            ),
        ] {
            let mut bits = Bits::default();
            for key in keys {
                bits.key(key);
                bits.put(0, 1);
            }
            r.string_tables
                .create(&CsvcMsgCreateStringTable {
                    name: Some(name.into()),
                    num_entries: Some(keys.len() as i32),
                    string_data: Some(bits.bytes),
                    ..Default::default()
                })
                .unwrap();
        }
        let mut c = EntityCollectors::new([], 1).with_unit_state();
        c.on_schema(r.entity_manager.as_ref().unwrap().schema());
        Self { r, c }
    }
    fn entity(&mut self, index: u32, command: u32, class: u32, serial: u32, values: &[u32]) {
        message(
            &mut self.r,
            &mut self.c,
            index,
            command,
            class,
            serial,
            values,
        );
    }
    fn packet(&mut self, tick: u32, markers: &[(u32, i32, i32)]) {
        self.r.tick = tick;
        let tables = &self.r.string_tables;
        let writes: Vec<_> = markers
            .iter()
            .map(|&(parent, kind, serial)| TableEntry {
                index: 0,
                key: "".into(),
                value: Buff {
                    parent: Some(parent),
                    modifier_class: Some(kind),
                    index: Some(1),
                    serial_num: Some(serial),
                    ..Default::default()
                }
                .encode_to_vec(),
            })
            .collect();
        self.c.on_string_table_update(
            tables.epoch(),
            tables.by_name("ActiveModifiers").unwrap(),
            &writes,
        );
        self.c.on_packet_end(&self.r);
    }
    fn at(&self, tick: u32) -> Option<UnitState> {
        let mut states = self
            .c
            .unit_tracker
            .as_ref()
            .unwrap()
            .histories
            .iter()
            .filter_map(|h| h.at_tick(tick));
        let first = states.next();
        assert!(states.next().is_none());
        first
    }
}

#[test]
fn illusion_requires_a_fresh_instance_after_death() {
    let mut f = Fixture::new();
    f.entity(1, 2, HERO, 0, LIVE);
    f.packet(1, &[(16385, 0, 1)]);
    f.packet(2, &[(1, 0, 1)]);
    f.entity(1, 0, HERO, 0, &[1]);
    f.packet(3, &[]);
    f.entity(1, 0, HERO, 0, LIVE);
    f.packet(4, &[(1, 0, 1)]);
    f.packet(5, &[(1, 0, 2)]);
    f.packet(6, &[(1, 0, 2), (1, 2, 3)]);
    for t in [1, 3, 4, 6] {
        assert_eq!(f.at(t), None);
    }
    let first = f.at(2).unwrap();
    assert_eq!(first.status.kind, UnitKind::Illusion);
    assert_eq!((first.status.hp, first.status.max_hp), (Some(51), Some(50)));
    assert_eq!((first.position, first.status.control_mask), (None, None));
    let second = f.at(5).unwrap();
    assert_eq!(
        (second.first_seen_tick, second.status.life_start_tick),
        (1, 4)
    );
}

#[test]
fn owner_liveness_is_independent_of_unit_updates() {
    let mut f = Fixture::new();
    f.entity(1, 2, CREEP, 0, LIVE);
    f.packet(1, &[]);
    f.packet(2, &[(1, 1, 1)]);
    f.entity(3, 2, CONTROLLER, 0, &[0, 2, 0, 0, 0, 0, 4, 8]);
    f.packet(3, &[]);
    f.entity(3, 1, 0, 0, &[]);
    f.packet(4, &[]);
    f.entity(3, 0, 0, 0, &[0]);
    f.packet(5, &[]);
    f.entity(3, 2, CREEP, 1, LIVE);
    f.packet(6, &[]);
    assert_eq!(f.at(1), None);
    for (t, p) in [(2, None), (3, Some(4)), (4, None), (5, Some(4)), (6, None)] {
        let u = f.at(t).unwrap().status;
        assert_eq!(u.kind, UnitKind::Converted);
        assert!(u.dominated);
        assert_eq!(
            (u.life_start_tick, u.owner_handle, u.owner_player_id),
            (1, Some(3), p)
        );
    }
}

#[test]
fn reentry_preserves_life_but_recreation_and_reset_end_observability() {
    let mut f = Fixture::new();
    f.entity(1, 2, HERO, 0, LIVE);
    f.packet(1, &[(1, 3, 1)]);
    f.entity(1, 1, 0, 0, &[]);
    f.packet(2, &[]);
    f.entity(1, 0, 0, 0, LIVE);
    f.packet(3, &[]);
    f.entity(1, 0, 0, 0, &[1]);
    f.packet(4, &[]);
    f.entity(1, 0, 0, 0, LIVE);
    f.packet(5, &[]);
    f.entity(1, 2, HERO, 0, LIVE);
    f.packet(6, &[]);
    f.entity(1, 2, HERO, 1, &[0, 2, 3, 11, 50, 1]);
    f.packet(7, &[]);
    f.r.entity_manager
        .as_mut()
        .unwrap()
        .on_server_info(&CsvcMsgServerInfo {
            max_classes: Some(3),
            ..Default::default()
        })
        .unwrap();
    f.packet(8, &[]);
    for t in [2, 4, 6, 8] {
        assert_eq!(f.at(t), None);
    }
    assert_eq!(f.at(3).unwrap().status.life_start_tick, 1);
    let p = f.at(5).unwrap();
    assert_eq!(
        (p.status.kind, p.status.life_start_tick),
        (UnitKind::Projection, 5)
    );
    let clone = f.at(7).unwrap();
    assert_eq!(
        (clone.handle, clone.first_seen_tick, clone.status.kind),
        (16385, 7, UnitKind::Clone)
    );
}

#[test]
fn returning_to_a_previous_controller_slot_refreshes_the_owner() {
    let mut f = Fixture::new();
    f.entity(1, 2, CREEP, 0, LIVE);
    f.entity(3, 2, CONTROLLER, 0, &[0, 2, 0, 0, 0, 0, 4, 8]);
    f.packet(1, &[(1, 1, 1)]);
    for (tick, pid) in [(2, 5), (3, 4)] {
        f.entity(3, 0, 0, 0, &[0, 2, 0, 0, 0, 0, pid, 8]);
        f.packet(tick, &[]);
        assert_eq!(
            f.at(tick).unwrap().status.owner_player_id,
            Some(pid as usize)
        );
    }
}

#[test]
fn previously_canonical_copy_appears_only_after_reassignment() {
    let mut f = Fixture::new();
    f.entity(1, 2, HERO, 0, &[0, 2, 3, 51, 50, 1]);
    f.entity(3, 2, CONTROLLER, 0, &[0, 2, 0, 0, 0, 0, 4, 1]);
    f.packet(1, &[]);
    f.entity(3, 0, 0, 0, &[0, 2, 0, 0, 0, 0, 4, 8]);
    f.packet(2, &[]);
    assert_eq!(f.at(1), None);
    assert_eq!(f.at(2).unwrap().status.kind, UnitKind::Clone);
}

#[test]
fn a_new_epoch_cannot_inherit_a_previous_hero_owner() {
    let mut f = Fixture::new();
    f.entity(1, 2, CREEP, 0, LIVE);
    f.entity(3, 2, HERO, 0, LIVE);
    f.entity(4, 2, CONTROLLER, 0, &[0, 2, 0, 0, 0, 0, 5, 3]);
    f.packet(1, &[(1, 1, 1)]);
    f.r.entity_manager
        .as_mut()
        .unwrap()
        .on_server_info(&CsvcMsgServerInfo {
            max_classes: Some(3),
            ..Default::default()
        })
        .unwrap();
    f.entity(1, 2, CREEP, 0, LIVE);
    f.entity(3, 2, HERO, 0, LIVE);
    f.packet(2, &[(1, 1, 1)]);
    assert_eq!(f.at(1).unwrap().status.owner_player_id, Some(5));
    assert_eq!(f.at(2).unwrap().status.owner_player_id, None);
}

#[test]
fn a_recreated_clone_is_not_excluded_by_an_old_assignment() {
    let mut f = Fixture::new();
    f.entity(3, 2, HERO, 0, LIVE);
    f.entity(4, 2, CONTROLLER, 0, &[0, 2, 0, 0, 0, 0, 5, 3]);
    f.packet(1, &[]);
    f.r.entity_manager
        .as_mut()
        .unwrap()
        .on_server_info(&CsvcMsgServerInfo {
            max_classes: Some(3),
            ..Default::default()
        })
        .unwrap();
    f.entity(3, 2, HERO, 0, &[0, 2, 3, 51, 50, 1]);
    f.packet(2, &[]);
    assert_eq!(f.at(2).unwrap().status.kind, UnitKind::Clone);
}
