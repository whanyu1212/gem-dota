//! Minimal replay fields for a Tormentor inventory and a banner owned by an allied unit.
use super::*;
use crate::proto::{
    CDemoClassInfo, CDemoSendTables, CsvcMsgCreateStringTable, CsvcMsgFlattenedSerializer,
    CsvcMsgPacketEntities, CsvcMsgServerInfo, ProtoFlattenedSerializerFieldT,
    ProtoFlattenedSerializerT, c_demo_class_info::ClassT,
};
use crate::schema::{FieldPath, parse_send_tables};
use crate::state::string_table::StringTables;
use prost::Message;

pub(super) fn set(entity: &mut Entity, indices: &[i32], value: FieldValue) {
    entity
        .state
        .set(&FieldPath::try_from(indices).unwrap(), value)
        .unwrap();
}

fn pack(fields: &[(u32, usize)]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut position = 0;
    for &(value, width) in fields {
        for bit in 0..width {
            if position % 8 == 0 {
                bytes.push(0);
            }
            bytes[position / 8] |= ((value >> bit & 1) as u8) << (position % 8);
            position += 1;
        }
    }
    bytes
}

pub(super) fn manager() -> EntityManager {
    let symbols = [
        "CDOTA_Item_Horn_Of_Battle_Greater",
        "CDOTA_Item_Aghanims_Shard",
        "Owner",
        "CDOTA_Unit_Miniboss",
        "CDOTA_Unit_Roshans_Banner",
        "uint32",
        "uint32[25]",
        "int32",
        "m_lifeState",
        "m_hItems",
        "m_iTeamNum",
        "m_hOwnerEntity",
        "m_nPlayerID",
        "m_iPlayerOwnerID",
    ];
    let flat = CsvcMsgFlattenedSerializer {
        symbols: symbols.map(str::to_owned).to_vec(),
        serializers: [vec![], vec![], vec![4, 5], vec![0, 1], vec![0, 2, 3]]
            .into_iter()
            .enumerate()
            .map(|(name, indices)| ProtoFlattenedSerializerT {
                serializer_name_sym: Some(name as i32),
                fields_index: indices,
                ..Default::default()
            })
            .collect(),
        fields: [5, 6, 5, 5, 7, 7]
            .into_iter()
            .enumerate()
            .map(|(i, ty)| ProtoFlattenedSerializerFieldT {
                var_name_sym: Some(i as i32 + 8),
                var_type_sym: Some(ty),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let send_tables = CDemoSendTables {
        data: Some(flat.encode_length_delimited_to_vec()),
    };
    let mut manager =
        EntityManager::new(parse_send_tables(&send_tables.encode_to_vec(), 7000, &[]).unwrap());
    manager
        .on_server_info(&CsvcMsgServerInfo {
            max_classes: Some(3),
            ..Default::default()
        })
        .unwrap();

    let mut tables = StringTables::default();
    let mut baselines = Vec::new();
    let mut creates = Vec::new();
    for id in 0..3 {
        // Next index; literal class-ID key; one byte containing FieldPathEncodeFinish.
        baselines.extend([(3, 3), (u32::from(b'0') + id, 16), (1, 1), (1, 17), (1, 8)]);
        // Consecutive slot, create, two-bit class ID, serial 1, empty spawn group.
        creates.extend([(0, 6), (2, 2), (id, 2), (1, 17), (0, 8)]);
        if id == 2 {
            // Two consecutive paths, finish, then zigzag-encoded -1 and 7.
            creates.extend([(0, 2), (1, 2), (1, 8), (14, 8)]);
        } else {
            creates.push((1, 2));
        }
    }
    tables
        .create(&CsvcMsgCreateStringTable {
            name: Some("instancebaseline".into()),
            num_entries: Some(3),
            string_data: Some(pack(&baselines)),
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
        &tables,
    );
    manager
        .on_packet_entities(
            &CsvcMsgPacketEntities {
                updated_entries: Some(3),
                entity_data: Some(pack(&creates)),
                ..Default::default()
            },
            |_, _| {},
        )
        .unwrap();
    manager
}
