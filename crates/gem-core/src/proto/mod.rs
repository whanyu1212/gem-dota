//! Generated Dota 2 protobuf types from the pinned `SteamTracking/Protobufs` snapshot.
//!
//! Do not hand-edit `generated.rs`; regenerate with
//! `uv run python scripts/compile_protos.py --rust-only --force`.

#[rustfmt::skip]
#[allow(clippy::all, dead_code, non_camel_case_types, missing_docs)]
mod generated;

pub use generated::*;

#[cfg(test)]
mod tests {
    use prost::Message;

    use super::*;

    fn assert_roundtrip<M>(msg: M)
    where
        M: Message + Default + PartialEq + std::fmt::Debug,
    {
        let encoded = msg.encode_to_vec();
        let decoded = M::decode(encoded.as_slice()).expect("protobuf round-trip decode");
        assert_eq!(decoded, msg);
    }

    #[test]
    fn nine_root_proto_modules_roundtrip() {
        // demo.proto
        assert_roundtrip(CDemoFileHeader {
            demo_file_stamp: "PBDEMS2".to_string(),
            patch_version: Some(742),
            ..Default::default()
        });

        // netmessages.proto
        assert_roundtrip(CsvcMsgPacketEntities {
            max_entries: Some(8192),
            updated_entries: Some(12),
            entity_data: Some(vec![0x01, 0x02, 0x03]),
            ..Default::default()
        });

        // networkbasetypes.proto
        assert_roundtrip(CnetMsgTick {
            tick: Some(12345),
            ..Default::default()
        });

        // gameevents.proto
        assert_roundtrip(CMsgSource1LegacyGameEvent {
            event_name: Some("dota_combatlog".to_string()),
            eventid: Some(42),
            server_tick: Some(900),
            ..Default::default()
        });

        // usermessages.proto (also verifies Valve `default = "-1"` option was preserved)
        let say = CUserMessageSayText2 {
            messagename: Some("DOTA_Chat_All".to_string()),
            param1: Some("Player".to_string()),
            param2: Some("glhf".to_string()),
            ..Default::default()
        };
        assert_eq!(say.entityindex(), -1);
        assert_roundtrip(say);

        // dota_usermessages.proto
        let chat = CdotaUserMsgChatEvent {
            r#type: Some(DotaChatMessage::ChatMessageRunePickup as i32),
            value: Some(5),
            playerid_1: Some(3),
            ..Default::default()
        };
        assert_eq!(chat.playerid_2(), -1);
        assert_roundtrip(chat);

        // dota_shared_enums.proto
        assert_roundtrip(CMsgDotaCombatLogEntry {
            r#type: Some(DotaCombatlogTypes::DotaCombatlogDamage as i32),
            value: Some(250),
            timestamp: Some(125.5),
            ..Default::default()
        });

        // dota_gcmessages_common.proto
        assert_roundtrip(CMsgDotaMatch {
            match_id: Some(8822520406),
            duration: Some(2400),
            ..Default::default()
        });

        // dota_match_metadata.proto
        assert_roundtrip(CdotaMatchMetadataFile {
            version: Some(2),
            match_id: Some(8822520406),
            ..Default::default()
        });
    }
}
