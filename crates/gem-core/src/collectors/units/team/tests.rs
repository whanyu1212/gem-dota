//! Exercise team mask words and NPC life deltas through real packet callbacks.
use super::*;
use crate::binary::test_bits::Bits;
use crate::collectors::{
    EntityCollectors,
    test_entities::{message, replay_with_schema, submit},
};
use crate::proto::{CsvcMsgCreateStringTable, ProtoFlattenedSerializerFieldT};
use crate::replay::ReplayObserver;
use crate::world::StateConfig;

const HORROR: u32 = 0;
const ADDITIVE: u32 = 1;
const RADIANT: u32 = 2;
const DIRE: u32 = 3;
// Life, waiting, team, UnitNames index, summoned.
const LIVE: &[u32] = &[0, 0, 3, 0, 1];

struct Fixture {
    r: Replay,
    c: EntityCollectors,
}

impl Fixture {
    fn new() -> Self {
        let mut r = replay_with_schema(
            &[
                "CDOTA_Unit_Bex_CosmicHorror",
                "CDOTA_BaseNPC_Additive",
                "CDOTADataRadiant",
                "CDOTADataDire",
                "CDOTA_BaseNPC_Creep_Lane",
                "CDOTA_DataRadiant",
            ],
            &[
                "m_lifeState",
                "m_bIsWaitingToSpawn",
                "m_iTeamNum",
                "m_iUnitNameStringTableIndex",
                "m_bIsSummoned",
                "m_iDayTimeVisionRange",
            ],
            |schema| {
                let name = schema.symbols.len() as i32;
                schema
                    .symbols
                    .extend(["m_bNPCVisibleState".into(), "uint64[256]".into()]);
                let field = schema.fields.len() as i32;
                schema.fields.push(ProtoFlattenedSerializerFieldT {
                    var_name_sym: Some(name),
                    var_type_sym: Some(name + 1),
                    ..Default::default()
                });
                for side in [RADIANT, DIRE] {
                    schema.serializers[side as usize].fields_index = vec![field];
                }
            },
        );
        let mut keys = Bits::default();
        for name in [
            "npc_dota_bex_cosmic_horror",
            "npc_dota_bex_cosmic_horror_lesser",
            "npc_dota_bex_tendril",
            "npc_dota_invisible_vision_source",
        ] {
            keys.key(name);
            keys.put(0, 1);
        }
        r.string_tables
            .create(&CsvcMsgCreateStringTable {
                name: Some("UnitNames".into()),
                num_entries: Some(4),
                string_data: Some(keys.bytes),
                ..Default::default()
            })
            .unwrap();
        let mut c = EntityCollectors::new([], 1)
            .with_state(StateConfig::try_from_layer_names(["heroes"]).unwrap());
        c.on_schema(r.entity_manager.as_ref().unwrap().schema());
        assert!(c.unit_tracker.is_none());
        assert!(c.vitals.is_none());
        Self { r, c }
    }

    fn mask(&mut self, side: u32, word: Option<u32>) {
        let mut bits = Bits::default();
        bits.put(side, 6);
        if self.r.entity_manager.as_ref().unwrap().find(side).is_none() {
            bits.put(2, 2);
            bits.put(side, 3);
            bits.put(1, 17);
            bits.put(0, 8);
        } else {
            bits.put(0, 2);
        }
        if let Some(value) = word {
            bits.put(91, 8); // PushOneLeftDeltaOneRightZero, word 0
            bits.put(1, 2);
            bits.put(value, 8);
        } else {
            bits.put(0, 1); // Trim the array without an element write.
            bits.put(1, 2);
            bits.put(0, 8);
        }
        submit(&mut self.r, &mut self.c, bits);
    }

    fn unit(&mut self, class: u32, serial: u32, values: &[u32]) {
        message(&mut self.r, &mut self.c, 1, 2, class, serial, values);
    }

    fn update(&mut self, values: &[u32]) {
        message(&mut self.r, &mut self.c, 1, 0, 0, 0, values);
    }

