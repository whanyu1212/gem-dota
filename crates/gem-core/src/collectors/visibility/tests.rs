use super::*;
use crate::binary::BitReader;
use crate::proto::{
    CDemoClassInfo, CDemoSendTables, CsvcMsgCreateStringTable, CsvcMsgFlattenedSerializer,
    CsvcMsgPacketEntities, CsvcMsgServerInfo, ProtoFlattenedSerializerFieldT,
    ProtoFlattenedSerializerT, c_demo_class_info::ClassT,
};
use crate::schema::{FieldReader, FieldState, FieldValue, parse_send_tables};
use crate::state::entities::EntityManager;
use prost::Message;

fn replay() -> Replay {
    let names = [
        "OddNpc",
        "CDOTA_DataRadiant",
        "CDOTADataDire",
        "m_iDayTimeVisionRange",
        "m_iTeamNum",
        "m_bNPCVisibleState",
        "int32",
        "uint64[256]",
        "CDOTAPlayerController",
        "m_nPlayerID",
        "m_iPlayerID",
        "m_hAssignedHero",
        "CDOTA_PlayerResource",
        "Row",
        "m_vecPlayerData",
        "m_vecPlayerTeamData",
        "m_iPlayerTeam",
        "m_iTeamSlot",
        "m_hSelectedHero",
        "m_pEntity",
        "Identity",
        "Identity*",
        "m_nameStringTableIndex",
        "m_nameStringableIndex",
    ];
    let field = |name, ty| ProtoFlattenedSerializerFieldT {
        var_name_sym: Some(name),
        var_type_sym: Some(ty),
        ..Default::default()
    };
    let nested = |name, ty, target| ProtoFlattenedSerializerFieldT {
        field_serializer_name_sym: Some(target),
        ..field(name, ty)
    };
    let serializer = |name, fields| ProtoFlattenedSerializerT {
        serializer_name_sym: Some(name),
        fields_index: fields,
        ..Default::default()
    };
    let flat = CsvcMsgFlattenedSerializer {
        symbols: names.map(String::from).to_vec(),
        fields: vec![
            field(3, 6),
            field(4, 6),
            field(5, 7),
            field(9, 6),
            field(10, 6),
            field(11, 6),
            nested(14, 13, 13),
            nested(15, 13, 13),
            field(16, 6),
            field(17, 6),
            field(18, 6),
            nested(19, 21, 20),
            field(22, 6),
            field(23, 6),
        ],
        serializers: vec![
            serializer(0, vec![0, 1, 11]),
            serializer(1, vec![2]),
            serializer(2, vec![2]),
            serializer(8, vec![3, 4, 5]),
            serializer(12, vec![6, 7]),
            serializer(13, vec![8, 9, 10]),
            serializer(20, vec![12, 13]),
        ],
        ..Default::default()
    };
    let tables = CDemoSendTables {
        data: Some(flat.encode_length_delimited_to_vec()),
    };
    let schema = parse_send_tables(&tables.encode_to_vec(), 7000, &[]).unwrap();
    let mut replay = Replay::default();
    replay.entity_manager = Some(EntityManager::new(schema));
    replay
}

fn entity(replay: &Replay, name: &str, index: u32, serial: u32) -> Entity {
    Entity {
        index,
        serial,
        class_id: 0,
        class_name: name.into(),
        serializer: replay
            .entity_manager
            .as_ref()
            .unwrap()
            .schema()
            .serializer_id(name),
        active: true,
        state: FieldState::new(),
    }
}

fn set(entity: &mut Entity, indices: &[i32], value: u64) {
    entity
        .state
        .set(
            &FieldPath::try_from(indices).unwrap(),
            FieldValue::Unsigned(value),
        )
        .unwrap();
}

#[derive(Default)]
struct Harness {
    vis: VisibilityCollector,
    players: CanonicalHeroes,
}

impl Harness {
    fn on_schema(&mut self, schema: &SendTableSchema) {
        self.players.on_schema(schema);
        self.vis.on_schema(schema);
    }

    fn on_packet_end(&mut self, r: &Replay) {
        self.vis.on_packet_end(r, &self.players);
    }

    fn finish(self) -> VisibilityRecords {
        self.vis.finish()
    }
}

fn send(c: &mut Harness, r: &Replay, entity: &Entity, op: EntityOp) {
    let schema = r.entity_manager.as_ref().unwrap().schema();
    match entity.class_name.as_ref() {
        "CDOTAPlayerController" => {
            let (_, changed) = c.players.observe_controller(schema, entity, op);
            if changed {
                c.vis.mark_dirty();
            }
        }
        "CDOTA_PlayerResource" => {
            c.players.observe_resource(entity, op);
            c.vis.mark_dirty();
        }
        _ => {}
    }
    c.vis.on_entity(r.tick, entity, op);
}

