//! Drive real entity deltas and packet boundaries, following Manta entity.go.

use super::*;
use crate::binary::test_bits::Bits;
use crate::collectors::EntityCollectors;
use crate::proto::{
    CDemoClassInfo, CDemoSendTables, CsvcMsgCreateStringTable, CsvcMsgFlattenedSerializer,
    CsvcMsgPacketEntities, CsvcMsgServerInfo, CsvcMsgUpdateStringTable,
    ProtoFlattenedSerializerFieldT, ProtoFlattenedSerializerT, c_demo_class_info::ClassT,
};
use crate::replay::{Replay, ReplayObserver};
use crate::schema::parse_send_tables;
use crate::state::entities::{EntityError, EntityManager};
use prost::Message;

const HERO: u32 = 1;
const ITEM: u32 = 2;
const CONTROLLER: u32 = 3;
const OTHER_HERO: u32 = 4;

impl Bits {
    fn key(&mut self, name: &str) {
        self.put(3, 3); // next index, literal key
        for byte in name.bytes().chain([0]) {
            self.put(u32::from(byte), 8);
        }
    }

    fn names(name: &str) -> Vec<u8> {
        let mut bits = Self::default();
        bits.key(name);
        bits.put(0, 1);
        bits.bytes
    }
}

struct Fixture {
    replay: Replay,
    collectors: EntityCollectors,
    forward_with_state: bool,
}

