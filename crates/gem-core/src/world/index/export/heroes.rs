//! Hero streams retain their individual binding, observation and clear ticks.

use super::{ExportBatch, StateIndex, unknown_mask};

impl StateIndex {
    pub(super) fn hero_page(&self, table: &str, offset: usize) -> Option<ExportBatch> {
        let heroes = self.heroes.iter();
        let inventories = heroes.clone().flat_map(|h| {
            h.inventory
                .inventories
                .iter()
                .map(move |(t, v)| (h.player_id, *t, v.as_ref()))
        });
        let slots = heroes.clone().flat_map(|h| {
            h.inventory
                .cooldowns
                .slots()
                .map(move |(k, i, s)| (h.player_id, k, i, s))
        });
        Some(match table {
            "heroes" => {
                let rows = heroes.flat_map(|h| (0..h.ticks.len()).map(move |i| (h, i)));
                batch!(offset, rows, |(h, i)| {
                    player_id: u32 = h.player_id as u32,
                    tick: u32 = h.ticks[i],
                    hero_name: &str = h.hero_name[i].as_ref(),
                    team: i64 = h.team[i],
                    level: i64 = h.level[i],
                    xp: i64 = h.xp[i],
                    gold: i64 = h.gold[i],
                    net_worth: i64 = h.net_worth[i],
                    total_earned_gold: i64 = h.total_earned_gold[i],
                    total_earned_xp: i64 = h.total_earned_xp[i],
                    last_hits: i64 = h.last_hits[i],
                    denies: i64 = h.denies[i],
                    hp: i64 = h.hp[i],
                    max_hp: i64 = h.max_hp[i],
                    mana: f64 = h.mana[i],
                    max_mana: f64 = h.max_mana[i],
                    x: f64 = h.position[i].map(|p| p.0),
                    y: f64 = h.position[i].map(|p| p.1),
                    life_state: i64 = h.life_state[i],
                })
            }
            "abilities" => {
                let rows = heroes.flat_map(|h| {
                    h.ability_levels.iter().flat_map(move |set| {
                        set.levels
                            .iter()
                            .enumerate()
                            .map(move |(i, a)| (h.player_id, set.tick, i, a))
                    })
                });
                batch!(offset, rows, |(id, t, i, a)| {
                    player_id: u32 = id as u32,
                    tick: u32 = t,
                    ordinal: u32 = i as u32,
                    name: &str = a.0.as_ref(),
                    level: i64 = a.1,
                })
            }
            "visibility" => {
                let rows = heroes.flat_map(|h| h.visibility.iter().map(move |v| (h.player_id, v)));
                batch!(offset, rows, |(id, v)| {
                    player_id: u32 = id as u32,
                    tick: u32 = v.0,
                    radiant_visibility: &str = v.1.as_str(),
                    dire_visibility: &str = v.2.as_str(),
                })
            }
            "hero_inventory" => batch!(offset, inventories, |(id, t, v)| {
                player_id: u32 = id as u32,
                tick: u32 = t,
                hero_name: &str = v.map(|r| r.hero_name.as_ref()),
                unknown_mask: u32 = v.map(|r| unknown_mask(&r.unknown_slots)),
            }),
            "hero_items" => {
                let rows = inventories.flat_map(|(id, t, v)| {
                    v.into_iter()
                        .flat_map(|r| &r.items)
                        .map(move |item| (id, t, item))
                });
                batch!(offset, rows, |(id, t, item)| {
                    player_id: u32 = id as u32,
                    tick: u32 = t,
                    slot: u32 = item.slot as u32,
                    handle: u32 = item.handle,
                    name: &str = item.name.as_deref(),
                    charges: i64 = item.charges,
                    secondary_charges: i64 = item.secondary_charges,
                })
            }
            "cooldown_sources" => {
                let rows = slots.flat_map(|(id, k, i, s)| {
                    s.sources
                        .iter()
                        .map(move |(t, v)| (id, k, i, *t, v.as_ref()))
                });
                batch!(offset, rows, |(id, k, i, t, v)| {
                    player_id: u32 = id as u32,
                    kind: &str = k,
                    slot: u32 = i as u32,
                    tick: u32 = t,
                    hero_name: &str = v.map(|r| r.hero.as_ref()),
                    handle: u32 = v.map(|r| r.handle),
                    name: &str = v.and_then(|r| r.name.as_deref()),
                })
            }
            "cooldown_remaining" => {
                let groups = slots
                    .map(|(id, k, i, s)| s.remaining.iter().map(move |&(t, v)| (id, k, i, t, v)));
                batch!(0, super::resume(groups, offset), |(id, k, i, t, v)| {
                    player_id: u32 = id as u32,
                    kind: &str = k,
                    slot: u32 = i as u32,
                    tick: u32 = t,
                    remaining_s: f32 = v.map(f32::from_bits),
                })
            }
            "cooldown_lengths" => {
                let rows = slots.flat_map(|(id, k, i, s)| {
                    s.lengths.iter().map(move |&(t, v)| (id, k, i, t, v))
                });
                batch!(offset, rows, |(id, k, i, t, v)| {
                    player_id: u32 = id as u32,
                    kind: &str = k,
                    slot: u32 = i as u32,
                    tick: u32 = t,
                    length_s: f64 = v.map(f64::from_bits),
                })
            }
            _ => return self.hero_status_page(table, offset),
        })
    }

