use super::*;
use crate::binary::test_bits::Bits;
use crate::collectors::EntityCollectors;
use crate::proto::{
    CDemoClassInfo, CDemoSendTables, CsvcMsgCreateStringTable, CsvcMsgFlattenedSerializer,
    CsvcMsgPacketEntities, CsvcMsgServerInfo, ProtoFlattenedSerializerFieldT,
    ProtoFlattenedSerializerT, c_demo_class_info::ClassT,
};
use crate::replay::{Replay, ReplayObserver};
use crate::schema::parse_send_tables;
use crate::state::entities::{EntityError, EntityManager};
use prost::Message;

fn reading(hp: i64, life: i64) -> Option<Reading> {
    Some(Reading {
        health: Some(hp),
        life_state: Some(life),
        ..Default::default()
    })
}

fn fort() -> BuildingHistory {
    BuildingHistory {
        handle: 42,
        kind: BuildingKind::Ancient,
        changes: vec![],
        effects: vec![],
        ability: vec![],
        destroyed_tick: None,
    }
}

#[test]
fn same_tick_correction_does_not_destroy_or_refresh() {
    let mut h = fort();
    h.observe(2, reading(10, 0));
    h.observe(3, reading(0, 0));
    h.observe(3, reading(10, 0));
    h.observe(4, reading(0, 0));
    h.observe(5, reading(0, 2));
    h.observe(6, None);
    assert_eq!(h.at_tick(1), None);
    let before = h.at_tick(3).unwrap();
    assert_eq!(
        (
            before.observed_tick,
            before.destroyed(),
            before.destroyed_tick
        ),
        (2, Some(false), None)
    );
    let zero = h.at_tick(4).unwrap();
    assert_eq!((zero.destroyed(), zero.life_state), (Some(true), Some(0)));
    let deleted = h.at_tick(6).unwrap();
    assert_eq!(
        (
            deleted.destroyed_tick,
            deleted.observed_tick,
            deleted.life_state
        ),
        (Some(4), 5, Some(2))
    );
}

#[test]
fn late_name_and_missing_fields_are_not_backfilled() {
    let mut h = fort();
    h.observe(
        0,
        Some(Reading {
            life_state: Some(7),
            ..Default::default()
        }),
    );
    h.observe(
        2,
        Some(Reading {
            name: Some("dota_goodguys_fort".into()),
            ..Default::default()
        }),
    );
    let early = h.at_tick(1).unwrap();
    assert_eq!(
        (early.name, early.life_state, early.health, early.position),
        (None, Some(7), None, None)
    );
    assert_eq!(early.destroyed_tick, None);
    assert_eq!(h.at_tick(0).unwrap().destroyed(), None);
    assert_eq!(
        h.at_tick(2).unwrap().name.as_deref(),
        Some("dota_goodguys_fort")
    );
}

#[test]
fn only_the_five_map_classes_are_supported() {
    for (class, kind) in [
        ("CDOTA_BaseNPC_Tower", "tower"),
        ("CDOTA_BaseNPC_Barracks", "barracks"),
        ("CDOTA_BaseNPC_Fort", "ancient"),
        ("CDOTA_Unit_Fountain", "fountain"),
        ("CDOTA_BaseNPC_Watch_Tower", "outpost"),
    ] {
        assert_eq!(BuildingKind::from_class(class).unwrap().as_str(), kind);
    }
    for class in [
        "CDOTA_BaseNPC_Filler",
        "CDOTA_BaseNPC_Effigy_Statue",
        "CDOTA_NPC_Lantern",
        "CDOTA_BaseNPC_XP_Fountain",
        "CDOTA_Unit_Underlord_Portal",
    ] {
        assert_eq!(BuildingKind::from_class(class), None);
    }
}