#[test]
fn samples_packet_end_words() {
    use VisibilityState::{Hidden, Unknown, Visible};
    let r = replay();
    let mut c = Harness::default();
    c.on_schema(r.entity_manager.as_ref().unwrap().schema());
    for index in [64, 63, 0] {
        send(
            &mut c,
            &r,
            &entity(&r, "OddNpc", index, 1),
            EntityOp::CREATED_ENTERED,
        );
    }
    let mut radiant = entity(&r, "CDOTA_DataRadiant", 101, 1);
    set(&mut radiant, &[0, 0], (1 << 63) | 1);
    set(&mut radiant, &[0, 1], 0);
    send(&mut c, &r, &radiant, EntityOp::CREATED_ENTERED);
    let mut dire = entity(&r, "CDOTADataDire", 102, 1);
    set(&mut dire, &[0, 1], 1);
    send(&mut c, &r, &dire, EntityOp::CREATED_ENTERED);
    c.on_packet_end(&r);
    let events = c.finish().entity_events;
    let states: Vec<_> = events
        .iter()
        .map(|e| (e.entity_index, e.radiant_state, e.dire_state))
        .collect();
    assert_eq!(
        states,
        [
            (0, Visible, Unknown),
            (63, Visible, Unknown),
            (64, Hidden, Visible)
        ]
    );
}

#[test]
fn coalesces_entity_lifetimes() {
    let mut r = replay();
    let mut c = Harness::default();
    c.on_schema(r.entity_manager.as_ref().unwrap().schema());
    let mut npc = entity(&r, "OddNpc", 9, 1);
    set(&mut npc, &[1], 2);
    send(&mut c, &r, &npc, EntityOp::CREATED_ENTERED);
    c.on_packet_end(&r);
    r.tick = 10;
    send(&mut c, &r, &npc, EntityOp::LEFT);
    c.on_packet_end(&r);
    send(&mut c, &r, &npc, EntityOp::UPDATED_ENTERED);
    c.on_packet_end(&r);
    r.tick = 11;
    set(&mut npc, &[1], 3);
    send(&mut c, &r, &npc, EntityOp::UPDATED);
    c.on_packet_end(&r);
    r.tick = 12;
    npc.serial = 2;
    send(&mut c, &r, &npc, EntityOp::CREATED_ENTERED);
    c.on_packet_end(&r);
    let transient = entity(&r, "OddNpc", 10, 1);
    send(&mut c, &r, &transient, EntityOp::CREATED_ENTERED);
    c.on_packet_end(&r);
    send(&mut c, &r, &transient, EntityOp::DELETED_LEFT);
    c.on_packet_end(&r);
    let events = c.finish().entity_events;
    let rows: Vec<_> = events
        .iter()
        .map(|e| (e.tick, e.entity_serial, e.active, e.team))
        .collect();
    assert_eq!(
        rows,
        [
            (0, 1, true, Some(2)),
            (11, 1, true, Some(3)),
            (12, 1, false, Some(3)),
            (12, 2, true, Some(3))
        ]
    );
    assert!(
        events
            .iter()
            .all(|e| e.class_name.as_ref() == "OddNpc" && e.npc_name.as_ref() == "OddNpc")
    );
}

#[test]
fn samples_trimmed_live_mask() {
    let mut r = replay();
    let mut c = Harness::default();
    let manager = r.entity_manager.as_ref().unwrap();
    c.on_schema(manager.schema());
    let mut team = entity(&r, "CDOTADataDire", 42, 1);
    set(&mut team, &[0, 1], 1);
    let mut npc = entity(&r, "OddNpc", 64, 2);
    send(&mut c, &r, &team, EntityOp::CREATED_ENTERED);
    send(&mut c, &r, &npc, EntityOp::CREATED_ENTERED);
    c.on_packet_end(&r);

    // PlusOne, Finish, uint64 value 1: trim the mask at its root, without a
    // watched element write. Its bit is re-read on the next metadata sample.
    r.tick = 5;
    FieldReader::new()
        .read_fields(
            &mut BitReader::new(&[0x0a, 0]),
            manager.schema(),
            team.serializer.unwrap(),
            &mut team.state,
        )
        .unwrap();
    send(&mut c, &r, &team, EntityOp::UPDATED);
    c.on_packet_end(&r);
    r.tick = 6;
    set(&mut npc, &[1], 3);
    send(&mut c, &r, &npc, EntityOp::UPDATED);
    c.on_packet_end(&r);
    let rows: Vec<_> = c
        .finish()
        .entity_events
        .into_iter()
        .map(|e| (e.tick, e.dire_state))
        .collect();
    assert_eq!(
        rows,
        [(0, VisibilityState::Visible), (6, VisibilityState::Unknown)]
    );
}

