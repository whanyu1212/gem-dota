use super::*;

fn team_frame(collector: &mut GoldLedgerCollector, tick: u32, gold: i64) {
    let mut values = FrameValues::default();
    values[0].gold = gold;
    values[0].ledger = Some(GoldLedger {
        required: [gold; 19],
        optional: [None; 4],
    });
    collector.teams[0].observe(None, tick, values, collector.last_emitted_s.is_none());
}

#[test]
fn defers_zero_until_mapped() {
    let mut collector = GoldLedgerCollector::default();
    let mut replay = Replay::default();
    replay.tick = 10;
    replay.clock.game_time_s = Some(0);
    team_frame(&mut collector, 8, 80);
    collector.on_tick_start(&replay, 100);
    team_frame(&mut collector, 10, 100);
    collector.players.push(PlayerSlot {
        team: TEAM_RADIANT,
        slot: 0,
        ..Default::default()
    });
    assert!(collector.intervals.is_empty());

    replay.tick = 12;
    replay.clock.game_time_s = Some(1);
    collector.on_tick_start(&replay, 101);
    let [minute_zero] = collector.intervals.as_slice() else {
        panic!("expected the queued minute-zero record");
    };
    assert_eq!(
        (
            minute_zero.tick,
            minute_zero.time_s,
            minute_zero.ledger.unwrap().required[0]
        ),
        (12, 0, 80)
    );

    replay.tick = 111;
    replay.clock.combat_log_time_s = Some(76);
    collector.on_game_end(&replay);
    assert_eq!(collector.intervals.len(), 1);
    assert_eq!(collector.final_ledgers[0].ledger.unwrap().required[0], 100);
}

#[test]
fn samples_horn_and_later_boundaries() {
    let mut collector = GoldLedgerCollector::default();
    collector.players.push(PlayerSlot {
        team: TEAM_RADIANT,
        slot: 0,
        ..Default::default()
    });
    let mut replay = Replay::default();
    replay.tick = 10;
    replay.clock.tick_start_raw_s = Some(1000);
    team_frame(&mut collector, 9, 10);
    collector.on_tick_start(&replay, 100);
    team_frame(&mut collector, 10, 11);

    replay.tick = 12;
    replay.clock.tick_start_raw_s = Some(1001);
    replay.clock.raw_time_s = Some(1001);
    replay.clock.game_time_s = Some(1);
    collector.on_tick_start(&replay, 102);

    replay.tick = 20;
    replay.clock.game_time_s = Some(60);
    collector.on_tick_start(&replay, 105);
    team_frame(&mut collector, 20, 20);
    collector.on_tick_start(&replay, 105);
    assert_eq!(collector.intervals.len(), 1);

    replay.tick = 22;
    collector.on_tick_start(&replay, 106);
    assert_eq!(
        collector
            .intervals
            .iter()
            .map(|sample| {
                (
                    sample.tick,
                    sample.time_s,
                    sample.ledger.unwrap().required[0],
                )
            })
            .collect::<Vec<_>>(),
        [(10, 0, 10), (22, 60, 20)]
    );

    replay.tick = 40;
    replay.clock.game_time_s = Some(124);
    replay.clock.combat_log_time_s = Some(125);
    replay.messages.post_game_tick = Some(40);
    team_frame(&mut collector, 40, 30);
    collector.on_game_end(&replay);
    assert_eq!(collector.intervals.last().unwrap().time_s, 120);
    assert_eq!(
        collector
            .final_ledgers
            .iter()
            .map(|sample| {
                (
                    sample.tick,
                    sample.time_s,
                    sample.ledger.unwrap().required[0],
                )
            })
            .collect::<Vec<_>>(),
        [(40, 124, 30)]
    );
}

const HERO: &str = "CDOTA_Unit_Hero_QueenOfPain";
const RADIANT: &str = "CDOTA_DataRadiant";
const DIRE: &str = "CDOTADataDire";

