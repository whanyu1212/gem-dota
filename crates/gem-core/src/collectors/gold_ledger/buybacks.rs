//! Tracks Dota's cumulative spend counters and estimates the two-pool split.

use std::collections::HashMap;

use crate::schema::{FieldPath, SendTableSchema, SerializerId};
use crate::state::entities::{Entity, EntityFieldFilter, EntityOp};

#[cfg(test)]
use crate::collectors::fields::UNCOMPUTED_SIG;
use crate::collectors::fields::{read_integer, resolve};

use super::{SLOTS, TEAM_DIRE, TEAM_RADIANT, team_slot_field};

const SPEND_FIELDS: [&str; 3] = [
    "m_iGoldSpentOnBuybacks",
    "m_iReliableGold",
    "m_iUnreliableGold",
];
const SPLIT_TOLERANCE: i128 = 5;
type Pool = [i64; SPEND_FIELDS.len()];
type PoolPaths = [[Option<FieldPath>; SPEND_FIELDS.len()]; SLOTS];

/// One rise in the buyback spend counter and, when supported by the pools, its split.
#[derive(Debug, PartialEq, Eq)]
pub struct BuybackSpend {
    pub tick: u32,
    pub team: u8,
    pub team_slot: usize,
    pub cost: i128,
    pub reliable_gold: Option<i128>,
    pub unreliable_gold: Option<i128>,
}

#[derive(Default)]
pub(in crate::collectors) struct BuybackTracker {
    pub(in crate::collectors) spends: Vec<BuybackSpend>,
    filter: Option<EntityFieldFilter>,
    paths: HashMap<SerializerId, PoolPaths>,
    pools: [[Option<Pool>; SLOTS]; 2],
}

impl BuybackTracker {
    pub(super) fn on_schema(&mut self, schema: &SendTableSchema) {
        self.paths.clear();
        let names: Vec<_> = (0..SLOTS)
            .flat_map(|slot| SPEND_FIELDS.map(|field| team_slot_field(slot, field)))
            .collect();
        let watched: Vec<_> = names.iter().map(String::as_str).collect();
        self.filter = Some(EntityFieldFilter::compile(schema, &watched[..1], &watched));
    }

    pub(super) fn matches_serializer(&self, serializer: SerializerId) -> bool {
        self.filter
            .as_ref()
            .is_some_and(|filter| filter.matches_serializer(serializer))
    }

    #[cfg(test)]
    pub(super) fn on_entity(
        &mut self,
        tick: u32,
        schema: &SendTableSchema,
        entity: &Entity,
        op: EntityOp,
    ) {
        self.on_entity_with_sig(tick, schema, entity, op, UNCOMPUTED_SIG);
    }

    pub(super) fn on_entity_with_sig(
        &mut self,
        tick: u32,
        schema: &SendTableSchema,
        entity: &Entity,
        op: EntityOp,
        path_sig: u64,
    ) {
        let Some(filter) = &self.filter else {
            return;
        };
        if !filter.accepts_with_sig(entity, op, path_sig) {
            return;
        }
        let radiant = entity.class_name.contains("Radiant");
        let team = if radiant { TEAM_RADIANT } else { TEAM_DIRE };
        let pools = &mut self.pools[usize::from(!radiant)];
        if op.has(EntityOp::DELETED) {
            *pools = [None; SLOTS];
            return;
        }
        let Some(serializer) = entity.serializer else {
            return;
        };
        let paths = self.paths.entry(serializer).or_insert_with(|| {
            std::array::from_fn(|slot| {
                SPEND_FIELDS.map(|field| resolve(entity, schema, &team_slot_field(slot, field)))
            })
        });
        let fresh = op.has(EntityOp::CREATED_ENTERED);
        for (team_slot, (pool, paths)) in pools.iter_mut().zip(paths).enumerate() {
            let [Some(spent), Some(reliable), Some(unreliable)] =
                paths.each_ref().map(|path| read_integer(entity, path))
            else {
                *pool = None;
                continue;
            };
            let current = [spent, reliable, unreliable];
            if let Some(before) = pool
                .replace(current)
                .filter(|before| !fresh && spent > before[0])
            {
                self.spends
                    .push(estimate(tick, team, team_slot, before, current));
            }
        }
    }
}