#[test]
fn prefers_transmitted_npc_names() {
    let mut r = replay();
    // Sequential index zero, literal table key "1", no user data.
    r.string_tables
        .create(&CsvcMsgCreateStringTable {
            name: Some("EntityNames".into()),
            num_entries: Some(1),
            string_data: Some(vec![0x8b, 0x01, 0]),
            ..Default::default()
        })
        .unwrap();
    let mut c = Harness::default();
    c.on_schema(r.entity_manager.as_ref().unwrap().schema());
    let mut npc = entity(&r, "OddNpc", 8, 2);
    set(&mut npc, &[2, 0], 55);
    set(&mut npc, &[2, 1], 0);
    send(&mut c, &r, &npc, EntityOp::CREATED_ENTERED);
    c.on_packet_end(&r);
    let records = c.finish();
    assert_eq!(records.entity_events[0].npc_name.as_ref(), "1");
}

fn spawn_heroes(r: &mut Replay, count: u8) {
    // Materialize heroes in the manager for serial-checked handle lookup.
    let manager = r.entity_manager.as_mut().unwrap();
    r.string_tables
        .create(&CsvcMsgCreateStringTable {
            name: Some("instancebaseline".into()),
            num_entries: Some(1),
            string_data: Some(vec![0x8b, 0x01, 0]),
            ..Default::default()
        })
        .unwrap();
    manager
        .on_server_info(&CsvcMsgServerInfo {
            max_classes: Some(1),
            ..Default::default()
        })
        .unwrap();
    manager.on_class_info(
        &CDemoClassInfo {
            classes: vec![ClassT {
                class_id: Some(1),
                network_name: Some("CDOTA_Unit_Hero_QueenOfPain".into()),
                ..Default::default()
            }],
        },
        &r.string_tables,
    );
    for index in 0..count {
        manager
            .on_packet_entities(
                &CsvcMsgPacketEntities {
                    updated_entries: Some(1),
                    legacy_is_delta: Some(true),
                    // Single create at a small slot index, class one, serial one.
                    entity_data: Some(vec![0x80 | index, 0x03, 0, 0, 0]),
                    ..Default::default()
                },
                |_, _| {},
            )
            .unwrap();
    }
}

#[test]
fn remaps_canonical_hero_handles() {
    let mut r = replay();
    spawn_heroes(&mut r, 1);
    let mut c = Harness::default();
    c.on_schema(r.entity_manager.as_ref().unwrap().schema());
    let mut resource = entity(&r, "CDOTA_PlayerResource", 100, 0);
    for row in 1..=10 {
        set(&mut resource, &[0, row, 0], 2);
        set(&mut resource, &[1, row, 1], 0);
    }
    set(&mut resource, &[1, 1, 2], 1 << 14);
    send(&mut c, &r, &resource, EntityOp::CREATED_ENTERED);
    c.on_packet_end(&r);

    // A valid controller handle masks the PlayerResource even if its serial is stale.
    let mut controller = entity(&r, "CDOTAPlayerController", 200, 0);
    set(&mut controller, &[1], 0);
    set(&mut controller, &[2], 2 << 14);
    r.tick = 7;
    send(&mut c, &r, &controller, EntityOp::CREATED_ENTERED);
    c.on_packet_end(&r);
    set(&mut controller, &[2], 0xff_ffff);
    send(&mut c, &r, &controller, EntityOp::UPDATED);
    c.on_packet_end(&r);
    r.tick = 9;
    set(&mut controller, &[2], 2 << 14);
    send(&mut c, &r, &controller, EntityOp::UPDATED);
    c.on_packet_end(&r);
    r.tick = 11;
    send(&mut c, &r, &controller, EntityOp::DELETED_LEFT);
    c.on_packet_end(&r);
    let events = c.finish().hero_events;
    let rows: Vec<_> = events
        .iter()
        .map(|e| (e.tick, e.player_id, e.entity_index, e.entity_serial))
        .collect();
    assert_eq!(rows, [(0, 0, 0, 1), (9, 0, 0, 1), (11, 0, 0, 1)]);
    assert!(
        events
            .iter()
            .all(|e| e.hero_name.as_ref() == "npc_dota_hero_queenofpain")
    );
}