fn schema() -> SendTableSchema {
    use crate::proto::{
        CDemoSendTables, CsvcMsgFlattenedSerializer, ProtoFlattenedSerializerFieldT,
        ProtoFlattenedSerializerT,
    };
    use crate::schema::parse_send_tables;
    use prost::Message;
    let mut flat = CsvcMsgFlattenedSerializer::default();
    let mut symbol = |value: &str| {
        let index = flat.symbols.len() as i32;
        flat.symbols.push(value.into());
        index
    };
    for (class, fields) in [
        (
            HERO,
            vec![
                ("m_nPlayerID", "int32"),
                ("m_iPlayerID", "int32"),
                ("m_pEntity", "Identity*"),
            ],
        ),
        (
            "Identity",
            vec![
                ("m_nameStringableIndex", "int32"),
                ("m_nameStringTableIndex", "int32"),
            ],
        ),
        (
            RESOURCE,
            vec![("m_vecPlayerData", "Row"), ("m_vecPlayerTeamData", "Row")],
        ),
        (DIRE, vec![("m_vecDataTeam", "Row")]),
        (RADIANT, vec![("m_vecDataTeam", "Row")]),
        (
            "Row",
            vec![
                ("m_iPlayerTeam", "int32"),
                ("m_iTeamSlot", "int32"),
                ("m_flTeamFightParticipation", "float32"),
                ("m_iFirstBloodClaimed", "int32"),
                ("m_iTotalEarnedGold", "int32"),
                ("m_iTotalEarnedXP", "int32"),
                ("m_iLastHitCount", "int32"),
                ("m_iDenyCount", "int32"),
                ("m_iNetWorth", "int32"),
                ("m_iCampsStacked", "int32"),
                ("m_iTowerKills", "int32"),
                ("m_flTowerDamage", "float32"),
                ("m_flHeroDamage", "float32"),
            ],
        ),
    ] {
        let mut serializer = ProtoFlattenedSerializerT {
            serializer_name_sym: Some(symbol(class)),
            ..Default::default()
        };
        for (name, ty) in fields {
            serializer.fields_index.push(flat.fields.len() as i32);
            flat.fields.push(ProtoFlattenedSerializerFieldT {
                var_name_sym: Some(symbol(name)),
                var_type_sym: Some(symbol(ty)),
                field_serializer_name_sym: matches!(ty, "Row" | "Identity*")
                    .then(|| symbol(ty.trim_end_matches('*'))),
                ..Default::default()
            });
        }
        flat.serializers.push(serializer);
    }
    let packet = CDemoSendTables {
        data: Some(flat.encode_length_delimited_to_vec()),
    };
    parse_send_tables(&packet.encode_to_vec(), 7000, &[]).unwrap()
}

fn entity(schema: &SendTableSchema, class: &str) -> Entity {
    Entity {
        index: 1,
        serial: 1,
        class_id: 0,
        class_name: class.into(),
        serializer: schema.serializer_id(class),
        active: true,
        state: crate::schema::FieldState::new(),
    }
}

fn set(entity: &mut Entity, fields: &[i32], value: crate::schema::FieldValue) {
    entity
        .state
        .set(&FieldPath::try_from(fields).unwrap(), value)
        .unwrap();
}

