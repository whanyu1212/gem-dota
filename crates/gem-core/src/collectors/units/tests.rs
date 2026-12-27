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
const HORROR: u32 = 3;
const ADDITIVE: u32 = 4;
const LIVE: &[u32] = &[0, 2, 3, 51, 50];

impl Fixture {
    fn new() -> Self {
        Self::with_hero("CDOTA_Unit_Hero_ChaosKnight")
    }

    fn with_hero(hero: &str) -> Self {
        let mut r = replay(
            &[
                hero,
                "CDOTAPlayerController",
                "CDOTA_BaseNPC_Creep_Lane",
                "CDOTA_Unit_Bex_CosmicHorror",
                "CDOTA_BaseNPC_Additive",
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
                "m_bIsWaitingToSpawn",
                "m_iUnitNameStringTableIndex",
                "m_bIsSummoned",
                "m_nPlayerOwnerID",
                "m_iIsControllableByPlayer64",
            ],
        );
        for (name, keys) in [
            (
                "UnitNames",
                &[
                    "npc_dota_bex_cosmic_horror",
                    "npc_dota_bex_cosmic_horror_lesser",
                    "npc_dota_bex_tendril",
                    "npc_dota_invisible_vision_source",
                ][..],
            ),
            ("ActiveModifiers", &["0"][..]),
            (
                "ModifierNames",
                &[
                    "modifier_illusion",
                    "modifier_dominated",
                    "modifier_unrelated",
                    "modifier_dazzle_nothl_projection_soul_clone",
                    "modifier_arc_warden_tempest_double",
                    "modifier_arc_warden_tempest_double_debuff",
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
    fn reset_entities(&mut self) {
        self.r
            .entity_manager
            .as_mut()
            .unwrap()
            .on_server_info(&CsvcMsgServerInfo {
                max_classes: Some(5),
                ..Default::default()
            })
            .unwrap();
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
        if markers.is_empty() {
            self.c.on_packet_end(&self.r);
            return;
        }
        self.write_markers(0, markers);
        self.c.on_packet_end(&self.r);
    }
    fn write_markers(&mut self, row: i64, markers: &[(u32, i32, i32)]) {
        let tables = &self.r.string_tables;
        let writes: Vec<_> = markers
            .iter()
            .map(|&(parent, kind, serial)| TableEntry {
                index: row,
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
fn bex_summons_require_matching_class_name_and_flag() {
    for (class, name, summoned) in [
        (HORROR, 2, 1),
        (ADDITIVE, 0, 1),
        (ADDITIVE, 1, 1),
        (ADDITIVE, 3, 1),
        (ADDITIVE, 9, 1),
        (HORROR, 9, 1),
        (HORROR, 0, 0),
        (ADDITIVE, 2, 0),
        (CREEP, 0, 1),
    ] {
        let mut f = Fixture::new();
        f.entity(
            1,
            2,
            class,
            0,
            &[0, 2, 3, 51, 60, 0, 0, 0, 0, name, summoned],
        );
        f.packet(1, &[]);
        assert_eq!(f.at(1), None, "class {class}, name {name}, flag {summoned}");
    }
}

#[test]
fn horror_observation_requires_positive_evidence_and_survives_dormancy() {
    let mut f = Fixture::new();
    f.entity(1, 2, HORROR, 0, &[0, 2, 3, 51, 60, 0, 0, 0, 0, 0]);
    f.packet(1, &[]);
    f.entity(1, 0, 0, 0, &[0, 2, 3, 51, 60, 0, 0, 0, 0, 0, 1]);
    f.packet(2, &[]);
    f.entity(1, 1, 0, 0, &[]);
    f.packet(3, &[]);
    f.entity(1, 0, 0, 0, LIVE);
    f.packet(4, &[]);

    assert_eq!(f.at(1), None);
    assert_eq!(f.at(2).unwrap().status.life_start_tick, 1);
    assert_eq!(f.at(3), None);
    assert_eq!(f.at(4).unwrap().status.life_start_tick, 1);
}

#[test]
fn horror_transfer_preserves_life_but_reuse_after_death_starts_a_new_one() {
    let mut f = Fixture::with_hero("CDOTA_Unit_Hero_Bex");
    f.entity(3, 2, HERO, 0, LIVE);
    f.entity(4, 2, CONTROLLER, 0, &[0, 3, 0, 0, 0, 0, 8, 3]);
    f.entity(5, 2, CONTROLLER, 0, &[0, 2, 0, 0, 0, 0, 2, 7]);
    f.entity(1, 2, HORROR, 0, &[0, 3, 3, 51, 60, 0, 0, 0, 0, 0, 1, 8, 0]);
    f.packet(10, &[]);
    f.entity(1, 0, 0, 0, &[0, 2, 5]);
    f.packet(12, &[(1, 1, 1)]);
    f.entity(1, 0, 0, 0, &[1]);
    f.packet(13, &[]);
    f.entity(1, 0, 0, 0, &[0, 3, 3, 30, 30, 0, 0, 0, 0, 1, 1]);
    f.packet(15, &[]);

    let first = f.at(11).unwrap().status;
    assert_eq!(first.kind, UnitKind::Summon);
    assert_eq!(
        first.unit_name.as_deref(),
        Some("npc_dota_bex_cosmic_horror")
    );
    assert_eq!(
        (first.life_start_tick, first.team, first.owner_player_id),
        (10, 3, Some(8))
    );
    let changed = f.at(12).unwrap();
    assert_eq!(changed.status_tick, 12);
    let s = changed.status;
    assert_eq!(s.kind, UnitKind::Summon);
    assert_eq!(
        (s.life_start_tick, s.team, s.owner_player_id),
        (10, 2, Some(2))
    );
    assert_eq!(
        (s.owner_handle, s.player_owner_id, s.control_mask),
        (Some(5), Some(8), Some(0))
    );
    assert_eq!(f.at(13), None);
    assert_eq!(f.at(14), None);
    let next = f.at(15).unwrap();
    assert_eq!((next.handle, next.status.life_start_tick), (1, 15));
    assert_eq!(next.status.kind, UnitKind::Summon);
    assert_eq!(
        next.status.unit_name.as_deref(),
        Some("npc_dota_bex_cosmic_horror_lesser")
    );
    assert_eq!(next.status.owner_player_id, Some(8));
}

#[test]
fn tendril_waits_for_spawn_and_cannot_inherit_a_replaced_owner() {
    let mut f = Fixture::new();
    f.entity(3, 2, CONTROLLER, 0, &[0, 2, 0, 0, 0, 0, 4, 8]);
    f.entity(1, 2, ADDITIVE, 0, &[0, 2, 3, 40, 50, 0, 0, 0, 1, 2, 1]);
    f.packet(1, &[]);
    f.entity(1, 0, 0, 0, &[0, 2, 3, 40, 50, 0, 0, 0, 0]);
    f.packet(2, &[]);
    f.entity(3, 2, CONTROLLER, 1, &[0, 2, 0, 0, 0, 0, 6, 8]);
    f.packet(3, &[]);
    f.entity(1, 2, ADDITIVE, 1, &[0, 2, 3, 40, 50, 0, 0, 0, 0, 3, 1]);
    f.packet(4, &[]);

    assert_eq!(f.at(1), None);
    let s = f.at(2).unwrap().status;
    assert_eq!(s.kind, UnitKind::Summon);
    assert_eq!(s.unit_name.as_deref(), Some("npc_dota_bex_tendril"));
    assert_eq!((s.life_start_tick, s.owner_player_id), (2, Some(4)));
    assert_eq!((s.hp, s.max_hp, s.control_mask), (Some(40), Some(50), None));
    let stale = f.at(3).unwrap().status;
    assert_eq!((stale.owner_handle, stale.owner_player_id), (Some(3), None));
    assert_eq!(f.at(4), None);
}

const ARC: &str = "CDOTA_Unit_Hero_ArcWarden";
const DOUBLE: i32 = 4;
const DEBUFF: i32 = 5;

#[test]
fn tempest_double_keeps_its_marker_across_lives_but_not_replacement() {
    let mut f = Fixture::with_hero(ARC);
    f.entity(1, 2, HERO, 0, &[0, 2, 3, 51, 50, 0]);
    f.packet(1, &[(1, DEBUFF, 1)]);
    f.packet(2, &[(1, DOUBLE, 2)]);
    let first = f.at(2).unwrap();
    assert_eq!(first.status.kind.as_str(), "tempest_double");
    assert_eq!(first.status.clone_flag, Some(false));
    assert_eq!(first.status.life_start_tick, 1);

    f.entity(1, 0, HERO, 0, &[1]);
    f.packet(3, &[]);
    f.entity(1, 0, HERO, 0, LIVE);
    f.packet(4, &[]);
    f.entity(1, 2, HERO, 1, LIVE);
    f.packet(5, &[(1, DOUBLE, 2)]);
    f.packet(6, &[(16385, DOUBLE, 3)]);
    f.packet(7, &[(16385, 2, 4)]);

    assert_eq!(f.at(2), Some(first));
    for tick in [1, 3, 5, 7] {
        assert_eq!(f.at(tick), None);
    }
    let second = f.at(4).unwrap();
    assert_eq!(second.handle, 1);
    assert_eq!(second.status.life_start_tick, 4);
    assert_eq!(second.status.kind.as_str(), "tempest_double");
    assert_eq!(f.at(6).unwrap().handle, 16385);
}

#[test]
fn tempest_double_requires_an_unassigned_arc_warden_without_conflicting_markers() {
    let mut other = Fixture::new();
    other.entity(1, 2, HERO, 0, LIVE);
    other.packet(1, &[(1, DOUBLE, 1)]);
    assert_eq!(other.at(1), None);

    let mut f = Fixture::with_hero(ARC);
    f.entity(1, 2, HERO, 0, LIVE);
    f.entity(3, 2, CONTROLLER, 0, &[0, 2, 0, 0, 0, 0, 4, 1]);
    f.packet(1, &[(1, DOUBLE, 1)]);
    f.entity(3, 0, 0, 0, &[0, 2, 0, 0, 0, 0, 4, 8]);
    f.packet(2, &[]);
    f.write_markers(1, &[(1, 3, 2)]);
    f.packet(3, &[]);
    f.write_markers(1, &[(1, 0, 3)]);
    f.packet(4, &[]);
    f.packet(5, &[(1, 2, 4)]);
    for tick in [1, 3, 4] {
        assert_eq!(f.at(tick), None);
    }
    assert_eq!(f.at(2).unwrap().status.kind, UnitKind::TempestDouble);
    assert_eq!(f.at(5).unwrap().status.kind, UnitKind::Illusion);
}

#[test]
fn tempest_double_with_a_conflicting_clone_flag_is_unresolved() {
    let mut f = Fixture::with_hero(ARC);
    f.entity(1, 2, HERO, 0, &[0, 2, 3, 51, 50, 1]);
    f.packet(1, &[(1, DOUBLE, 1)]);
    assert_eq!(f.at(1), None);
    f.packet(2, &[(1, 2, 2)]);
    assert_eq!(f.at(2).unwrap().status.kind, UnitKind::Clone);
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
    f.reset_entities();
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
    f.reset_entities();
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
    f.reset_entities();
    f.entity(3, 2, HERO, 0, &[0, 2, 3, 51, 50, 1]);
    f.packet(2, &[]);
    assert_eq!(f.at(2).unwrap().status.kind, UnitKind::Clone);
}

fn creep_fixture() -> Fixture {
    use crate::world::{StateConfig, StateLayers};
    let r = replay(
        &[
            "CDOTA_BaseNPC_Creep_Lane",
            "CDOTA_BaseNPC_Creep_Siege",
            "CDOTA_BaseNPC_Creep_Neutral",
        ],
        &[
            "m_lifeState",
            "m_iTeamNum",
            "m_bIsWaitingToSpawn",
            "m_iHealth",
            "m_iMaxHealth",
            "m_iAttackCapabilities",
        ],
    );
    let mut c =
        EntityCollectors::new([], 1).with_state(StateConfig::try_new(StateLayers::CREEPS).unwrap());
    c.on_schema(r.entity_manager.as_ref().unwrap().schema());
    Fixture { r, c }
}

fn finish_creeps(mut f: Fixture, horizon: u32) -> CreepHistory {
    let tracker = f.c.unit_tracker.as_mut().unwrap();
    assert!(tracker.histories.is_empty());
    tracker.finish_creeps(horizon).unwrap()
}

#[test]
fn creep_intervals_preserve_life_across_visibility_gaps_only() {
    let mut f = creep_fixture();
    f.entity(1, 2, 0, 0, &[0, 2]);
    f.entity(2, 2, 2, 0, &[0, 2, 0]);
    f.packet(1, &[]);
    f.entity(1, 0, 0, 0, &[0, 2, 1, 50, 50]);
    f.packet(2, &[]);
    f.entity(1, 0, 0, 0, &[0, 2, 0, 50, 50, 2]);
    f.packet(299, &[]);
    f.entity(1, 0, 0, 0, &[0, 2, 0, 49]);
    f.packet(300, &[]);
    f.entity(1, 0, 0, 0, &[0, 2, 0, 50]);
    f.packet(300, &[]);
    f.entity(1, 1, 0, 0, &[]);
    f.packet(301, &[]);
    f.entity(1, 0, 0, 0, &[0, 3, 0, 12]);
    f.packet(310, &[]);
    f.entity(1, 0, 0, 0, &[1]);
    f.packet(600, &[]);
    f.entity(1, 0, 0, 0, &[0, 3, 0, 50]);
    f.packet(605, &[]);
    f.entity(1, 2, 1, 1, &[0, 2, 0]);
    f.packet(610, &[]);
    let h = finish_creeps(f, 900);
    for t in [0, 1, 2, 298, 301, 309, 600, 604, 901] {
        assert!(h.at_tick(t).is_empty());
    }
    let old = &h.at_tick(300)[0];
    assert_eq!(
        (old.first_seen_tick, old.life_start_tick, old.status_tick),
        (1, 299, 299)
    );
    assert_eq!(old.identity.kind, Some(CreepKind::Ranged));
    assert_eq!(old.hp, Some(50));
    let back = &h.at_tick(599)[0];
    assert_eq!(
        (
            back.life_start_tick,
            back.spawn_team,
            back.identity.team,
            back.hp
        ),
        (299, 2, 3, Some(12))
    );
    let next = &h.at_tick(609)[0];
    assert_eq!((next.life_start_tick, next.spawn_team), (605, 3));
    for t in [610, 899, 900] {
        let rows = h.at_tick(t);
        assert_eq!(rows.len(), 1);
        let siege = &rows[0];
        assert_eq!(
            (siege.handle, siege.first_seen_tick, siege.hp),
            (16385, 610, None)
        );
        assert_eq!(siege.identity.kind, Some(CreepKind::Siege));
        assert_eq!(siege.position_tick, None);
    }
}

#[test]
fn sparse_horizon_and_reset_do_not_resurrect_creeps() {
    let mut f = creep_fixture();
    f.entity(1, 2, 0, 0, &[0, 2, 0]);
    f.packet(10, &[]);
    f.entity(1, 3, 0, 0, &[]);
    f.packet(10, &[]);
    f.entity(2, 2, 0, 0, &[0, 3, 0]);
    f.packet(11, &[]);
    f.r.entity_manager
        .as_mut()
        .unwrap()
        .on_server_info(&CsvcMsgServerInfo {
            max_classes: Some(3),
            ..Default::default()
        })
        .unwrap();
    f.packet(20, &[]);
    let h = finish_creeps(f, u32::MAX);
    assert!(h.at_tick(10).is_empty());
    assert_eq!(h.at_tick(11)[0].identity.kind, None);
    assert_eq!(h.at_tick(19).len(), 1);
    assert!(h.at_tick(20).is_empty());
    assert!(h.at_tick(u32::MAX).is_empty());
}

#[test]
fn missing_waiting_flag_only_hides_the_creep_view() {
    use crate::world::{StateConfig, StateLayers};
    let mut f = Fixture::new();
    let layers = StateLayers::UNITS.union(StateLayers::CREEPS);
    f.c = EntityCollectors::new([], 1).with_state(StateConfig::try_new(layers).unwrap());
    f.c.on_schema(f.r.entity_manager.as_ref().unwrap().schema());
    f.entity(1, 2, CREEP, 0, LIVE);
    f.packet(1, &[(1, 1, 1)]);
    assert_eq!(f.at(1).unwrap().status.kind, UnitKind::Converted);
    f.entity(1, 0, 0, 0, &[0, 2, 3, 51, 50, 0, 0, 0, 0]);
    f.packet(2, &[]);
    let start = f.at(2).unwrap().status.life_start_tick;
    let h = f.c.unit_tracker.as_mut().unwrap().finish_creeps(2).unwrap();
    assert!(h.at_tick(1).is_empty());
    let c = &h.at_tick(2)[0];
    assert_eq!(c.life_start_tick, start);
    assert!(c.identity.dominated);
}

#[test]
fn selecting_units_and_creeps_is_additive_in_either_order() {
    use crate::world::{StateConfig, StateLayers};
    let config = StateConfig::try_new(StateLayers::CREEPS).unwrap();
    for mut collectors in [
        EntityCollectors::new([], 1)
            .with_state(config)
            .with_unit_state(),
        EntityCollectors::new([], 1)
            .with_unit_state()
            .with_state(config),
    ] {
        let mut tracker = collectors.unit_tracker.take().unwrap();
        assert!(tracker.finish_creeps(0).is_some());
        assert!(tracker.finish_units().is_some());
    }
}
