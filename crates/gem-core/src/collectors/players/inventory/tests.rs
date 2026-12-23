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
const COURIER: u32 = 5;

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
            "m_fCooldown",
            "m_flCooldownLength",
            "m_iLevel",
            "m_hAbilities",
            "m_flRespawnTime",
            "m_lifeState",
            "m_nPlayerOwnerID",
            "m_iHealth",
            "m_iMaxHealth",
            "float32",
            "uint32[32]",
            "CDOTA_Unit_Courier",
        ];
        let schema = CsvcMsgFlattenedSerializer {
            symbols: symbols.map(String::from).to_vec(),
            serializers: [
                vec![0, 1, 10, 11, 12],
                vec![2, 3, 4, 7, 8, 9],
                vec![1, 5],
                vec![6],
                vec![0, 13, 14, 15, 12],
            ]
            .into_iter()
            .enumerate()
            .map(|(i, fields_index)| ProtoFlattenedSerializerT {
                serializer_name_sym: Some([0, 1, 2, 3, 25][i]),
                fields_index,
                ..Default::default()
            })
            .collect(),
            fields: [5, 4, 4, 4, 6, 4, 4, 23, 23, 4, 24, 23, 4, 4, 4, 4]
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
        for id in 0..4 {
            baselines.key(&id.to_string());
            baselines.put(1, 1);
            baselines.put(1, 17);
            baselines.put(1, 8); // one byte containing FieldPathEncodeFinish
        }
        replay
            .string_tables
            .create(&CsvcMsgCreateStringTable {
                name: Some("instancebaseline".into()),
                num_entries: Some(4),
                string_data: Some(baselines.bytes),
                ..Default::default()
            })
            .unwrap();
        manager.on_class_info(
            &CDemoClassInfo {
                classes: symbols[..3]
                    .iter()
                    .chain([&symbols[25]])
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
        let mut collectors = EntityCollectors::new([], 150)
            .with_hero_inventory()
            .with_courier_state();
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
        self.write_delta(index, create, paths, width, |bits| {
            for &value in values {
                let mut v = value;
                while v >= 128 {
                    bits.put(v | 128, 8);
                    v >>= 7;
                }
                bits.put(v, 8);
            }
        });
    }

    fn write_delta(
        &mut self,
        index: u32,
        create: Option<(u32, u32)>,
        paths: u32,
        width: usize,
        write_values: impl FnOnce(&mut Bits),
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
        write_values(&mut bits);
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

    fn respawn(&mut self, deadline: f32, life: u32) {
        // PlusFour then PlusOne for m_flRespawnTime and m_lifeState.
        self.write_delta(HERO, None, 251, 9, |bits| {
            bits.put(deadline.to_bits(), 32);
            bits.put(life, 8);
        });
    }

    fn status(&self) -> &StatusHistory {
        &self
            .collectors
            .players
            .records
            .inventories
            .as_ref()
            .unwrap()[0]
            .status
    }

    fn cooldown(&mut self, index: u32, remaining: f32, length: f32) {
        // PlusFour then PlusOne for the two unquantized test floats.
        self.write_delta(index, None, 251, 9, |bits| {
            bits.put(remaining.to_bits(), 32);
            bits.put(length.to_bits(), 32);
        });
    }

    fn cooldowns(&self, tick: u32) -> Vec<Cooldown> {
        self.collectors
            .players
            .records
            .inventories
            .as_ref()
            .unwrap()[0]
            .cooldowns
            .at_tick(tick, "npc_dota_hero_axe")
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

#[test]
fn cooldowns_follow_packet_changes_independently_of_charges_and_inventory() {
    let mut f = Fixture::new();
    f.end();
    f.cooldown(ITEM, 12.0, 15.0);
    f.end();
    f.delta(ITEM, None, 0, 1, &[0]);
    f.end();
    f.cooldown(ITEM, 4.5, 15.0);
    f.end();
    f.cooldown(ITEM, 0.0, 15.0);
    f.end();
    f.replay.tick = 4;
    f.cooldown(ITEM, 4.5, 15.0);
    f.end();
    f.cooldown(ITEM, 0.0, 15.0);
    f.end();
    assert_eq!(f.cooldowns(0)[0].remaining_s, None);
    assert_eq!(f.at(1).unwrap().0, 0);
    assert_eq!(f.at(2).unwrap().1.items[0].charges, Some(0));
    for (tick, observed, remaining) in [
        (1, 1, 12.0),
        (2, 1, 12.0),
        (3, 3, 4.5),
        (4, 3, 4.5),
        (5, 5, 0.0),
    ] {
        let cd = &f.cooldowns(tick)[0];
        assert_eq!(cd.observed_tick, observed);
        assert_eq!(cd.remaining_s, Some(remaining));
        assert_eq!(cd.length_s, Some(15.0));
    }
}

#[test]
fn cooldowns_check_serial_and_do_not_fall_back_to_length() {
    let mut f = Fixture::new();
    f.cooldown(ITEM, 2.0, 5.0);
    f.end();
    f.slots(HERO, NULL_HANDLE, ITEM);
    f.cooldown(ITEM, 1.0, 5.0);
    f.end();
    f.item(1, 7);
    f.cooldown(ITEM, 9.0, 10.0);
    f.end();
    f.slots(HERO, (1 << 14) | ITEM, NULL_HANDLE);
    f.end();
    f.cooldown(ITEM, f32::NAN, 10.0);
    f.end();
    f.cooldown(ITEM, 0.0, -1.0);
    f.end();
    assert_eq!(f.cooldowns(0)[0].slot, 0);
    assert_eq!(f.cooldowns(1).len(), 1);
    assert_eq!(f.cooldowns(1)[0].slot, 1);
    assert_eq!(f.cooldowns(1)[0].remaining_s, Some(1.0));
    assert_eq!(f.cooldowns(2)[0].remaining_s, None);
    assert_eq!(f.cooldowns(3)[0].remaining_s, Some(9.0));
    assert_eq!(f.cooldowns(4)[0].remaining_s, None);
    assert_eq!(f.cooldowns(4)[0].length_s, Some(10.0));
    assert_eq!(f.cooldowns(5)[0].length_s, None);
}

#[test]
fn ability_learning_and_removal_between_samples() {
    let mut f = Fixture::new();
    f.slots(HERO, NULL_HANDLE, NULL_HANDLE);
    // PushOneLeftDeltaNRightZero with delta 3 for m_hAbilities.0000.
    f.delta(HERO, None, 59 | (7 << 8), 11, &[ITEM]);
    f.delta(ITEM, None, 11 | (3 << 5), 8, &[0]); // Unlearned
    f.cooldown(ITEM, 8.0, 8.0);
    f.end();
    f.delta(ITEM, None, 11 | (3 << 5), 8, &[1]); // PlusN(6): m_iLevel
    f.end();
    f.cooldown(ITEM, 7.9, 8.0);
    f.end();
    f.delta(HERO, None, 59 | (7 << 8), 11, &[NULL_HANDLE]);
    f.end();
    assert!(f.cooldowns(0).is_empty());
    let cd = &f.cooldowns(1)[0];
    assert_eq!(cd.kind, CooldownKind::Ability);
    assert_eq!(cd.slot, 0);
    assert_eq!(cd.remaining_s, Some(8.0));
    assert_eq!(f.cooldowns(2)[0].remaining_s, Some(7.9));
    assert!(f.cooldowns(3).is_empty());
}

#[test]
fn repeated_schema_cannot_backdate_a_cooldown_only_change() {
    let mut f = Fixture::new();
    f.cooldown(ITEM, 7.0, 10.0);
    f.end();
    f.replay.tick = 10;
    f.cooldown(ITEM, 6.0, 10.0);
    f.end();
    f.collectors
        .on_schema(f.replay.entity_manager.as_ref().unwrap().schema());
    f.replay.tick = 9;
    f.cooldown(ITEM, 0.0, 10.0);
    f.end();
    assert_eq!(f.cooldowns(9)[0].remaining_s, Some(7.0));
    assert_eq!(f.cooldowns(10)[0].remaining_s, Some(6.0));
}

#[test]
fn length_only_updates_preserve_the_countdown_and_reset_its_observation_age() {
    let mut f = Fixture::new();
    f.cooldown(ITEM, 5.0, 0.0);
    f.end();
    // PlusN(5): m_flCooldownLength in isolation.
    f.write_delta(ITEM, None, 11 | (1 << 5), 8, |bits| {
        bits.put(12f32.to_bits(), 32)
    });
    f.end();
    assert_eq!(f.cooldowns(0)[0].length_s, Some(0.0));
    let cd = &f.cooldowns(1)[0];
    assert_eq!(cd.length_s, Some(12.0));
    assert_eq!(cd.remaining_s, Some(5.0));
    assert_eq!(cd.observed_tick, 1);
}

#[test]
fn respawn_history_rejects_recycled_heroes_and_wrong_names() {
    let mut f = Fixture::new();
    f.end();
    f.respawn(60., 2);
    f.end();
    f.delta(HERO, Some((0, 1)), 7, 4, &[0]);
    f.respawn(90., 2);
    f.end();
    f.delta(CONTROLLER, None, 7, 4, &[(1 << 14) | HERO]);
    f.end();
    let read = |t| f.status().at_tick(t, "npc_dota_hero_axe", Some(50.)).1;
    assert_eq!(read(0), None);
    assert_eq!(read(1).unwrap().remaining_s, Some(10.));
    assert_eq!(read(2), None);
    assert_eq!(read(3).unwrap().remaining_s, Some(40.));
    assert_eq!(f.status().at_tick(3, "other", Some(50.)).1, None);
}

#[test]
fn respawn_overwrites_at_same_tick_and_unknown_inputs() {
    let mut f = Fixture::new();
    f.respawn(120., 1);
    f.end();
    f.respawn(90., 2);
    f.end();
    f.replay.tick = 1;
    f.respawn(120., 2);
    f.end();
    f.respawn(0., 2);
    f.end();
    f.respawn(f32::NAN, 0);
    f.end();
    let read = |t, now| f.status().at_tick(t, "npc_dota_hero_axe", now).1;
    assert_eq!(read(1, None).unwrap().remaining_s, None);
    assert_eq!(
        read(1, Some(119.)).unwrap(),
        HeroTimer {
            deadline_s: 120.,
            remaining_s: Some(1.),
            observed_tick: 0
        }
    );
    assert_eq!(read(2, Some(121.)).unwrap().remaining_s, None);
    assert_eq!(read(3, Some(121.)), None);
}

#[test]
fn courier_transfer_and_item_only_changes_preserve_unknowns_and_handle_identity() {
    let mut f = Fixture::new();
    f.end();
    f.delta(COURIER, Some((3, 1)), 7, 7, &[0, 6, 6, 0]);
    f.slots(COURIER, ITEM, NULL_HANDLE);
    f.slots(HERO, NULL_HANDLE, NULL_HANDLE);
    f.delta(ITEM, None, 0, 1, &[2]);
    f.end();
    f.delta(ITEM, None, 7, 4, &[0]);
    f.end();
    f.item(1, 9); // different serial at the held item's index
    f.end();
    f.slots(COURIER, NULL_HANDLE, (1 << 14) | ITEM);
    f.end();
    f.slots(COURIER, NULL_HANDLE, NULL_HANDLE);
    f.end();
    assert!(f.at(1).unwrap().1.items.is_empty());
    let records = f.collectors.finish_for_match(&f.replay);
    let h = &records.courier_histories.unwrap()[0];
    assert_eq!(h.sample_at(0), None);
    assert_eq!(h.status_at(5).unwrap().0, 1);
    assert_eq!(h.status_at(1).unwrap().1.owner_player_id, Some(0));
    for (tick, slot, charges, secondary) in [
        (1, 0, Some(2), Some(1)),
        (2, 0, Some(2), Some(0)),
        (3, 0, None, None),
        (4, 1, Some(9), Some(1)),
    ] {
        let (observed, inv) = h.inventory_at(tick).unwrap();
        assert_eq!(observed, tick);
        assert_eq!(inv.unknown_slots, (2..25).collect::<Vec<_>>());
        let item = &inv.items[0];
        assert_eq!(
            (item.slot, item.charges, item.secondary_charges),
            (slot, charges, secondary)
        );
        assert_eq!(item.handle, if tick == 4 { (1 << 14) | ITEM } else { ITEM });
    }
    assert!(h.inventory_at(5).unwrap().1.items.is_empty());
}

#[test]
fn courier_replacement_and_silent_displacement_end_old_lifetimes() {
    let mut f = Fixture::new();
    f.delta(COURIER, Some((3, 0)), 7, 7, &[2, 6, 6, 0]);
    f.slots(COURIER, ITEM, NULL_HANDLE);
    f.end();
    f.delta(COURIER, None, 7, 7, &[2, 0, 6, 1]);
    f.end();
    f.replay.tick = 1;
    f.delta(COURIER, None, 7, 7, &[2, 6, 6, 0]);
    f.end();
    f.delta(COURIER, Some((3, 1)), 91, 9, &[NULL_HANDLE, NULL_HANDLE]);
    f.end();
    f.delta(COURIER, Some((1, 2)), 0, 1, &[9]);
    f.end();
    let histories = f
        .collectors
        .finish_for_match(&f.replay)
        .courier_histories
        .unwrap();
    let old = &histories[0];
    let new = &histories[1];
    assert_eq!(old.status_at(1).unwrap().0, 0);
    assert_eq!(old.sample_at(1).unwrap().tick, 0);
    assert!(old.sample_at(2).is_none());
    assert!(new.sample_at(1).is_none());
    assert_eq!(new.handle, (1 << 14) | COURIER);
    assert_eq!(new.sample_at(2).unwrap().tick, 2);
    assert!(new.status_at(2).is_none());
    assert!(new.inventory_at(2).unwrap().1.items.is_empty());
    assert!(new.sample_at(3).is_none());
}

#[test]
fn courier_partial_status_late_names_and_slot_reset_are_causal() {
    let mut f = Fixture::new();
    f.replay.tick = 10;
    f.delta(COURIER, Some((3, 0)), 7, 4, &[0]); // only the owner is known
    f.end();
    f.replay.tick = 9;
    f.slots(COURIER, ITEM, NULL_HANDLE);
    f.end();
    f.replay.tick = 11;
    f.end();
    f.replay
        .string_tables
        .create(&CsvcMsgCreateStringTable {
            name: Some("EntityNames".into()),
            num_entries: Some(1),
            string_data: Some(Bits::names("item_a")),
            ..Default::default()
        })
        .unwrap();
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
    let records = f.collectors.finish_for_match(&f.replay);
    let h = &records.courier_histories.unwrap()[0];
    let (tick, status) = h.status_at(12).unwrap();
    assert_eq!(
        (tick, status.owner_player_id, status.hp, status.life_state),
        (10, Some(0), None, None)
    );
    assert!(h.inventory_at(10).is_none());
    assert_eq!(h.inventory_at(11).unwrap().1.items[0].name, None);
    assert_eq!(
        h.inventory_at(12).unwrap().1.items[0].name.as_deref(),
        Some("item_a")
    );
    assert!(h.sample_at(13).is_none());
}

mod modifiers {
    use super::*;
    use crate::proto::{CdotaModifierBuffTableEntry as Buff, DotaModifierEntryType};

    fn active(serial: i32) -> Buff {
        Buff {
            parent: Some(HERO),
            index: Some(serial + 10),
            serial_num: Some(serial),
            modifier_class: Some(0),
            caster: Some(HERO),
            active: Some(false),
            ..Default::default()
        }
    }

    fn removed(serial: i32) -> Buff {
        Buff {
            entry_type: Some(DotaModifierEntryType::Removed as i32),
            parent: Some(HERO),
            index: Some(serial + 10),
            serial_num: Some(serial),
            ..Default::default()
        }
    }

    impl Fixture {
        fn table(&mut self, name: &str, key: &str) {
            self.replay
                .string_tables
                .create(&CsvcMsgCreateStringTable {
                    name: Some(name.into()),
                    num_entries: Some(1),
                    string_data: Some(Bits::names(key)),
                    ..Default::default()
                })
                .unwrap();
        }

        fn write_modifiers(&mut self, rows: &[Buff]) {
            let mut bits = Bits::default();
            for buff in rows {
                bits.put(5, 3); // next row, no key, value present
                bits.put(buff.encoded_len() as u32, 17);
                for byte in buff.encode_to_vec() {
                    bits.put(u32::from(byte), 8);
                }
            }
            let tables = &mut self.replay.string_tables;
            let epoch = tables.epoch();
            let update = CsvcMsgUpdateStringTable {
                table_id: Some(tables.by_name("ActiveModifiers").unwrap().index() as i32),
                num_changed_entries: Some(rows.len() as i32),
                string_data: Some(bits.bytes),
            };
            tables
                .update_with(&update, |table, entries| {
                    self.collectors
                        .on_string_table_update(epoch, table, entries);
                })
                .unwrap();
        }

        fn modifiers(&self, tick: u32) -> Option<Vec<ActiveModifier>> {
            self.collectors
                .players
                .records
                .inventories
                .as_ref()
                .unwrap()[0]
                .modifiers
                .at_tick(tick, "npc_dota_hero_axe")
        }
    }

    fn teleport_fixture() -> Fixture {
        let mut f = Fixture::new();
        f.table("ActiveModifiers", "0");
        let mut names = Bits::default();
        for key in [
            "modifier_teleporting",
            "modifier_boots_of_travel_incoming",
            "modifier_teleporting_root_logic",
        ] {
            names.key(key);
            names.put(0, 1);
        }
        f.replay
            .string_tables
            .create(&CsvcMsgCreateStringTable {
                name: Some("ModifierNames".into()),
                num_entries: Some(3),
                string_data: Some(names.bytes),
                ..Default::default()
            })
            .unwrap();
        f
    }

    fn channel() -> Buff {
        Buff {
            ability: Some(ITEM),
            creation_time: Some(10.0),
            channel_time: Some(3.0),
            v_start: Some(crate::proto::CMsgVector {
                x: Some(-24.5),
                y: Some(0.0),
                ..Default::default()
            }),
            ..active(1)
        }
    }

    fn incoming(parent: u32) -> Buff {
        Buff {
            parent: Some(parent),
            modifier_class: Some(1),
            ability: Some(ITEM),
            creation_time: Some(10.0),
            ..active(2)
        }
    }

    impl Fixture {
        fn teleport(&self, tick: u32, now: Option<f64>) -> Option<Teleport> {
            let modifiers = &self
                .collectors
                .players
                .records
                .inventories
                .as_ref()
                .unwrap()[0]
                .modifiers;
            modifiers.teleport_at(tick, &self.modifiers(tick)?, now)
        }
    }

    #[test]
    fn teleport_countdown_freezes_and_never_controls_membership() {
        use crate::state::game_clock::{GameClock, GamePause};
        let mut f = teleport_fixture();
        let clock = GameClock {
            game_start_time_s: Some(5.0),
            pauses: vec![GamePause {
                start_tick: 330,
                end_tick: Some(630),
            }],
            ..Default::default()
        };
        f.replay.tick = 300;
        f.write_modifiers(&[
            channel(),
            Buff {
                modifier_class: Some(2),
                ..active(2)
            },
        ]);
        f.end();
        f.replay.tick = 600;
        f.write_modifiers(&[channel()]);
        f.end();
        f.replay.tick = 750;
        f.write_modifiers(&[removed(1)]);
        f.end();

        let at = |t| f.teleport(t, clock.game_time_at(i64::from(t)).map(|v| v + 5.0));
        assert_eq!(at(750), None);
        let overdue = at(749).unwrap();
        assert_eq!(overdue.remaining_s, Some(0.0));
        assert!(overdue.elapsed_s.unwrap() > 3.0);
        assert_eq!(at(660).unwrap().remaining_s, Some(1.0));
        for tick in [330, 450, 630] {
            assert_eq!(at(tick).unwrap().remaining_s, Some(2.0));
        }
        let repeated = at(600).unwrap();
        assert_eq!(
            (repeated.first_observed_tick, repeated.observed_tick),
            (300, 600)
        );
        assert_eq!(repeated.reported_start, Some((16359.5, 16384.0)));
        assert_eq!(repeated.planned_destination, None);
        let unknown = f.teleport(300, None).unwrap();
        assert_eq!((unknown.elapsed_s, unknown.remaining_s), (None, None));
        assert_eq!(f.teleport(300, Some(9.9999)).unwrap().elapsed_s, Some(0.0));
        assert_eq!(at(299), None);
    }

    #[test]
    fn teleport_requires_a_unique_instance_and_uses_only_latest_fields() {
        let mut f = teleport_fixture();
        f.write_modifiers(&[channel(), active(2)]);
        f.end();
        f.write_modifiers(&[channel(), removed(2)]);
        f.end();
        let mut changed = channel();
        changed.v_start.as_mut().unwrap().x = Some(f32::INFINITY);
        changed.v_end = Some(crate::proto::CMsgVector {
            y: Some(5.0),
            ..Default::default()
        });
        changed.duration = Some(8.0);
        changed.creation_time = None;
        for value in [
            None,
            Some(0.0),
            Some(-1.0),
            Some(f32::NAN),
            Some(f32::INFINITY),
        ] {
            changed.channel_time = value;
            f.write_modifiers(&[changed.clone()]);
            let tick = f.replay.tick;
            f.end();
            let tp = f.teleport(tick, Some(12.)).unwrap();
            assert_eq!(tp.first_observed_tick, 0);
            assert_eq!((tp.reported_start, tp.planned_destination), (None, None));
            assert_eq!(
                (tp.channel_time_s, tp.elapsed_s, tp.remaining_s),
                (None, None, None)
            );
        }
        assert_eq!(f.teleport(1, Some(12.)).unwrap().remaining_s, Some(1.0));
        assert_eq!(f.teleport(0, Some(12.)), None);
    }

    #[test]
    fn teleport_target_is_causal_and_requires_matching_full_handles_and_start() {
        for target_first in [true, false] {
            let mut f = teleport_fixture();
            let write = |f: &mut Fixture, marker: Buff| {
                let mut rows = [marker, channel()];
                if !target_first {
                    rows.reverse();
                }
                f.write_modifiers(&rows);
                f.end();
            };
            write(&mut f, incoming(OTHER_HERO));
            for marker in [
                Buff {
                    caster: Some(HERO | 1 << 14),
                    ..incoming(OTHER_HERO)
                },
                Buff {
                    ability: Some(ITEM | 1 << 14),
                    ..incoming(OTHER_HERO)
                },
                Buff {
                    creation_time: Some(11.),
                    ..incoming(OTHER_HERO)
                },
                incoming(HERO),
                removed(2),
            ] {
                write(&mut f, marker);
            }
            let target = |tick| f.teleport(tick, None).unwrap().target_handle;
            for tick in 1..=5 {
                assert_eq!(target(tick), None);
            }
            assert_eq!(target(0), Some(OTHER_HERO));
        }
    }

    #[test]
    fn teleport_target_ignores_older_markers_from_the_same_caster() {
        let mut f = teleport_fixture();
        f.write_modifiers(&[
            incoming(OTHER_HERO),
            Buff {
                creation_time: Some(9.),
                ..incoming(COURIER)
            },
            channel(),
        ]);
        f.end();
        assert_eq!(f.teleport(0, None).unwrap().target_handle, Some(OTHER_HERO));
    }

    #[test]
    fn teleport_target_updates_without_rewriting_the_channel() {
        let mut f = teleport_fixture();
        f.write_modifiers(&[incoming(OTHER_HERO), incoming(COURIER), channel()]);
        f.end();
        f.write_modifiers(&[removed(2)]);
        f.end();
        f.write_modifiers(&[
            removed(2),
            Buff {
                modifier_class: Some(2),
                ..active(3)
            },
        ]);
        f.end();
        let at = |tick| f.teleport(tick, None).unwrap();
        assert_eq!(at(2).target_handle, None);
        assert_eq!(at(1).target_handle, Some(COURIER));
        assert_eq!(at(1).observed_tick, 0);
        assert_eq!(at(0).target_handle, None);
    }

    #[test]
    fn writes_without_entity_state_do_not_carry_into_later_packets() {
        let mut f = Fixture::new();
        f.table("ActiveModifiers", "0");
        let manager = f.replay.entity_manager.take();
        f.write_modifiers(&[active(1)]);
        f.end();
        f.replay.entity_manager = manager;
        f.end();
        assert_eq!(f.modifiers(1), None);
        f.write_modifiers(&[active(2)]);
        f.end();
        assert_eq!(f.modifiers(2).unwrap()[0].first_observed_tick, 2);
    }

    #[test]
    fn refresh_preserves_duplicates_and_replaces_optional_fields() {
        let mut f = Fixture::new();
        f.table("ActiveModifiers", "0");
        f.table("ModifierNames", "modifier_x");
        f.table("EntityNames", "item_a");
        let first = Buff {
            stack_count: Some(0),
            duration: Some(0.1),
            creation_time: Some(5.0),
            ability: Some(ITEM),
            ability_level: Some(1),
            aura_owner: Some(OTHER_HERO),
            aura_within_range: Some(false),
            ..active(1)
        };
        f.write_modifiers(&[first.clone(), active(2)]);
        f.end();
        f.replay.tick = 100;
        f.write_modifiers(&[Buff {
            creation_time: Some(10.0),
            ..active(1)
        }]);
        f.end();
        let before = f.modifiers(99).unwrap();
        assert_eq!(before.len(), 2);
        let a = &before[0];
        assert_eq!(a.name.as_deref(), Some("modifier_x"));
        assert_eq!(a.name, before[1].name);
        assert_eq!(a.caster_player_id, Some(0));
        assert_eq!(a.stack_count, Some(0));
        assert_eq!(a.duration_s(), Some(0.1));
        assert_eq!(a.creation_time_s(), Some(5.0));
        assert_eq!(a.ability_name.as_deref(), Some("item_a"));
        assert_eq!(a.aura_owner_handle, Some(OTHER_HERO));
        assert_eq!(a.aura_within_range, Some(false));
        let after = f.modifiers(100).unwrap();
        assert_eq!(after[1], before[1]);
        let a = &after[0];
        assert_eq!((a.first_observed_tick, a.observed_tick), (0, 100));
        assert_eq!(a.creation_time_s(), Some(10.0));
        assert_eq!(
            (a.stack_count, a.duration_s(), a.ability_handle),
            (None, None, None)
        );
    }

    #[test]
    fn replacement_by_another_parent_or_unmatched_removal_vacates_only_its_row() {
        let mut f = Fixture::new();
        f.table("ActiveModifiers", "0");
        f.end();
        assert_eq!(f.modifiers(0), None);
        f.write_modifiers(&[active(1), active(2)]);
        f.end();
        f.write_modifiers(&[removed(99)]);
        f.end();
        assert_eq!(f.modifiers(2).unwrap()[0].serial_num, 2);
        f.delta(OTHER_HERO, Some((0, 0)), 7, 4, &[0]);
        f.write_modifiers(&[
            removed(1),
            Buff {
                parent: Some(OTHER_HERO),
                ..active(3)
            },
        ]);
        f.end();
        assert_eq!(f.modifiers(3), Some(vec![]));
        assert_eq!(f.modifiers(1).unwrap().len(), 2);
        f.delta(CONTROLLER, None, 7, 4, &[OTHER_HERO]);
        f.end();
        assert_eq!(f.modifiers(4), None);
    }

    #[test]
    fn final_same_tick_write_wins_and_reuse_starts_new_lifetime() {
        let mut f = Fixture::new();
        f.table("ActiveModifiers", "0");
        f.write_modifiers(&[active(1)]);
        f.end();
        f.write_modifiers(&[removed(1)]);
        f.write_modifiers(&[active(1)]);
        f.end();
        assert_eq!(f.modifiers(1).unwrap()[0].first_observed_tick, 1);
        f.replay.tick = 1;
        f.write_modifiers(&[removed(1)]);
        f.end();
        assert_eq!(f.modifiers(1), Some(vec![]));
        assert_eq!(f.modifiers(0).unwrap()[0].first_observed_tick, 0);
    }

    #[test]
    fn missing_names_recycled_handles_corrupt_rows_and_table_reset() {
        let mut f = Fixture::new();
        f.table("ActiveModifiers", "0");
        f.table("EntityNames", "item_a");
        f.write_modifiers(&[Buff {
            ability: Some(ITEM),
            caster: Some(HERO | 1 << 14),
            duration: Some(f32::NAN),
            ..active(1)
        }]);
        f.item(1, 7);
        f.end();
        let row = &f.modifiers(0).unwrap()[0];
        assert_eq!(row.name, None);
        assert_eq!(row.ability_handle, Some(ITEM));
        assert_eq!(row.ability_name, None);
        assert_eq!(row.caster_player_id, None);
        assert_eq!(row.duration_s(), None);
        f.write_modifiers(&[Buff {
            entry_type: Some(99),
            ..active(2)
        }]);
        f.end();
        assert_eq!(f.modifiers(1), None);
        f.write_modifiers(&[active(3)]);
        f.end();
        assert_eq!(f.modifiers(2).unwrap()[0].serial_num, 3);
        f.replay.string_tables.clear();
        f.table("other", "0");
        f.table("ActiveModifiers", "0");
        f.end();
        assert_eq!(f.modifiers(3), None);
    }
}