#[test]
fn refreshes_postgame_player_scalars() {
    use crate::schema::FieldValue::{Float, Signed};
    let manager = EntityManager::new(schema());
    let schema = manager.schema();
    let mut collector = GoldLedgerCollector::default();
    let mut resource = entity(schema, RESOURCE);
    let mut team = entity(schema, DIRE);
    // A coach row precedes the first logical player, whose team slot is three.
    set(&mut resource, &[0, 0, 0], Signed(1));
    set(&mut resource, &[1, 0, 1], Signed(0));
    set(&mut resource, &[0, 2, 0], Signed(3));
    set(&mut resource, &[1, 2, 1], Signed(3));
    set(&mut resource, &[1, 2, 2], Float(f64::INFINITY));
    collector.on_entity(1, &manager, &resource, EntityOp::CREATED);
    for (offset, value) in [110, 220, 33, 4, 555, 6, 7].into_iter().enumerate() {
        set(&mut team, &[0, 3, 4 + offset as i32], Signed(value));
    }
    collector.on_entity(1, &manager, &team, EntityOp::CREATED);
    let mut replay = Replay::default();
    replay.clock.game_time_s = Some(0);
    collector.on_tick_start(&replay, 10);
    let row = &collector.intervals[0];
    assert_eq!(
        (row.player_id, row.player_slot, row.team, row.team_slot),
        (0, 131, 3, 3)
    );
    assert_eq!(
        (row.gold, row.xp, row.lh, row.dn, row.net_worth, row.ledger),
        (110, 220, 33, 4, 555, None)
    );
    assert_eq!(
        collector.terminal_stats(Some(&manager))[0].teamfight_participation,
        0.0
    );
    for bad in [f64::NEG_INFINITY, f64::NAN] {
        set(&mut resource, &[1, 2, 2], Float(bad));
        collector.on_entity(1, &manager, &resource, EntityOp::UPDATED);
        assert_eq!(
            collector.terminal_stats(Some(&manager))[0].teamfight_participation,
            0.0
        );
    }
    collector.on_game_end(&replay);
    set(&mut resource, &[1, 2, 2], Float(0.75));
    set(&mut resource, &[1, 2, 3], Signed(1));
    collector.on_entity(2, &manager, &resource, EntityOp::UPDATED);
    // Preserve each counter's last valid value across replacement and deletion.
    let mut replacement = entity(schema, DIRE);
    set(&mut replacement, &[0, 3, 10], Signed(8));
    collector.on_entity(2, &manager, &replacement, EntityOp::CREATED);
    collector.on_entity(3, &manager, &replacement, EntityOp::DELETED);
    let stats = collector.terminal_stats(Some(&manager));
    assert_eq!(
        stats[0],
        IntervalPlayerStats {
            camps_stacked: 6,
            tower_kills: 8,
            teamfight_participation: 0.75,
            firstblood_claimed: 1,
            ..Default::default()
        }
    );
    assert_eq!(stats[1], IntervalPlayerStats::default());
    collector.on_entity(4, &manager, &resource, EntityOp::DELETED);
    assert_eq!(
        collector.terminal_stats(Some(&manager)),
        [IntervalPlayerStats::default(); 10]
    );
}

#[test]
fn waits_for_mapped_teams() {
    let mut collector = GoldLedgerCollector::default();
    collector.players.push(PlayerSlot {
        team: TEAM_RADIANT,
        ..Default::default()
    });
    team_frame(&mut collector, 10, 80);
    let mut replay = Replay::default();
    replay.tick = 11;
    replay.clock.tick_start_raw_s = Some(1000);
    collector.on_tick_start(&replay, 100);
    collector.players.push(PlayerSlot {
        team: TEAM_DIRE,
        ..Default::default()
    });
    replay.clock.raw_time_s = Some(1000);
    replay.clock.game_time_s = Some(0);
    collector.on_tick_start(&replay, 101);
    assert!(collector.intervals.is_empty());
    collector.teams[1].observe(None, 12, FrameValues::default(), true);
    replay.tick = 13;
    replay.clock.game_time_s = Some(1);
    collector.on_tick_start(&replay, 102);
    assert_eq!(
        collector
            .intervals
            .iter()
            .map(|row| (row.tick, row.time_s, row.player_slot, row.gold))
            .collect::<Vec<_>>(),
        [(13, 0, 0, 80), (13, 0, 128, 0)]
    );
    // Terminal flush can still read the surviving team after a deletion.
    collector.teams[0].present = false;
    replay.clock.combat_log_time_s = Some(75);
    collector.on_game_end(&replay);
    assert_eq!(collector.intervals.len(), 3);
    assert_eq!(
        (
            collector.intervals[2].time_s,
            collector.intervals[2].player_id
        ),
        (60, 1)
    );
}