    fn end(&mut self, tick: u32) {
        self.r.tick = tick;
        self.c.on_packet_end(&self.r);
    }

    fn finish(self) -> History {
        self.c.finish_for_match(&self.r).summon_sightings.unwrap()
    }
}

#[test]
fn each_team_needs_current_vision_even_when_the_unit_does_not_change() {
    let mut f = Fixture::new();
    f.unit(HORROR, 1, LIVE);
    f.end(1);
    f.mask(RADIANT, Some(2));
    f.mask(DIRE, Some(0));
    f.end(2);
    f.mask(DIRE, Some(2));
    f.end(3);
    f.update(&[0, 0, 2]);
    f.end(4);
    f.mask(RADIANT, None);
    f.end(5);
    f.mask(RADIANT, Some(2));
    f.mask(DIRE, Some(0));
    f.end(6);
    f.update(&[1]);
    f.end(7);
    f.update(&[0, 0, 3, 1, 1]);
    f.end(8);
    let h = f.finish();
    assert_eq!(h.at(2, 8), [(3, 8)]);
    assert_eq!(h.at(2, 6), [(2, 6)]);
    assert_eq!(h.at(3, 5), [(2, 3)]);
    assert_eq!(h.at(2, 4), [(2, 2)]);
    assert_eq!(h.at(2, 2), [(3, 2)]);
    for (side, tick) in [(2, 1), (3, 2), (2, 5), (3, 6), (2, 7), (2, 9), (4, 8)] {
        assert!(h.at(side, tick).is_empty(), "{side} at {tick}");
    }
}

#[test]
fn active_bit_alone_never_identifies_a_tendril_or_preserves_a_replaced_life() {
    let mut f = Fixture::new();
    f.mask(DIRE, Some(2));
    f.unit(ADDITIVE, 1, &[0, 0, 2, 3, 1]);
    f.end(1);
    f.update(&[0, 1, 2, 2, 1]);
    f.end(2);
    f.update(&[0, 0, 2, 2, 0]);
    f.end(3);
    f.update(&[0, 0, 2, 2, 1]);
    f.end(4);
    f.unit(HORROR, 2, LIVE);
    f.end(5);
    f.unit(HORROR, 2, LIVE);
    f.end(6);
    f.unit(4, 3, LIVE);
    f.end(7);
    let h = f.finish();
    for t in [1, 2, 3, 7] {
        assert!(h.at(3, t).is_empty());
    }
    assert_eq!(h.at(3, 4), [(2, 4)]);
    assert_eq!(h.at(3, 5), [(3, 5)]);
    assert_eq!(h.at(3, 6), [(3, 6)]);
}

#[test]
fn same_tick_fog_breaks_continuity_and_regression_erases_overlapping_evidence() {
    let mut f = Fixture::new();
    f.mask(RADIANT, Some(2));
    f.unit(HORROR, 1, LIVE);
    f.end(1);
    f.mask(RADIANT, Some(0));
    f.end(2);
    f.mask(RADIANT, Some(2));
    f.end(2);
    f.end(8);
    f.end(4);
    f.end(9);
    let h = f.finish();
    assert_eq!(h.at(2, 1), [(3, 1)]);
    assert_eq!(h.at(2, 2), [(3, 2)]);
    assert!(h.at(2, 4).is_empty());
    assert!(h.at(2, 8).is_empty());
    assert_eq!(h.at(2, 9), [(3, 9)]);
}

#[test]
fn team_alias_without_a_mask_cannot_inherit_vision_even_with_the_same_serial() {
    let mut f = Fixture::new();
    f.unit(HORROR, 1, LIVE);
    f.mask(RADIANT, Some(2));
    f.mask(DIRE, Some(2));
    f.end(1);
    message(&mut f.r, &mut f.c, RADIANT, 2, 5, 1, &[]);
    f.end(2);
    let h = f.finish();
    assert_eq!(h.at(2, 1), [(3, 1)]);
    assert!(h.at(2, 2).is_empty());
    assert_eq!(h.at(3, 2), [(3, 1)]);
}