// A tower and an unrelated unit share a slot. Only health is in the test schema.
fn replay() -> Replay {
    let mut replay = Replay::default();
    let classes = ["CDOTA_BaseNPC_Tower", "Other"];
    let flat = CsvcMsgFlattenedSerializer {
        symbols: classes
            .into_iter()
            .chain(["m_iHealth", "uint32"])
            .map(str::to_owned)
            .collect(),
        serializers: (0..2)
            .map(|i| ProtoFlattenedSerializerT {
                serializer_name_sym: Some(i),
                fields_index: vec![0],
                ..Default::default()
            })
            .collect(),
        fields: vec![ProtoFlattenedSerializerFieldT {
            var_name_sym: Some(2),
            var_type_sym: Some(3),
            ..Default::default()
        }],
        ..Default::default()
    };
    let tables = CDemoSendTables {
        data: Some(flat.encode_length_delimited_to_vec()),
    };
    let mut manager =
        EntityManager::new(parse_send_tables(&tables.encode_to_vec(), 7000, &[]).unwrap());
    manager
        .on_server_info(&CsvcMsgServerInfo {
            max_classes: Some(2),
            ..Default::default()
        })
        .unwrap();
    let mut bits = Bits::default();
    for id in b"01" {
        bits.put(3, 3);
        bits.put(u32::from(*id), 16);
        bits.put(1, 1);
        bits.put(1, 17);
        bits.put(1, 8);
    }
    replay
        .string_tables
        .create(&CsvcMsgCreateStringTable {
            name: Some("instancebaseline".into()),
            num_entries: Some(2),
            string_data: Some(bits.bytes),
            ..Default::default()
        })
        .unwrap();
    manager.on_class_info(
        &CDemoClassInfo {
            classes: classes
                .into_iter()
                .enumerate()
                .map(|(i, n)| ClassT {
                    class_id: Some(i as i32),
                    network_name: Some(n.into()),
                    ..Default::default()
                })
                .collect(),
        },
        &replay.string_tables,
    );
    replay.entity_manager = Some(manager);
    replay
}

fn message(
    replay: &mut Replay,
    collectors: &mut EntityCollectors,
    (command, class, serial, hp): (u32, u32, u32, u32),
) {
    let mut bits = Bits::default();
    bits.put(1, 6);
    bits.put(command, 2);
    if command == 2 {
        bits.put(class, 2);
        bits.put(serial, 17);
        bits.put(0, 8);
    }
    if command == 0 || command == 2 {
        bits.put(0, 1); // PlusOne
        bits.put(1, 2); // Finish
        bits.put(hp, 8);
    }
    replay
        .entity_manager
        .as_mut()
        .unwrap()
        .try_on_packet_entities(
            &CsvcMsgPacketEntities {
                updated_entries: Some(1),
                legacy_is_delta: Some(true),
                entity_data: Some(bits.bytes),
                ..Default::default()
            },
            |manager, e, op, displaced| {
                let state = EntityReplayState {
                    tick: replay.tick,
                    clock: &replay.clock,
                    manager,
                    string_tables: &replay.string_tables,
                };
                collectors.on_entity_in_replay(state, e, op, displaced);
                Ok::<_, EntityError>(())
            },
        )
        .unwrap();
}

#[test]
fn zero_before_removal_in_one_packet_survives() {
    for removal in [(3, 0, 0, 0), (2, 1, 2, 99), (1, 0, 0, 0)] {
        let mut replay = replay();
        let mut collectors = EntityCollectors::new([], 1).with_building_state();
        collectors.on_schema(replay.entity_manager.as_ref().unwrap().schema());
        message(&mut replay, &mut collectors, (2, 0, 1, 50));
        collectors.on_packet_end(&replay);
        replay.tick = 1;
        message(&mut replay, &mut collectors, (0, 0, 0, 0));
        message(&mut replay, &mut collectors, removal);
        collectors.on_packet_end(&replay);
        let tracker = collectors.building_tracker.unwrap();
        let history = &tracker.histories[0];
        assert_eq!(history.at_tick(0).unwrap().destroyed_tick, None);
        let after = history.at_tick(2).unwrap();
        assert_eq!((after.health, after.destroyed_tick), (Some(0), Some(1)));
    }
}