#[test]
fn preserves_replaced_controller_assignments() {
    let mut r = replay();
    spawn_heroes(&mut r, 3);
    let mut c = Harness::default();
    c.on_schema(r.entity_manager.as_ref().unwrap().schema());
    let mut controller = entity(&r, "CDOTAPlayerController", 50, 7);
    // A fresh create may reuse both the controller's slot and its serial.
    let mut replacement = entity(&r, "CDOTAPlayerController", 50, 7);
    set(&mut controller, &[0], 0);
    set(&mut controller, &[2], 1 << 14);
    send(&mut c, &r, &controller, EntityOp::CREATED_ENTERED);
    c.on_packet_end(&r);
    r.tick = 1;
    controller.active = false;
    send(&mut c, &r, &controller, EntityOp::LEFT);
    c.on_packet_end(&r);
    r.tick = 2;
    set(&mut replacement, &[0], 1);
    set(&mut replacement, &[2], (1 << 14) | 1);
    send(&mut c, &r, &replacement, EntityOp::CREATED_ENTERED);
    c.on_packet_end(&r);
    r.tick = 3;
    set(&mut replacement, &[2], (1 << 14) | 2);
    send(&mut c, &r, &replacement, EntityOp::UPDATED);
    c.on_packet_end(&r);
    // Rebinding slot zero to the still-live replacement makes both slots
    // follow subsequent mutations of that controller.
    r.tick = 4;
    set(&mut replacement, &[0], 0);
    send(&mut c, &r, &replacement, EntityOp::UPDATED);
    c.on_packet_end(&r);
    r.tick = 5;
    set(&mut replacement, &[2], (1 << 14) | 1);
    send(&mut c, &r, &replacement, EntityOp::UPDATED);
    c.on_packet_end(&r);
    let rows: Vec<_> = c
        .finish()
        .hero_events
        .into_iter()
        .map(|e| (e.tick, e.player_id, e.entity_index))
        .collect();
    assert_eq!(
        rows,
        [
            (0, 0, 0),
            (2, 1, 1),
            (3, 1, 1),
            (3, 1, 2),
            (4, 0, 0),
            (4, 0, 2),
            (5, 0, 2),
            (5, 0, 1),
            (5, 1, 2),
            (5, 1, 1),
        ]
    );
}

#[test]
fn preserves_partial_resource_slots() {
    let r = replay();
    let mut players = CanonicalHeroes::default();
    players.on_schema(r.entity_manager.as_ref().unwrap().schema());
    let mut pr = entity(&r, "CDOTA_PlayerResource", 100, 0);
    set(&mut pr, &[0, 0, 0], 14);
    set(&mut pr, &[1, 0, 1], 0);
    set(&mut pr, &[0, 1, 0], 3);
    set(&mut pr, &[1, 1, 1], 4);
    set(&mut pr, &[1, 1, 2], 3);
    players.observe_resource(&pr, EntityOp::CREATED_ENTERED);
    assert_eq!((players.resource_index(0), players.team_slot(0)), (0, 4));
    assert_eq!(players.resource_indices(), None);
    assert_eq!(players.current_selection(1), None);
    assert_eq!(players.observed_team_slot(0, 3), None);
    for row in 2..=10 {
        set(&mut pr, &[0, row, 0], 3);
        set(&mut pr, &[1, row, 1], (row % 5) as u64);
    }
    players.observe_resource(&pr, EntityOp::UPDATED);
    assert_eq!(
        players.resource_indices(),
        Some([1, 2, 3, 4, 5, 6, 7, 8, 9, 10])
    );
    assert_eq!(players.observed_team_slot(0, 3), Some(4));
    assert_eq!(players.current_selection(0), Some(3));
    assert_eq!(players.observed_team_slot(0, 2), None);

    // Losing the last row does not move any earlier slots or hero handles.
    // Both the gap and its restoration must invalidate packet histories.
    let before = players.generation();
    set(&mut pr, &[0, 10, 0], 14);
    players.observe_resource(&pr, EntityOp::UPDATED);
    assert_eq!(players.observed_team_slot(9, 3), None);
    assert_eq!(players.current_selection(0), None);
    assert_ne!(players.generation(), before);
    let gap = players.generation();
    set(&mut pr, &[0, 10, 0], 3);
    players.observe_resource(&pr, EntityOp::UPDATED);
    assert_eq!(players.observed_team_slot(9, 3), Some(0));
    assert_ne!(players.generation(), gap);
    let restored = players.generation();
    set(&mut pr, &[0, 1, 0], 2);
    players.observe_resource(&pr, EntityOp::UPDATED);
    assert_ne!(players.generation(), restored);
    assert_eq!(players.observed_team_slot(0, 3), None);
    assert_eq!(players.observed_team_slot(0, 2), Some(4));
    set(&mut pr, &[0, 1, 0], 14);
    players.observe_resource(&pr, EntityOp::UPDATED);
    assert_eq!(players.observed_team_slot(0, 2), None);
    assert_eq!((players.resource_index(0), players.team_slot(0)), (1, 2));
    assert_eq!((players.resource_index(9), players.team_slot(9)), (10, 0));
}