    fn hero_status_page(&self, table: &str, offset: usize) -> Option<ExportBatch> {
        let heroes = self.heroes.iter();
        let status = heroes.clone().map(|h| (h.player_id, &h.inventory.status));
        let modifiers = heroes.map(|h| (h.player_id, &h.inventory.modifiers));
        Some(match table {
            "hero_bindings" => {
                let rows = status
                    .flat_map(|(id, s)| s.sources.iter().map(move |(t, v)| (id, *t, v.as_ref())));
                batch!(offset, rows, |(id, t, v)| {
                    player_id: u32 = id as u32,
                    tick: u32 = t,
                    hero_name: &str = v.map(|r| r.name.as_ref()),
                    entity_index: u32 = v.map(|r| r.hero.index),
                    entity_serial: u32 = v.map(|r| r.hero.serial),
                    class_id: i32 = v.map(|r| r.hero.class_id),
                })
            }
            "team_bindings" => {
                let rows = status.flat_map(|(id, s)| s.rows.iter().map(move |&(t, v)| (id, t, v)));
                batch!(offset, rows, |(id, t, v)| {
                    player_id: u32 = id as u32,
                    tick: u32 = t,
                    entity_index: u32 = v.map(|r| r.0.index),
                    entity_serial: u32 = v.map(|r| r.0.serial),
                    class_id: i32 = v.map(|r| r.0.class_id),
                    slot: u32 = v.map(|r| r.1 as u32),
                })
            }
            "facing" => {
                let groups = status.map(|(id, s)| s.yaw.iter().map(move |&(t, v)| (id, t, v)));
                batch!(0, super::resume(groups, offset), |(id, t, v)| {
                    player_id: u32 = id as u32,
                    tick: u32 = t,
                    yaw_degrees: f32 = v.map(f32::from_bits),
                })
            }
            "respawn" => {
                let rows =
                    status.flat_map(|(id, s)| s.respawn.iter().map(move |&(t, v)| (id, t, v)));
                batch!(offset, rows, |(id, t, v)| {
                    player_id: u32 = id as u32,
                    tick: u32 = t,
                    deadline_s: f32 = v.map(|r| f32::from_bits(r.0)),
                    alive: bool = v.and_then(|r| r.1),
                })
            }
            "buyback" => {
                let rows =
                    status.flat_map(|(id, s)| s.buyback.iter().map(move |&(t, v)| (id, t, v)));
                batch!(offset, rows, |(id, t, v)| {
                    player_id: u32 = id as u32,
                    tick: u32 = t,
                    deadline_s: f32 = v.map(f32::from_bits),
                })
            }
            "modifier_bindings" => {
                let rows =
                    modifiers.flat_map(|(id, s)| s.available.iter().map(move |(t, v)| (id, *t, v)));
                batch!(offset, rows, |(id, t, v)| {
                    player_id: u32 = id as u32,
                    tick: u32 = t,
                    hero_name: &str = v.as_deref(),
                })
            }
            "teleport_targets" => {
                let rows = modifiers
                    .flat_map(|(id, s)| s.travel_target.iter().map(move |&(t, v)| (id, t, v)));
                batch!(offset, rows, |(id, t, v)| {
                    player_id: u32 = id as u32,
                    tick: u32 = t,
                    target_handle: u32 = v,
                })
            }
            "modifiers" => {
                let rows = modifiers.flat_map(|(id, s)| {
                    s.tracks.iter().enumerate().flat_map(move |(i, track)| {
                        track.iter().map(move |(t, v)| (id, i, *t, v.as_ref()))
                    })
                });
                let page = rows
                    .skip(offset)
                    .map(|(id, i, t, v)| (id, i, t, v, v.and_then(|m| m.channel_plan())));
                batch!(0, page, |(id, i, t, v, tp)| {
                    player_id: u32 = id as u32,
                    track_id: u64 = i as u64,
                    tick: u32 = t,
                    present: bool = v.is_some(),
                    name: &str = v.and_then(|m| m.name.as_deref()),
                    parent_handle: u32 = v.map(|m| m.parent_handle),
                    index: i32 = v.map(|m| m.index),
                    serial_num: i32 = v.map(|m| m.serial_num),
                    first_observed_tick: u32 = v.map(|m| m.first_observed_tick),
                    observed_tick: u32 = v.map(|m| m.observed_tick),
                    stack_count: i32 = v.and_then(|m| m.stack_count),
                    caster_handle: u32 = v.and_then(|m| m.caster_handle),
                    caster_player_id: u32 = v.and_then(|m| m.caster_player_id).map(|p| p as u32),
                    ability_handle: u32 = v.and_then(|m| m.ability_handle),
                    ability_name: &str = v.and_then(|m| m.ability_name.as_deref()),
                    ability_level: i32 = v.and_then(|m| m.ability_level),
                    creation_time_s: f32 = v.and_then(|m| m.creation_time_s()),
                    duration_s: f32 = v.and_then(|m| m.duration_s()),
                    aura_owner_handle: u32 = v.and_then(|m| m.aura_owner_handle),
                    aura_within_range: bool = v.and_then(|m| m.aura_within_range),
                    channel_time_s: f32 = tp.as_ref().and_then(|p| p.channel_time_s),
                    start_x: f64 = tp.as_ref().and_then(|p| p.reported_start).map(|p| p.0),
                    start_y: f64 = tp.as_ref().and_then(|p| p.reported_start).map(|p| p.1),
                    destination_x: f64 = tp.as_ref().and_then(|p| p.planned_destination).map(|p| p.0),
                    destination_y: f64 = tp.as_ref().and_then(|p| p.planned_destination).map(|p| p.1),
                })
            }
            _ => return None,
        })
    }
}
