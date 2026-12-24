//! Stable history ordinals separate replacements, conversions and life segments.

use super::{ExportBatch, StateIndex, StateLayers, unknown_mask};

impl StateIndex {
    pub(super) fn mobile_page(
        &self,
        table: &str,
        offset: usize,
        layers: StateLayers,
    ) -> Option<ExportBatch> {
        let couriers = self.courier_histories.iter().flatten().enumerate();
        let movement = self.movement.iter();
        let segments = movement.clone().flat_map(|m| {
            let heroes = m
                .heroes
                .iter()
                .enumerate()
                .filter(move |_| layers.contains(StateLayers::HEROES))
                .map(|(i, h)| ("hero", i, h));
            let couriers = m
                .couriers
                .iter()
                .enumerate()
                .filter(move |_| layers.contains(StateLayers::COURIERS))
                .map(|(i, h)| ("courier", i, h));
            heroes.chain(couriers).flat_map(|(k, id, h)| {
                h.segments
                    .iter()
                    .enumerate()
                    .map(move |(j, s)| (k, id, j, s))
            })
        });
        Some(match table {
            "couriers" => batch!(offset, couriers, |(id, c)| {
                courier_id: u64 = id as u64,
                handle: u32 = c.handle,
                end_tick: u32 = c.end,
            }),
            "courier_samples" => {
                let rows = couriers.flat_map(|(id, c)| c.samples.iter().map(move |s| (id, s)));
                batch!(offset, rows, |(id, s)| {
                    courier_id: u64 = id as u64,
                    tick: u32 = s.tick,
                    state: i64 = s.state,
                    team: i64 = s.team,
                    flying: bool = s.flying,
                    x: f64 = s.x,
                    y: f64 = s.y,
                })
            }
            "courier_status" => {
                let rows =
                    couriers.flat_map(|(id, c)| c.status.iter().map(move |&(t, s)| (id, t, s)));
                batch!(offset, rows, |(id, t, v)| {
                    courier_id: u64 = id as u64,
                    tick: u32 = t,
                    present: bool = v.is_some(),
                    owner_player_id: i64 = v.and_then(|s| s.owner_player_id),
                    hp: i64 = v.and_then(|s| s.hp),
                    max_hp: i64 = v.and_then(|s| s.max_hp),
                    life_state: i64 = v.and_then(|s| s.life_state),
                })
            }
            "courier_inventory" => {
                let rows = couriers
                    .flat_map(|(id, c)| c.inventory.iter().map(move |(t, v)| (id, *t, v.as_ref())));
                batch!(offset, rows, |(id, t, v)| {
                    courier_id: u64 = id as u64,
                    tick: u32 = t,
                    unknown_mask: u32 = v.map(|s| unknown_mask(&s.unknown_slots)),
                })
            }
            "courier_items" => {
                let rows = couriers.flat_map(|(id, c)| {
                    c.inventory.iter().flat_map(move |(t, v)| {
                        v.iter()
                            .flat_map(|r| &r.items)
                            .map(move |item| (id, *t, item))
                    })
                });
                batch!(offset, rows, |(id, t, item)| {
                    courier_id: u64 = id as u64,
                    tick: u32 = t,
                    slot: u32 = item.slot as u32,
                    handle: u32 = item.handle,
                    name: &str = item.name.as_deref(),
                    charges: i64 = item.charges,
                    secondary_charges: i64 = item.secondary_charges,
                })
            }
            "movement_schedule" => batch!(offset, movement.flat_map(|m| &m.ticks), |t| {
                tick: u32 = *t,
            }),
            "movement_segments" => batch!(offset, segments, |(k, id, j, s)| {
                kind: &str = k,
                holder_id: u64 = id as u64,
                segment_id: u64 = j as u64,
                handle: u32 = s.handle,
                hero_name: &str = s.name.as_deref(),
                start_tick: u32 = s.points[0].sampled,
                end_tick: u32 = s.end,
            }),
            "movement_points" => {
                let groups =
                    segments.map(|(k, id, j, s)| s.points.iter().map(move |p| (k, id, j, p)));
                batch!(0, super::resume(groups, offset), |(k, id, j, p)| {
                    kind: &str = k,
                    holder_id: u64 = id as u64,
                    segment_id: u64 = j as u64,
                    sample_tick: u32 = p.sampled,
                    position_tick: u32 = p.changed,
                    x: f32 = p.xy.0,
                    y: f32 = p.xy.1,
                })
            }
            _ => return self.unit_page(table, offset),
        })
    }

