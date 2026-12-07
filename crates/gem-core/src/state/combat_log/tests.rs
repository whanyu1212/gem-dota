use super::*;
use crate::proto::c_msg_source1_legacy_game_event::KeyT;
use crate::proto::c_msg_source1_legacy_game_event_list::{DescriptorT, KeyT as DescriptorKey};
use crate::proto::{
    CMsgSource1LegacyGameEvent, CMsgSource1LegacyGameEventList, CsvcMsgCreateStringTable,
};
use crate::state::{game_events::GameEvents, string_table::StringTables};

fn names() -> StringTables {
    let mut tables = StringTables::default();
    // Incremental table with sequential, literal keys "zero", "hero", "item" and no values.
    tables
        .create(&CsvcMsgCreateStringTable {
            name: Some("CombatLogNames".into()),
            num_entries: Some(3),
            string_data: Some(vec![
                0xd3, 0x2b, 0x93, 0x7b, 0x03, 0x30, 0xb4, 0x32, 0xb9, 0x37, 0x00, 0x4b, 0xa3, 0x2b,
                0x6b, 0x03, 0x00,
            ]),
            ..Default::default()
        })
        .unwrap();
    tables
}

#[test]
fn legacy_purchase_uses_descriptor() {
    let tables = names();
    let mut events = GameEvents::default();
    let keys = [
        ("value", 9),
        ("type", 5),
        ("sourcename", 3),
        ("targethero", 6),
        ("attackerillusion", 6),
        ("targetillusion", 77),
        ("ability_level", 3),
        ("xp_reason", 3),
        ("attackerhero", 6),
    ]
    .map(|(name, kind)| DescriptorKey {
        name: Some(name.into()),
        r#type: Some(kind),
    })
    .to_vec();
    events.register(&CMsgSource1LegacyGameEventList {
        descriptors: vec![DescriptorT {
            name: Some("dota_combatlog".into()),
            eventid: Some(3),
            keys,
        }],
    });
    let msg = CMsgSource1LegacyGameEvent {
        eventid: Some(3),
        keys: vec![
            KeyT {
                val_short: Some(2),
                ..Default::default()
            },
            KeyT {
                val_byte: Some(11),
                ..Default::default()
            },
            KeyT {
                val_long: Some(1),
                ..Default::default()
            },
            KeyT::default(),
            KeyT {
                val_bool: Some(true),
                ..Default::default()
            },
            KeyT::default(),
            KeyT {
                val_long: Some(-3),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let row = CombatLogEntry::from_s1(events.event(&msg).unwrap(), tables.by_id(0).unwrap(), 17);
    assert_eq!(
        row,
        CombatLogEntry {
            tick: 17,
            log_type: CombatLogType::Purchase,
            value: 2,
            value_name: "item".into(),
            damage_source_name: "hero".into(),
            ability_level: -3,
            attacker_is_hero: true,
            target_is_hero_present: true,
            attacker_is_illusion: true,
            attacker_is_illusion_present: true,
            source: CombatLogSource::S1GameEvent,
            ..Default::default()
        }
    );
}

#[test]
fn preserves_optional_wire_fields() {
    let tables = names();
    let msg = CMsgDotaCombatLogEntry {
        r#type: Some(3),
        attacker_name: Some(1),
        damage_source_name: Some(0),
        target_name: Some(888),
        inflictor_name: Some(2),
        value: Some(u32::MAX),
        damage_type: Some(2),
        rune_type: Some(0),
        gold_reason: Some(u32::MAX),
        is_attacker_hero: Some(false),
        is_target_illusion: Some(true),
        is_visible_radiant: Some(false),
        stun_duration: Some(1.5),
        modifier_duration: Some(3.5),
        modifier_elapsed_duration: Some(1.25),
        attacker_team: Some(0),
        target_team: Some(3),
        aura_modifier: Some(false),
        modifier_purged: Some(true),
        modifier_purged_duration: Some(0.0),
        location_x: Some(0.0),
        location_y: Some(-14.5),
        timestamp: Some(0.0),
        will_reincarnate: Some(true),
        neutral_camp_type: Some(3),
        neutral_camp_team: Some(2),
        ..Default::default()
    };
    let row = CombatLogEntry::from_s2(
        &msg,
        tables.by_id(0).unwrap(),
        88,
        Some(-2),
        CombatLogSource::S2Bulk,
    );
    assert_eq!(
        row,
        CombatLogEntry {
            tick: 88,
            log_type: CombatLogType::ModifierRemove,
            attacker_name: "hero".into(),
            inflictor_name: "item".into(),
            value: -1,
            rune_type: Some(0),
            gold_reason: i64::from(u32::MAX),
            attacker_is_hero_present: true,
            target_is_illusion: true,
            target_is_illusion_present: true,
            visible_radiant: Some(false),
            stun_duration: 1.5,
            modifier_duration_s: Some(3.5),
            modifier_elapsed_duration_s: Some(1.25),
            attacker_team: Some(0),
            target_team: Some(3),
            aura_modifier: Some(false),
            modifier_purged: Some(true),
            modifier_purged_duration_s: Some(0.0),
            location_x: Some(0.0),
            location_y: Some(-14.5),
            timestamp_s: Some(0.0),
            game_time_s: Some(-2),
            will_reincarnate: true,
            neutral_camp_type: 3,
            neutral_camp_team: 2,
            source: CombatLogSource::S2Bulk,
            ..Default::default()
        }
    );
}

#[test]
fn resolves_type_specific_values() {
    let tables = names();
    let names = tables.by_id(0).unwrap();
    for (kind, damage, label, damage_label, value_name) in [
        (None, None, "UNKNOWN", "", ""),
        (Some(39), Some(4), "UNKNOWN", "", ""),
        (Some(0), None, "DAMAGE", "others", ""),
        (Some(0), Some(1), "DAMAGE", "physical", ""),
        (Some(0), Some(2), "DAMAGE", "magical", ""),
        (Some(0), Some(4), "DAMAGE", "pure", ""),
        (Some(0), Some(7), "DAMAGE", "", ""),
        (Some(11), Some(1), "PURCHASE", "", "item"),
    ] {
        let msg = CMsgDotaCombatLogEntry {
            r#type: kind,
            value: Some(2),
            damage_type: damage,
            ..Default::default()
        };
        let row = CombatLogEntry::from_s2(&msg, names, 19, None, CombatLogSource::S2Direct);
        assert_eq!(
            (
                row.log_type.as_str(),
                row.damage_type,
                row.value_name.as_ref()
            ),
            (label, damage_label, value_name)
        );
    }
}

#[test]
fn rune_keeps_legacy_reason() {
    let row = CombatLogEntry::rune_pickup(-1, u32::MAX, 100);
    assert_eq!(
        row,
        CombatLogEntry {
            tick: 100,
            log_type: CombatLogType::PickupRune,
            value: -1,
            gold_reason: i64::from(u32::MAX),
            rune_type: Some(u32::MAX),
            ..Default::default()
        }
    );
}

#[test]
fn sanitizes_non_finite_s2_floats() {
    let tables = names();
    let names = tables.by_id(0).unwrap();
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let msg = CMsgDotaCombatLogEntry {
            r#type: Some(0),
            stun_duration: Some(bad),
            location_x: Some(bad),
            location_y: Some(bad),
            timestamp: Some(bad),
            modifier_duration: Some(bad),
            modifier_elapsed_duration: Some(bad),
            modifier_purged_duration: Some(bad),
            ..Default::default()
        };
        let row = CombatLogEntry::from_s2(&msg, names, 10, None, CombatLogSource::S2Direct);
        assert_eq!(row.stun_duration, 0.0);
        assert_eq!(row.location_x, None);
        assert_eq!(row.location_y, None);
        assert_eq!(row.timestamp_s, None);
        assert_eq!(row.modifier_duration_s, None);
        assert_eq!(row.modifier_elapsed_duration_s, None);
        assert_eq!(row.modifier_purged_duration_s, None);
    }
}

#[test]
fn surfaces_assist_players_on_s2_deaths_only() {
    let tables = names();
    let names = tables.by_id(0).unwrap();
    let death = CombatLogEntry::from_s2(
        &CMsgDotaCombatLogEntry {
            r#type: Some(4),
            assist_players: vec![1, 3],
            ..Default::default()
        },
        names,
        42,
        None,
        CombatLogSource::S2Direct,
    );
    let damage = CombatLogEntry::from_s2(
        &CMsgDotaCombatLogEntry {
            r#type: Some(0),
            assist_players: vec![1, 3],
            ..Default::default()
        },
        names,
        42,
        None,
        CombatLogSource::S2Direct,
    );
    assert_eq!(death.assist_players, vec![1, 3]);
    assert!(damage.assist_players.is_empty());
}