#[test]
fn dormancy_reentry_serial_reuse_and_displacement_are_distinct() {
    let mut replay = replay();
    let mut collectors = EntityCollectors::new([], 1).with_building_state();
    collectors.on_schema(replay.entity_manager.as_ref().unwrap().schema());
    // Create, leave, re-enter, replace, displace, create, destroy, delete.
    for (tick, (command, class, serial, hp)) in [
        (2, 0, 1, 50),
        (1, 0, 0, 0),
        (0, 0, 0, 40),
        (2, 0, 2, 60),
        (2, 1, 3, 99),
        (2, 0, 4, 70),
        (0, 0, 0, 0),
        (3, 0, 0, 0),
    ]
    .into_iter()
    .enumerate()
    {
        replay.tick = tick as u32;
        message(&mut replay, &mut collectors, (command, class, serial, hp));
        collectors.on_packet_end(&replay);
    }
    let tracker = collectors.building_tracker.unwrap();
    let view = |tick| {
        tracker
            .histories
            .iter()
            .filter_map(|h| h.at_tick(tick))
            .map(|b| (b.handle, b.health, b.destroyed_tick))
            .collect::<Vec<_>>()
    };
    assert_eq!(view(0), [(16385, Some(50), None)]);
    assert!(view(1).is_empty());
    assert_eq!(view(2), [(16385, Some(40), None)]);
    assert_eq!(view(3), [(32769, Some(60), None)]);
    assert!(view(4).is_empty());
    assert_eq!(view(5), [(65537, Some(70), None)]);
    assert_eq!(view(7), [(65537, Some(0), Some(6))]);
}

#[test]
fn map_labels_require_recognized_names_and_tier_uses_the_observed_level() {
    let labels = |kind, name: &str, level| {
        let mut history = BuildingHistory { kind, ..fort() };
        history.observe(
            1,
            Some(Reading {
                name: Some(name.into()),
                level,
                ..Default::default()
            }),
        );
        history.at_tick(1).unwrap()
    };

    let tower = |name, level| labels(BuildingKind::Tower, name, level);
    let mid = tower("dota_goodguys_tower1_mid", None);
    assert_eq!(
        (mid.lane, mid.tier, mid.tier4_side),
        (Some("mid"), None, None)
    );
    let base = tower("dota_badguys_tower4_top", Some(4));
    assert_eq!(
        (base.lane, base.tier, base.tier4_side),
        (None, Some(4), Some("top"))
    );
    for name in [
        "other_tower1_mid",
        "dota_goodguys_tower5_top",
        "dota_badguys_tower4_mid",
    ] {
        let unknown = tower(name, Some(5));
        assert_eq!(
            (unknown.lane, unknown.tier, unknown.tier4_side),
            (None, None, None)
        );
    }

    let racks = |name| labels(BuildingKind::Barracks, name, None);
    for (name, kind) in [
        ("good_rax_melee_bot", "melee"),
        ("bad_rax_range_bot", "ranged"),
    ] {
        let b = racks(name);
        assert_eq!((b.lane, b.barracks_type), (Some("bot"), Some(kind)));
    }
    for name in [
        "other_rax_melee_top",
        "bad_rax_melee",
        "good_rax_other_side",
    ] {
        let b = racks(name);
        assert_eq!((b.lane, b.barracks_type), (None, None));
    }
}

mod protection {
    use super::*;
    use crate::proto::{CdotaModifierBuffTableEntry as Buff, DotaModifierEntryType};
    use crate::state::string_table::TableEntry;
    const TOWER: u32 = 16385;

    fn active(class: i32, serial: i32) -> Buff {
        Buff {
            parent: Some(TOWER),
            index: Some(1),
            serial_num: Some(serial),
            modifier_class: Some(class),
            duration: Some(7.0),
            ..Default::default()
        }
    }

    struct Fixture {
        r: Replay,
        c: EntityCollectors,
    }