#[test]
fn tracks_hero_name_ownership() {
    use crate::proto::CsvcMsgCreateStringTable;
    use crate::schema::FieldValue::Signed;
    use crate::state::string_table::StringTables;
    let schema = schema();
    let mut collector = GoldLedgerCollector::default();
    let mut hero = entity(&schema, HERO);
    set(&mut hero, &[0], Signed(-1));
    set(&mut hero, &[1], Signed(0));
    set(&mut hero, &[2, 1], Signed(0));
    collector.on_hero_entity(&schema, None, &hero, EntityOp::CREATED);
    assert_eq!(collector.hero_names.name(0), "npc_dota_hero_queen_of_pain");

    let mut tables = StringTables::default();
    let table = tables
        .create(&CsvcMsgCreateStringTable {
            name: Some("EntityNames".into()),
            num_entries: Some(1),
            // Entry zero, literal key "1", no user data.
            string_data: Some(vec![0x8b, 0x01, 0x00]),
            ..Default::default()
        })
        .unwrap();
    collector.on_hero_entity(&schema, Some(table), &hero, EntityOp::UPDATED);
    assert_eq!(collector.hero_names.name(0), "1");
    set(&mut hero, &[2, 0], Signed(555));
    set(&mut hero, &[1], Signed(1));
    collector.on_hero_entity(&schema, None, &hero, EntityOp::UPDATED);
    assert_eq!(
        (collector.hero_names.name(0), collector.hero_names.name(1)),
        ("", "1")
    );
    let mut reconnect = entity(&schema, HERO);
    set(&mut reconnect, &[1], Signed(1));
    set(&mut reconnect, &[2, 0], Signed(555));
    reconnect.index = 3;
    collector.on_hero_entity(&schema, Some(table), &reconnect, EntityOp::CREATED);
    collector.on_hero_entity(&schema, None, &hero, EntityOp::DELETED);
    assert_eq!(collector.hero_names.name(1), "npc_dota_hero_queen_of_pain");

    let mut replacement = entity(&schema, HERO);
    replacement.index = reconnect.index;
    replacement.serial += 1;
    set(&mut replacement, &[0], Signed(3));
    set(&mut replacement, &[2, 0], Signed(0));
    collector.on_hero_entity(&schema, Some(table), &replacement, EntityOp::CREATED);
    collector.on_hero_entity(&schema, None, &reconnect, EntityOp::DELETED);
    assert_eq!(
        (collector.hero_names.name(1), collector.hero_names.name(3)),
        ("", "1")
    );
}

#[test]
fn reads_partially_decoded_scalars() {
    use crate::proto::{
        CDemoClassInfo, CsvcMsgCreateStringTable, CsvcMsgPacketEntities, CsvcMsgServerInfo,
        c_demo_class_info::ClassT,
    };
    use crate::state::{entities::EntityError, string_table::StringTables};
    let mut tables = StringTables::default();
    tables
        .create(&CsvcMsgCreateStringTable {
            name: Some("instancebaseline".into()),
            num_entries: Some(1),
            // One empty baseline (FieldPathEncodeFinish) for class zero.
            string_data: Some(vec![0x83, 1, 0x18, 0, 0x20, 0]),
            ..Default::default()
        })
        .unwrap();
    // The final delta writes team slot, participation and first blood, then is
    // truncated before earned gold. A failed CREATE has the same wire identity.
    let update = [0, 0x1b, 0xb3, 1, 0x10, 0x90, 0, 0, 0, 0xd0, 0xf, 1];
    let replacement = [
        0x80, 2, 0, 0, 0x6c, 0xcc, 6, 0x40, 0x40, 2, 0, 0, 0x60, 0x3f, 8,
    ];
    for (truncated, expected) in [
        (update.as_slice(), (0.75, 2)),
        (replacement.as_slice(), (0.25, 1)),
    ] {
        let mut manager = EntityManager::new(schema());
        manager
            .on_server_info(&CsvcMsgServerInfo {
                max_classes: Some(1),
                ..Default::default()
            })
            .unwrap();
        manager.on_class_info(
            &CDemoClassInfo {
                classes: vec![ClassT {
                    class_id: Some(0),
                    network_name: Some(RESOURCE.into()),
                    ..Default::default()
                }],
            },
            &tables,
        );
        let mut collector = GoldLedgerCollector::default();
        let mut apply = |bytes: &[u8]| {
            manager.try_on_packet_entities(
                &CsvcMsgPacketEntities {
                    updated_entries: Some(1),
                    legacy_is_delta: Some(true),
                    entity_data: Some(bytes.to_vec()),
                    ..Default::default()
                },
                |manager, entity, op, _| {
                    collector.on_entity(1, manager, entity, op);
                    Ok::<_, EntityError>(())
                },
            )
        };
        // CREATE slot zero, select Radiant in row zero. UPDATE sets the team
        // slot to zero, participation to 0.25 and first blood to one.
        apply(&[0x80, 2, 0, 0, 0x6c, 0xcc, 7, 0x20, 2]).unwrap();
        apply(&[0, 0x1b, 0xb3, 1, 0x10, 8, 0, 0, 0, 0xd0, 0x47, 0]).unwrap();
        assert!(matches!(
            apply(truncated),
            Err(EntityError::Fields { phase: "delta", .. })
        ));
        let stats = collector.terminal_stats(Some(&manager))[0];
        assert_eq!(
            (stats.teamfight_participation, stats.firstblood_claimed),
            expected
        );
    }
}