    fn unit_page(&self, table: &str, offset: usize) -> Option<ExportBatch> {
        let units = self.units.iter().enumerate();
        let creeps = self.creeps.iter().flat_map(|c| &c.intervals).enumerate();
        Some(match table {
            "units" => batch!(offset, units, |(id, h)| {
                unit_id: u64 = id as u64,
                handle: u32 = h.handle,
                class_name: &str = h.class_name.as_ref(),
                first_seen_tick: u32 = h.first_seen_tick,
            }),
            "unit_status" => {
                let rows = units
                    .flat_map(|(id, h)| h.statuses.iter().map(move |(t, v)| (id, *t, v.as_ref())));
                batch!(offset, rows, |(id, t, v)| {
                    unit_id: u64 = id as u64,
                    tick: u32 = t,
                    present: bool = v.is_some(),
                    kind: &str = v.map(|s| s.kind.as_str()),
                    unit_name: &str = v.and_then(|s| s.unit_name.as_deref()),
                    life_start_tick: u32 = v.map(|s| s.life_start_tick),
                    summoned_flag: bool = v.and_then(|s| s.summoned_flag),
                    clone_flag: bool = v.and_then(|s| s.clone_flag),
                    illusion_flag: bool = v.and_then(|s| s.illusion_flag),
                    team: i64 = v.map(|s| s.team),
                    hp: i64 = v.and_then(|s| s.hp),
                    max_hp: i64 = v.and_then(|s| s.max_hp),
                    owner_handle: u32 = v.and_then(|s| s.owner_handle),
                    owner_player_id: u64 = v.and_then(|s| s.owner_player_id).map(|p| p as u64),
                    owner_npc_handle: u32 = v.and_then(|s| s.owner_npc_handle),
                    player_owner_id: u64 = v.and_then(|s| s.player_owner_id).map(|p| p as u64),
                    player_id: u64 = v.and_then(|s| s.player_id).map(|p| p as u64),
                    control_mask: u64 = v.and_then(|s| s.control_mask),
                    replicated_hero_handle: u32 = v.and_then(|s| s.replicated_hero_handle),
                    illusion_label: &str = v.and_then(|s| s.illusion_label.as_deref()),
                    illusion_caster_handle: u32 = v.and_then(|s| s.illusion_caster_handle),
                    dominated: bool = v.map(|s| s.dominated),
                    infested: bool = v.map(|s| s.infested),
                })
            }
            "unit_positions" => {
                let groups = units.map(|(id, h)| h.positions.iter().map(move |&(t, v)| (id, t, v)));
                batch!(0, super::resume(groups, offset), |(id, t, v)| {
                    unit_id: u64 = id as u64,
                    tick: u32 = t,
                    x: f64 = v.map(|p| p.0),
                    y: f64 = v.map(|p| p.1),
                })
            }
            "creeps" => batch!(offset, creeps, |(id, h)| {
                interval_id: u64 = id as u64,
                handle: u32 = h.handle,
                class_name: &str = h.class_name.as_ref(),
                first_seen_tick: u32 = h.first_seen,
                life_start_tick: u32 = h.life_start,
                spawn_team: i64 = h.spawn_team,
                start_tick: u32 = h.start,
                end_tick: u32 = h.end,
            }),
            "creep_identity" => {
                let rows = creeps.flat_map(|(id, h)| {
                    h.identities.iter().map(move |(t, v)| (id, *t, v.as_ref()))
                });
                batch!(offset, rows, |(id, t, v)| {
                    interval_id: u64 = id as u64,
                    tick: u32 = t,
                    unit_name: &str = v.and_then(|s| s.unit_name.as_deref()),
                    kind: &str = v.and_then(|s| s.kind).map(|k| k.as_str()),
                    upgrade_tier: &str = v.and_then(|s| s.upgrade_tier).map(|k| k.as_str()),
                    team: i64 = v.map(|s| s.team),
                    owner_handle: u32 = v.and_then(|s| s.owner_handle),
                    owner_player_id: u64 = v.and_then(|s| s.owner_player_id).map(|p| p as u64),
                    control_mask: u64 = v.and_then(|s| s.control_mask),
                    dominated: bool = v.map(|s| s.dominated),
                    infested: bool = v.map(|s| s.infested),
                    parent_handle: u32 = v.and_then(|s| s.parent_handle),
                })
            }
            "creep_health" => {
                let groups = creeps.map(|(id, h)| h.health.iter().map(move |&(t, v)| (id, t, v)));
                batch!(0, super::resume(groups, offset), |(id, t, v)| {
                    interval_id: u64 = id as u64,
                    tick: u32 = t,
                    hp: i32 = v.and_then(|s| s.0),
                    max_hp: i32 = v.and_then(|s| s.1),
                })
            }
            "creep_positions" => {
                let groups =
                    creeps.map(|(id, h)| h.positions.iter().map(move |&(t, v)| (id, t, v)));
                batch!(0, super::resume(groups, offset), |(id, t, v)| {
                    interval_id: u64 = id as u64,
                    tick: u32 = t,
                    x: f32 = v.map(|p| p.0),
                    y: f32 = v.map(|p| p.1),
                })
            }
            _ => return None,
        })
    }
}