fn estimate(tick: u32, team: u8, team_slot: usize, before: Pool, current: Pool) -> BuybackSpend {
    let [spent_before, reliable_before, unreliable_before] = before.map(i128::from);
    let [spent, reliable, unreliable] = current.map(i128::from);
    let cost = spent - spent_before;
    // Buyback spends the unreliable pool first. A larger drop indicates a concurrent purchase.
    let unreliable_gold = cost.min(unreliable_before);
    let reliable_gold = cost - unreliable_gold;
    let agrees = unreliable_before - unreliable <= unreliable_gold + SPLIT_TOLERANCE
        && reliable_before - reliable <= reliable_gold + SPLIT_TOLERANCE;
    BuybackSpend {
        tick,
        team,
        team_slot,
        cost,
        reliable_gold: agrees.then_some(reliable_gold),
        unreliable_gold: agrees.then_some(unreliable_gold),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binary::BitReader;
    use crate::proto::{
        CDemoSendTables, CsvcMsgFlattenedSerializer, ProtoFlattenedSerializerFieldT,
        ProtoFlattenedSerializerT,
    };
    use crate::schema::{FieldReader, FieldState, FieldValue, parse_send_tables};
    use prost::Message;

    fn pool_schema() -> SendTableSchema {
        let serializer = |symbol, fields_index| ProtoFlattenedSerializerT {
            serializer_name_sym: Some(symbol),
            fields_index,
            ..Default::default()
        };
        let flat = CsvcMsgFlattenedSerializer {
            symbols: [
                "CDOTA_DataRadiant",
                "TeamSlot",
                "m_vecDataTeam",
                "int32",
                SPEND_FIELDS[0],
                SPEND_FIELDS[1],
                SPEND_FIELDS[2],
            ]
            .map(str::to_owned)
            .to_vec(),
            serializers: vec![serializer(0, vec![0]), serializer(1, vec![1, 2, 3])],
            fields: std::iter::once(ProtoFlattenedSerializerFieldT {
                var_name_sym: Some(2),
                var_type_sym: Some(1),
                field_serializer_name_sym: Some(1),
                ..Default::default()
            })
            .chain((4..7).map(|name| ProtoFlattenedSerializerFieldT {
                var_name_sym: Some(name),
                var_type_sym: Some(3),
                ..Default::default()
            }))
            .collect(),
            ..Default::default()
        };
        let packet = CDemoSendTables {
            data: Some(flat.encode_length_delimited_to_vec()),
        };
        parse_send_tables(&packet.encode_to_vec(), 7000, &[]).unwrap()
    }

    #[test]
    fn refreshes_pools_and_rebaselines() {
        let schema = pool_schema();
        let mut tracker = BuybackTracker::default();
        tracker.on_schema(&schema);
        let mut entity = Entity {
            index: 0,
            serial: 1,
            class_id: 0,
            class_name: "CDOTA_DataRadiant".into(),
            serializer: schema.serializer_id("CDOTA_DataRadiant"),
            active: true,
            state: FieldState::new(),
        };
        for (tick, pool, op) in [
            (1, [100, 900, 400], EntityOp::CREATED_ENTERED),
            (2, [100, 900, 250], EntityOp::UPDATED),
            (3, [700, 550, 0], EntityOp::UPDATED),
            (4, [1200, 300, 50], EntityOp::UPDATED_ENTERED),
            (5, [1210, 300, 40], EntityOp::UPDATED),
            (6, [1210, 300, 40], EntityOp::DELETED_LEFT),
            (7, [1500, 200, 30], EntityOp::UPDATED),
        ] {
            if tick == 2 {
                // PushTwoPack5LeftDeltaOne(0, 2), Finish, zigzag int32 250.
                // Only the unreliable pool changed. The split at tick 3
                // requires the field filter to admit this decoded path.
                let mut reader = BitReader::new(&[0x1b, 0xf3, 0x81, 0x88, 0x7e, 0x00]);
                FieldReader::new()
                    .read_fields(
                        &mut reader,
                        &schema,
                        entity.serializer.unwrap(),
                        &mut entity.state,
                    )
                    .unwrap();
                let paths = entity.state.updated_paths().unwrap();
                assert_eq!(paths.len(), 1);
                assert_eq!(paths[0].indices(), [0, 0, 2]);
            } else {
                entity.state = FieldState::new();
                for (index, value) in pool.into_iter().enumerate() {
                    let path = FieldPath::try_from(&[0, 0, index as i32][..]).unwrap();
                    entity.state.set(&path, FieldValue::Signed(value)).unwrap();
                }
            }
            tracker.on_entity(tick, &schema, &entity, op);
        }
        assert_eq!(
            tracker.spends,
            [
                BuybackSpend {
                    tick: 3,
                    team: TEAM_RADIANT,
                    team_slot: 0,
                    cost: 600,
                    reliable_gold: Some(350),
                    unreliable_gold: Some(250),
                },
                BuybackSpend {
                    tick: 5,
                    team: TEAM_RADIANT,
                    team_slot: 0,
                    cost: 10,
                    reliable_gold: Some(0),
                    unreliable_gold: Some(10),
                },
            ]
        );
    }

    #[test]
    fn rejects_concurrent_pool_spend() {
        let before = [100, 900, 400];
        let clear = estimate(1, TEAM_RADIANT, 0, before, [700, 700, 0]);
        assert_eq!(
            (clear.cost, clear.reliable_gold, clear.unreliable_gold),
            (600, Some(200), Some(400))
        );
        let ambiguous = estimate(1, TEAM_RADIANT, 0, before, [700, 694, 0]);
        assert_eq!(
            (
                ambiguous.cost,
                ambiguous.reliable_gold,
                ambiguous.unreliable_gold
            ),
            (600, None, None)
        );
    }
}