#[test]
fn samples_minute_counter_series_and_rounds_half_up() {
    use crate::schema::FieldValue::{Float, Signed};
    let manager = EntityManager::new(schema());
    let schema = manager.schema();
    let mut collector = GoldLedgerCollector::default();
    let mut resource = entity(schema, RESOURCE);
    let mut team = entity(schema, RADIANT);
    set(&mut resource, &[0, 0, 0], Signed(2));
    set(&mut resource, &[1, 0, 1], Signed(0));
    collector.on_entity(1, &manager, &resource, EntityOp::CREATED);

    set(&mut team, &[0, 0, 9], Signed(3));
    set(&mut team, &[0, 0, 11], Float(124.5));
    set(&mut team, &[0, 0, 12], Float(840.4));
    collector.on_entity(1, &manager, &team, EntityOp::CREATED);

    let mut replay = Replay::default();
    replay.clock.game_time_s = Some(0);
    collector.on_tick_start(&replay, 10);

    set(&mut team, &[0, 0, 11], Float(f64::NAN));
    set(&mut team, &[0, 0, 12], Float(f64::INFINITY));
    collector.on_entity(2, &manager, &team, EntityOp::UPDATED);
    replay.tick = 20;
    replay.clock.game_time_s = Some(60);
    collector.on_tick_start(&replay, 100);
    replay.tick = 21;
    collector.on_tick_start(&replay, 101);

    set(&mut team, &[0, 0, 11], Float(1e20));
    set(&mut team, &[0, 0, 12], Float(-1e20));
    collector.on_entity(3, &manager, &team, EntityOp::UPDATED);
    replay.tick = 30;
    replay.clock.game_time_s = Some(120);
    collector.on_tick_start(&replay, 200);
    replay.tick = 31;
    collector.on_tick_start(&replay, 201);

    assert_eq!(collector.intervals.len(), 3);
    assert_eq!(
        (
            collector.intervals[0].camps_stacked,
            collector.intervals[0].tower_damage,
            collector.intervals[0].hero_damage,
        ),
        (Some(3), Some(125), Some(840))
    );
    assert_eq!(
        (
            collector.intervals[1].camps_stacked,
            collector.intervals[1].tower_damage,
            collector.intervals[1].hero_damage,
        ),
        (Some(3), None, None)
    );
    assert_eq!(
        (
            collector.intervals[2].camps_stacked,
            collector.intervals[2].tower_damage,
            collector.intervals[2].hero_damage,
        ),
        (Some(3), None, None)
    );
}