    impl Fixture {
        fn new() -> Self {
            let mut r = replay();
            let mut c = EntityCollectors::new([], 1).with_building_state();
            c.on_schema(r.entity_manager.as_ref().unwrap().schema());
            message(&mut r, &mut c, (2, 0, 1, 50));
            let mut f = Self { r, c };
            f.tables();
            f
        }
        fn tables(&mut self) {
            for (table, keys) in [
                ("ActiveModifiers", &["0"][..]),
                (
                    "ModifierNames",
                    &[
                        "modifier_fountain_glyph",
                        "modifier_backdoor_protection_active",
                        "modifier_invulnerable",
                    ][..],
                ),
            ] {
                let mut bits = Bits::default();
                for key in keys {
                    bits.key(key);
                    bits.put(0, 1);
                }
                self.r
                    .string_tables
                    .create(&CsvcMsgCreateStringTable {
                        name: Some(table.into()),
                        num_entries: Some(keys.len() as i32),
                        string_data: Some(bits.bytes),
                        ..Default::default()
                    })
                    .unwrap();
            }
        }
        fn packet(&mut self, tick: u32, writes: &[(i64, Buff)]) {
            self.r.tick = tick;
            let tables = &self.r.string_tables;
            if !writes.is_empty() {
                let entries: Vec<_> = writes
                    .iter()
                    .map(|(index, b)| TableEntry {
                        index: *index,
                        key: "".into(),
                        value: b.encode_to_vec(),
                    })
                    .collect();
                self.c.on_string_table_update(
                    tables.epoch(),
                    tables.by_name("ActiveModifiers").unwrap(),
                    &entries,
                );
            }
            self.c.on_packet_end(&self.r);
        }
        fn at(&self, tick: u32) -> BuildingState {
            self.c.building_tracker.as_ref().unwrap().histories[0]
                .at_tick(tick)
                .unwrap()
        }
    }

    #[test]
    fn only_live_writes_establish_coverage_and_replacements_close_the_previous_row() {
        let mut f = Fixture::new();
        f.packet(1, &[]);
        // Same slot with a different serial cannot establish coverage.
        f.packet(
            2,
            &[(
                8,
                Buff {
                    parent: Some(TOWER + 16384),
                    ..active(0, 3)
                },
            )],
        );
        f.packet(3, &[(9, active(2, 4))]);
        f.packet(4, &[(8, active(0, 5)), (9, active(1, 6))]);
        f.packet(5, &[(8, active(0, 5))]);
        f.packet(
            500,
            &[(
                8,
                Buff {
                    parent: Some(TOWER + 16384),
                    ..active(0, 7)
                },
            )],
        );
        f.packet(
            501,
            &[(
                9,
                Buff {
                    entry_type: Some(DotaModifierEntryType::Removed as i32),
                    ..active(1, 8)
                },
            )],
        );
        assert_eq!(f.at(2).glyph_active, None);
        assert_eq!(f.at(3).glyph_active, Some(false));
        let both = f.at(499);
        assert_eq!(
            (both.glyph_applied_tick, both.backdoor_applied_tick),
            (Some(4), Some(4))
        );
        assert_eq!(both.protection_observed_tick, Some(4));
        assert_eq!(f.at(500).glyph_active, Some(false));
        assert_eq!(f.at(500).backdoor_active, Some(true));
        assert_eq!(f.at(501).backdoor_active, Some(false));
    }

    #[test]
    fn ambiguous_writes_and_table_reset_cannot_claim_absence() {
        let mut f = Fixture::new();
        f.packet(0, &[(0, active(0, 0))]);
        f.packet(1, &[(1, Buff::default())]);
        f.packet(2, &[(1, active(99, 1))]);
        f.packet(3, &[(1, active(2, 2))]);
        f.r.string_tables.clear();
        f.tables();
        f.packet(4, &[]);
        assert_eq!(f.at(0).protection_observed_tick, Some(0));
        for t in [1, 2, 4] {
            assert_eq!(f.at(t).backdoor_active, None);
            assert_eq!(f.at(t).glyph_active, None);
        }
        assert_eq!(f.at(3).glyph_applied_tick, Some(0));
    }