#[test]
fn word_diff_only_emits_flipped_slots() {
    let mut r = replay();
    let mut c = Harness::default();
    c.on_schema(r.entity_manager.as_ref().unwrap().schema());

    let mut npc_a = entity(&r, "OddNpc", 1, 1);
    set(&mut npc_a, &[1], 2);
    let mut npc_b = entity(&r, "OddNpc", 2, 1);
    set(&mut npc_b, &[1], 3);
    let mut radiant = entity(&r, "CDOTA_DataRadiant", 200, 1);
    set(&mut radiant, &[0, 0], 1 << 1);

    r.tick = 10;
    send(&mut c, &r, &npc_a, EntityOp::CREATED_ENTERED);
    send(&mut c, &r, &npc_b, EntityOp::CREATED_ENTERED);
    send(&mut c, &r, &radiant, EntityOp::CREATED_ENTERED);
    c.on_packet_end(&r);

    // Flip only bit 2 (npc_b); bit 1 (npc_a) stays visible.
    r.tick = 20;
    set(&mut radiant, &[0, 0], (1 << 1) | (1 << 2));
    send(&mut c, &r, &radiant, EntityOp::UPDATED);
    c.on_packet_end(&r);

    let events: Vec<_> = c
        .finish()
        .entity_events
        .into_iter()
        .map(|e| (e.tick, e.entity_index, e.radiant_state))
        .collect();
    assert_eq!(
        events,
        [
            (10, 1, VisibilityState::Visible),
            (10, 2, VisibilityState::Hidden),
            (20, 2, VisibilityState::Visible),
        ]
    );
}

#[test]
fn controller_unrelated_update_reports_unchanged() {
    let r = replay();
    let schema = r.entity_manager.as_ref().unwrap().schema();
    let mut players = CanonicalHeroes::default();
    players.on_schema(schema);

    let mut ctrl = entity(&r, "CDOTAPlayerController", 5, 1);
    set(&mut ctrl, &[0], 3);
    set(&mut ctrl, &[2], (1 << 14) | 42);
    let (slot, changed) = players.observe_controller(schema, &ctrl, EntityOp::CREATED_ENTERED);
    assert_eq!((slot, changed), (Some(3), true));

    // Same values on a plain update should report unchanged while preserving the cached slot.
    let (slot, changed) = players.observe_controller(schema, &ctrl, EntityOp::UPDATED);
    assert_eq!((slot, changed), (Some(3), false));

    // Updating m_hAssignedHero marks the binding changed.
    set(&mut ctrl, &[2], (1 << 14) | 99);
    let (slot, changed) = players.observe_controller(schema, &ctrl, EntityOp::UPDATED);
    assert_eq!((slot, changed), (Some(3), true));
    assert_eq!(players.handle(3), Some((1 << 14) | 99));

    // Another controller taking over slot 3 must allow the original controller to reclaim it.
    let mut other = entity(&r, "CDOTAPlayerController", 6, 1);
    set(&mut other, &[0], 3);
    set(&mut other, &[2], (1 << 14) | 77);
    assert_eq!(
        players.observe_controller(schema, &other, EntityOp::CREATED_ENTERED),
        (Some(3), true)
    );
    assert_eq!(players.handle(3), Some((1 << 14) | 77));

    // Even an unrelated update (empty updated_paths) reclaims slot 3 because `other` owns it.
    let mut reader = BitReader::new(&[0x01]); // Finish immediately -> empty updated_paths
    FieldReader::new()
        .read_fields(
            &mut reader,
            schema,
            ctrl.serializer.unwrap(),
            &mut ctrl.state,
        )
        .unwrap();
    assert_eq!(ctrl.state.updated_paths(), Some(&[][..]));
    assert_eq!(
        players.observe_controller(schema, &ctrl, EntityOp::UPDATED),
        (Some(3), true)
    );
    assert_eq!(players.handle(3), Some((1 << 14) | 99));

    // Now that `ctrl` owns slot 3 again, an empty updated_paths update hits the fast path.
    assert_eq!(
        players.observe_controller(schema, &ctrl, EntityOp::UPDATED),
        (Some(3), false)
    );
}