#[test]
fn team_touch_gating_respects_entity_identity() {
    use crate::binary::BitReader;
    use crate::schema::FieldReader;
    use crate::schema::FieldValue::Signed;

    let manager = EntityManager::new(schema());
    let schema = manager.schema();
    let mut collector = GoldLedgerCollector::default();
    let mut team = entity(schema, RADIANT);
    set(&mut team, &[0, 0, 4], Signed(100));
    collector.on_entity(1, &manager, &team, EntityOp::CREATED);
    assert_eq!(collector.teams[0].values(false).unwrap()[0].gold, 100);

    // Same entity with an empty delta touches cached values and shifts `previous` pre-horn.
    set(&mut team, &[0, 0, 4], Signed(200));
    let mut reader = BitReader::new(&[0x01]); // Finish immediately -> empty updated_paths
    FieldReader::new()
        .read_fields(
            &mut reader,
            schema,
            team.serializer.unwrap(),
            &mut team.state,
        )
        .unwrap();
    assert_eq!(team.state.updated_paths(), Some(&[][..]));
    collector.on_entity(2, &manager, &team, EntityOp::UPDATED);
    assert_eq!(collector.teams[0].values(false).unwrap()[0].gold, 100);
    assert_eq!(collector.teams[0].values(true).unwrap()[0].gold, 100);

    // A different entity identity must bypass `touch` and re-read state.
    let mut replacement = entity(schema, RADIANT);
    replacement.serial += 1;
    set(&mut replacement, &[0, 0, 4], Signed(250));
    let mut reader = BitReader::new(&[0x01]);
    FieldReader::new()
        .read_fields(
            &mut reader,
            schema,
            replacement.serializer.unwrap(),
            &mut replacement.state,
        )
        .unwrap();
    collector.on_entity(3, &manager, &replacement, EntityOp::UPDATED);
    assert_eq!(collector.teams[0].values(false).unwrap()[0].gold, 250);
    assert_eq!(collector.teams[0].values(true).unwrap()[0].gold, 100);

    // Schema reset invalidates `last_entity` so a subsequent empty delta re-reads.
    collector.on_schema(schema);
    set(&mut replacement, &[0, 0, 4], Signed(325));
    let mut reader = BitReader::new(&[0x01]);
    FieldReader::new()
        .read_fields(
            &mut reader,
            schema,
            replacement.serializer.unwrap(),
            &mut replacement.state,
        )
        .unwrap();
    collector.on_entity(4, &manager, &replacement, EntityOp::UPDATED);
    assert_eq!(collector.teams[0].values(false).unwrap()[0].gold, 325);
}

#[test]
fn gates_counters_on_updated_paths_and_tracks_dirty_team() {
    use crate::binary::BitReader;
    use crate::schema::FieldReader;
    use crate::schema::FieldValue::Signed;

    let manager = EntityManager::new(schema());
    let schema = manager.schema();
    let mut collector = GoldLedgerCollector::default();
    let mut team = entity(schema, RADIANT);
    set(&mut team, &[0, 0, 4], Signed(100));
    set(&mut team, &[0, 0, 9], Signed(3));
    collector.on_entity(1, &manager, &team, EntityOp::CREATED);
    assert_eq!(collector.teams[0].counters[0][0], 3);

    // An `UPDATED` without counter paths leaves cached terminal counters untouched.
    set(&mut team, &[0, 0, 4], Signed(500));
    set(&mut team, &[0, 0, 9], Signed(9));
    let mut reader = BitReader::new(&[0x01]);
    FieldReader::new()
        .read_fields(
            &mut reader,
            schema,
            team.serializer.unwrap(),
            &mut team.state,
        )
        .unwrap();
    collector.on_entity(2, &manager, &team, EntityOp::UPDATED);
    assert_eq!(collector.teams[0].counters[0][0], 3);

    // Marking a live post-horn team dirty defers reading until `take_dirty` materializes it.
    collector.teams[0].mark_dirty((team.index, team.serial), 60);
    assert!(collector.teams[0].is_dirty());
    assert_eq!(collector.teams[0].values(false).unwrap()[0].gold, 100);
    let (dirty_tick, dirty_identity) = collector.teams[0].take_dirty().unwrap();
    assert_eq!(
        (dirty_tick, dirty_identity),
        (60, (team.index, team.serial))
    );
    assert!(!collector.teams[0].is_dirty());

    // Displacing a dirty team entity materializes its final frame before drop.
    set(&mut team, &[0, 0, 4], Signed(777));
    collector.teams[0].mark_dirty((team.index, team.serial), 90);
    collector.on_displaced(schema, &team);
    assert!(!collector.teams[0].is_dirty());
    assert_eq!(collector.teams[0].values(false).unwrap()[0].gold, 777);
}