impl Fixture {
    fn new() -> Self {
        let symbols = [
            "CDOTA_Unit_Hero_Axe",
            "CDOTA_Item_Ward_Dispenser",
            "CDOTAPlayerController",
            "Identity",
            "uint32",
            "uint32[17]",
            "Identity*",
            "m_hItems",
            "m_nPlayerID",
            "m_iCurrentCharges",
            "m_iSecondaryCharges",
            "m_pEntity",
            "m_hAssignedHero",
            "m_nameStringTableIndex",
        ];
        let schema = CsvcMsgFlattenedSerializer {
            symbols: symbols.map(String::from).to_vec(),
            serializers: [vec![0, 1], vec![2, 3, 4], vec![1, 5], vec![6]]
                .into_iter()
                .enumerate()
                .map(|(i, fields_index)| ProtoFlattenedSerializerT {
                    serializer_name_sym: Some(i as i32),
                    fields_index,
                    ..Default::default()
                })
                .collect(),
            fields: [5, 4, 4, 4, 6, 4, 4]
                .into_iter()
                .enumerate()
                .map(|(i, ty)| ProtoFlattenedSerializerFieldT {
                    var_name_sym: Some(7 + i as i32),
                    var_type_sym: Some(ty),
                    field_serializer_name_sym: (ty == 6).then_some(3),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let tables = CDemoSendTables {
            data: Some(schema.encode_length_delimited_to_vec()),
        };
        let mut manager =
            EntityManager::new(parse_send_tables(&tables.encode_to_vec(), 7000, &[]).unwrap());
        manager
            .on_server_info(&CsvcMsgServerInfo {
                max_classes: Some(3),
                ..Default::default()
            })
            .unwrap();
        let mut replay = Replay::default();
        let mut baselines = Bits::default();
        for id in 0..3 {
            baselines.key(&id.to_string());
            baselines.put(1, 1);
            baselines.put(1, 17);
            baselines.put(1, 8); // one byte containing FieldPathEncodeFinish
        }
        replay
            .string_tables
            .create(&CsvcMsgCreateStringTable {
                name: Some("instancebaseline".into()),
                num_entries: Some(3),
                string_data: Some(baselines.bytes),
                ..Default::default()
            })
            .unwrap();
        manager.on_class_info(
            &CDemoClassInfo {
                classes: symbols[..3]
                    .iter()
                    .enumerate()
                    .map(|(i, name)| ClassT {
                        class_id: Some(i as i32),
                        network_name: Some((*name).into()),
                        ..Default::default()
                    })
                    .collect(),
            },
            &replay.string_tables,
        );
        let mut collectors = EntityCollectors::new([], 150).with_hero_inventory();
        collectors.on_schema(manager.schema());
        replay.entity_manager = Some(manager);
        let mut f = Self {
            replay,
            collectors,
            forward_with_state: false,
        };
        f.delta(HERO, Some((0, 0)), 7, 4, &[0]); // PlusTwo: m_nPlayerID
        f.delta(CONTROLLER, Some((2, 0)), 0, 2, &[0, HERO]);
        f.item(0, 3);
        f.slots(HERO, ITEM, NULL_HANDLE);
        f
    }

    // Each call submits one PacketEntities message. Only end() completes the outer packet.
    fn delta(
        &mut self,
        index: u32,
        create: Option<(u32, u32)>,
        paths: u32,
        width: usize,
        values: &[u32],
    ) {
        let mut bits = Bits::default();
        bits.put(index, 6);
        if let Some((class, serial)) = create {
            bits.put(2, 2);
            bits.put(class, 2);
            bits.put(serial, 17);
            bits.put(0, 8);
        } else {
            bits.put(0, 2);
        }
        bits.put(paths, width);
        bits.put(1, 2); // Finish
        for &value in values {
            let mut v = value;
            while v >= 128 {
                bits.put(v | 128, 8);
                v >>= 7;
            }
            bits.put(v, 8);
        }
        let replay = &mut self.replay;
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
                |manager, entity, op, displaced| {
                    if self.forward_with_state {
                        self.collectors.on_entity_with_state(
                            replay.tick,
                            &replay.clock,
                            manager,
                            entity,
                            op,
                        );
                        return Ok(());
                    }
                    self.collectors.on_entity_in_replay(
                        EntityReplayState {
                            manager,
                            tick: replay.tick,
                            clock: &replay.clock,
                            string_tables: &replay.string_tables,
                        },
                        entity,
                        op,
                        displaced,
                    );
                    Ok::<_, EntityError>(())
                },
            )
            .unwrap();
    }

    fn slots(&mut self, hero: u32, first: u32, second: u32) {
        // PushOneLeftDeltaOneRightZero then PlusOne: m_hItems.0000 and .0001.
        self.delta(hero, None, 91, 9, &[first, second]);
    }

    fn item(&mut self, serial: u32, charges: u32) {
        // Two PlusOnes then push down to m_pEntity.m_nameStringTableIndex.
        self.delta(ITEM, Some((1, serial)), 91 << 2, 10, &[charges, 1, 0]);
    }

    fn end(&mut self) {
        self.collectors.on_packet_end(&self.replay);
        self.replay.tick += 1;
    }

    fn at(&self, tick: u32) -> Option<(u32, HeroInventory)> {
        self.collectors
            .players
            .records
            .inventories
            .as_ref()
            .unwrap()[0]
            .at_tick(tick, "npc_dota_hero_axe")
    }
}

#[test]
fn transfer_and_charge_change_use_final_packet_state_in_either_order() {
    for charges_first in [false, true] {
        let mut f = Fixture::new();
        f.end();
        if charges_first {
            f.delta(ITEM, None, 0, 1, &[2]);
        }
        f.slots(HERO, NULL_HANDLE, ITEM);
        if !charges_first {
            f.delta(ITEM, None, 0, 1, &[2]);
        }
        f.end();
        f.delta(ITEM, None, 7, 4, &[0]); // secondary charge only
        f.end();
        for (tick, slot, charges, secondary) in [(0, 0, 3, 1), (1, 1, 2, 1), (2, 1, 2, 0)] {
            let (observed, inventory) = f.at(tick).unwrap();
            assert_eq!(observed, tick);
            assert_eq!(
                inventory.items,
                [InventoryItem {
                    slot,
                    handle: ITEM,
                    name: None,
                    charges: Some(charges),
                    secondary_charges: Some(secondary)
                }]
            );
        }
    }
}

#[test]
fn recycled_item_index_cannot_supply_charges_until_the_handle_changes() {
    let mut f = Fixture::new();
    f.end();
    f.item(1, 7);
    f.end();
    f.slots(HERO, (1 << 14) | ITEM, NULL_HANDLE);
    f.end();
    assert_eq!(f.at(0).unwrap().1.items[0].charges, Some(3));
    assert_eq!(f.at(1).unwrap().1.items[0].charges, None);
    assert_eq!(f.at(2).unwrap().1.items[0].charges, Some(7));
}

#[test]
fn names_resolve_on_table_growth_and_same_size_replacement_without_entity_updates() {
    let mut f = Fixture::new();
    f.replay
        .string_tables
        .create(&CsvcMsgCreateStringTable {
            name: Some("EntityNames".into()),
            ..Default::default()
        })
        .unwrap();
    f.end();
    f.replay
        .string_tables
        .update(&CsvcMsgUpdateStringTable {
            table_id: Some(1),
            num_changed_entries: Some(1),
            string_data: Some(Bits::names("item_a")),
        })
        .unwrap();
    f.end();
    f.replay.string_tables.clear();
    for name in ["other", "EntityNames"] {
        f.replay
            .string_tables
            .create(&CsvcMsgCreateStringTable {
                name: Some(name.into()),
                num_entries: Some(1),
                string_data: Some(Bits::names("item_b")),
                ..Default::default()
            })
            .unwrap();
    }
    f.end();
    assert_eq!(f.at(0).unwrap().1.items[0].name, None);
    assert_eq!(f.at(1).unwrap().1.items[0].name.as_deref(), Some("item_a"));
    assert_eq!(f.at(2).unwrap().1.items[0].name.as_deref(), Some("item_b"));
}

#[test]
fn reassignment_rebinds_inventory_without_a_hero_delta() {
    let mut f = Fixture::new();
    f.delta(OTHER_HERO, Some((0, 0)), 7, 4, &[0]);
    f.slots(OTHER_HERO, NULL_HANDLE, NULL_HANDLE);
    f.end();
    f.delta(CONTROLLER, None, 7, 4, &[OTHER_HERO]);
    f.end();
    f.delta(ITEM, None, 0, 1, &[1]);
    f.end();
    f.delta(CONTROLLER, None, 7, 4, &[NULL_HANDLE]);
    f.end();
    f.delta(CONTROLLER, None, 7, 4, &[HERO]);
    f.end();
    assert_eq!(f.at(0).unwrap().1.items.len(), 1);
    assert!(f.at(1).unwrap().1.items.is_empty());
    assert_eq!(f.at(2).unwrap().0, 1);
    assert_eq!(f.at(3), None);
    assert_eq!(f.at(4).unwrap().1.items[0].charges, Some(1));
}

#[test]
fn unresolved_handle_tracks_later_creation_and_primary_charge_updates() {
    let mut f = Fixture::new();
    let handle = (1 << 14) | ITEM;
    f.slots(HERO, handle, NULL_HANDLE);
    f.end();
    f.item(1, 4);
    f.end();
    f.delta(ITEM, None, 0, 1, &[3]);
    f.end();
    assert_eq!(f.at(0).unwrap().1.items[0].charges, None);
    assert_eq!(f.at(1).unwrap().1.items[0].charges, Some(4));
    assert_eq!(f.at(2).unwrap().1.items[0].charges, Some(3));
}

#[test]
fn resetting_entity_slots_interrupts_inventory_without_delete_callbacks() {
    let mut f = Fixture::new();
    f.end();
    f.replay
        .entity_manager
        .as_mut()
        .unwrap()
        .on_server_info(&CsvcMsgServerInfo {
            max_classes: Some(3),
            ..Default::default()
        })
        .unwrap();
    f.end();
    assert!(f.at(0).is_some());
    assert_eq!(f.at(1), None);
}

#[test]
fn regressing_tick_defers_changes_until_the_next_eligible_packet() {
    let mut f = Fixture::new();
    f.replay.tick = 10;
    f.end();
    f.replay.tick = 9;
    f.delta(ITEM, None, 0, 1, &[2]);
    f.end();
    f.replay.tick = 11;
    f.end();
    assert!(f.at(9).is_none());
    assert_eq!(f.at(10).unwrap().1.items[0].charges, Some(3));
    assert_eq!(f.at(11).unwrap().1.items[0].charges, Some(2));
}

#[test]
fn forwarded_entity_updates_also_invalidate_held_items() {
    let mut f = Fixture::new();
    f.end();
    f.forward_with_state = true;
    f.delta(ITEM, None, 0, 1, &[2]);
    f.end();
    assert_eq!(f.at(1).unwrap().1.items[0].charges, Some(2));
}