    #[test]
    fn regressing_writes_cannot_rewrite_history_or_leave_stale_membership() {
        let mut f = Fixture::new();
        f.packet(1, &[]);
        f.packet(100, &[(0, active(0, 1))]);
        f.packet(
            90,
            &[(
                0,
                Buff {
                    entry_type: Some(DotaModifierEntryType::Removed as i32),
                    ..active(0, 1)
                },
            )],
        );
        f.packet(101, &[]);
        f.packet(102, &[(0, active(2, 2))]);
        assert_eq!(f.at(99).glyph_active, None);
        assert_eq!(f.at(100).glyph_active, Some(true));
        assert_eq!(f.at(101).glyph_active, None);
        assert_eq!(f.at(102).glyph_active, Some(false));
    }

    #[test]
    fn regressing_displacement_cannot_revive_a_stale_parent() {
        let mut f = Fixture::new();
        f.packet(100, &[(0, active(0, 1))]);
        f.r.tick = 90;
        message(&mut f.r, &mut f.c, (2, 1, 2, 99));
        f.packet(90, &[]);
        f.packet(101, &[(0, active(0, 2))]);
        assert_eq!(f.at(100).glyph_active, Some(true));
        let history = &f.c.building_tracker.as_ref().unwrap().histories[0];
        assert!(history.at_tick(101).is_none());
    }

    #[test]
    fn reentry_requires_fresh_evidence_and_zero_closes_effects() {
        let mut f = Fixture::new();
        f.packet(1, &[(0, active(0, 1))]);
        message(&mut f.r, &mut f.c, (1, 0, 0, 0));
        f.packet(2, &[]);
        message(&mut f.r, &mut f.c, (0, 0, 0, 45));
        f.packet(3, &[]);
        f.packet(4, &[(0, active(0, 1)), (0, active(1, 2))]);
        message(&mut f.r, &mut f.c, (0, 0, 0, 0));
        f.packet(5, &[]);
        assert_eq!(f.at(3).glyph_active, None);
        assert_eq!(f.at(4).glyph_active, Some(false));
        assert_eq!(f.at(4).backdoor_applied_tick, Some(4));
        assert_eq!(f.at(5).backdoor_active, Some(false));
        assert_eq!(f.at(5).backdoor_applied_tick, None);
    }
}

#[test]
fn team_uses_are_causal_even_without_rules_or_recipients() {
    use crate::proto::{CdotaUserMsgChatEvent, DotaChatMessage};
    use crate::replay::{ChatEvent, ReplayMessage};
    let mut c = EntityCollectors::new([], 1).with_building_state();
    let mut r = replay();
    c.on_schema(r.entity_manager.as_ref().unwrap().schema());
    r.tick = 10;
    c.on_packet_end(&r);
    for (tick, team) in [(8, 3), (10, 9), (10, 2), (10, 2), (12, 3), (20, 2)] {
        c.on_chat_event(&ChatEvent {
            tick,
            tick_start_raw_s: None,
            message: ReplayMessage {
                decoded: CdotaUserMsgChatEvent {
                    r#type: Some(DotaChatMessage::ChatMessageGlyphUsed as i32),
                    playerid_1: Some(team),
                    ..Default::default()
                },
                payload: Vec::new(),
            },
        });
    }
    let h = c.finish_for_match(&r).glyph_history.unwrap();
    assert!(h.at_tick(9).is_empty());
    let radiant = GlyphState {
        team: 2,
        last_use_tick: Some(10),
        observed_tick: 10,
        charges: None,
        cooldown_end_s: None,
        active_end_s: None,
    };
    assert_eq!(h.at_tick(11), std::slice::from_ref(&radiant));
    assert_eq!(
        h.at_tick(12),
        [
            radiant.clone(),
            GlyphState {
                team: 3,
                last_use_tick: Some(12),
                observed_tick: 12,
                ..radiant
            }
        ]
    );
    assert_eq!(h.at_tick(20)[0].last_use_tick, Some(20));
}
