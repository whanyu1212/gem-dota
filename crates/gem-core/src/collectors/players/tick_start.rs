//! OpenDota's once-a-second reads use the entity table before packet deltas.

use std::collections::btree_map::Entry;
use std::ops::Range;
use std::sync::Arc;

use crate::collectors::visibility::CanonicalHeroes;
use crate::replay::EntityReplayState;

use super::{ENTITY_NAMES, PlayerIdentity, PlayerRecords, SnapshotReader};
use super::{cells::od_cell_index, identity::hero_aliases};

const LANE_WINDOW_S: i64 = 600;
const STARTING_ITEM_SLOTS: usize = 8;

/// A starting inventory item, recorded at the same point as Python's synthetic purchase.
#[derive(Debug, PartialEq, Eq)]
pub struct StartingItem {
    pub tick: u32,
    pub game_time_s: Option<i64>,
    pub npc_name: String,
    pub item_name: String,
    pub combat_log_index: usize,
    pub target_player_id: Option<usize>,
}

/// A position read at an OpenDota interval before the lane window closes.
#[derive(Debug, PartialEq)]
pub struct LaneSample {
    pub player_id: usize,
    pub game_time_s: i64,
    pub x: f64,
    pub y: f64,
}

impl LaneSample {
    /// Lane coordinates use one rounding step before the horn and two afterward.
    #[must_use]
    pub fn cell(&self) -> (i64, i64) {
        let expanded = self.game_time_s >= 0;
        (
            od_cell_index(self.x, expanded),
            od_cell_index(self.y, expanded),
        )
    }
}

/// The raw position, earned XP, and life state read for one player interval.
#[derive(Debug, PartialEq)]
pub struct IntervalSample {
    pub tick: u32,
    pub game_time_s: i64,
    pub player_id: usize,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub total_earned_xp: Option<i64>,
    pub life_state: Option<i64>,
}

#[derive(Default)]
pub(super) struct TickStart {
    next_interval: Option<i64>,
    pending_items: Vec<(Range<usize>, i64)>,
    pending_lane: Vec<LaneSample>,
    pending_intervals: Vec<IntervalSample>,
    lane_closed: bool,
}

impl TickStart {
    pub(super) fn sample(
        &mut self,
        state: EntityReplayState<'_>,
        identity: &PlayerIdentity,
        canonical: &CanonicalHeroes,
        reader: &mut SnapshotReader,
        game_ended: bool,
        records: &mut PlayerRecords,
    ) {
        let start = state.clock.opendota_start_s;
        if let Some(start) = start {
            self.anchor_pending_reads(start, records);
        }
        let Some(raw) = state.clock.tick_start_raw_s.filter(|_| !game_ended) else {
            return;
        };
        let next = self.next_interval.get_or_insert(raw);
        let manager = state.manager;
        if raw < *next || identity.resource(manager).is_none() {
            return;
        }
        // Advance one interval per firing, including when several seconds elapsed.
        *next = next.saturating_add(1);
        let time = start.map(|start| raw.saturating_sub(start));
        self.lane_closed |= time.is_some_and(|s| s > LANE_WINDOW_S);
        let schema = manager.schema();
        let names = state.string_tables.by_name(ENTITY_NAMES);
        for (player, hero) in identity.selected(manager, canonical) {
            let position = reader.position(schema, hero);
            let team = reader.team(schema, hero);
            let total_earned_xp = identity.team_data(manager, team).and_then(|data| {
                reader.total_earned_xp(schema, data, identity.team_slot(canonical, player))
            });
            let (x, y) = position.unzip();
            let interval = IntervalSample {
                tick: state.tick,
                game_time_s: time.unwrap_or(raw),
                player_id: player,
                x,
                y,
                total_earned_xp,
                life_state: reader.life_state(schema, hero),
            };
            match time {
                Some(s) if s >= 0 => records.interval_samples.push(interval),
                None => self.pending_intervals.push(interval),
                _ => {}
            }
            if let Some((x, y)) = position.filter(|_| !self.lane_closed) {
                let lane = LaneSample {
                    player_id: player,
                    game_time_s: time.unwrap_or(raw),
                    x,
                    y,
                };
                if time.is_some() {
                    records.lane_samples.push(lane);
                } else {
                    self.pending_lane.push(lane);
                }
            }
            if !records.first_snapshot_tick.contains_key(&player) {
                let name = reader
                    .entity_name(schema, names, hero)
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| {
                        let [name, _] = hero_aliases(&hero.class_name);
                        name.into()
                    });
                let items = reader.inventory(manager, names, hero);
                let range = records.capture_starting_items(
                    state.tick,
                    player,
                    &name,
                    &items,
                    identity.hero_to_pid(&name),
                );
                if time.is_none() {
                    if !range.is_empty() {
                        self.pending_items.push((range, raw));
                    }
                } else {
                    for item in &mut records.starting_items[range] {
                        item.game_time_s = time;
                    }
                }
            }
        }
    }

    fn anchor_pending_reads(&mut self, start: i64, records: &mut PlayerRecords) {
        for (range, raw) in self.pending_items.drain(..) {
            for item in &mut records.starting_items[range] {
                item.game_time_s = Some(raw.saturating_sub(start));
            }
        }
        if !self.pending_lane.is_empty() {
            self.pending_lane.retain_mut(|lane| {
                lane.game_time_s = lane.game_time_s.saturating_sub(start);
                lane.game_time_s <= LANE_WINDOW_S
            });
            self.pending_lane.append(&mut records.lane_samples);
            records.lane_samples = std::mem::take(&mut self.pending_lane);
        }
        if !self.pending_intervals.is_empty() {
            self.pending_intervals.retain_mut(|interval| {
                interval.game_time_s = interval.game_time_s.saturating_sub(start);
                interval.game_time_s >= 0
            });
            self.pending_intervals.append(&mut records.interval_samples);
            records.interval_samples = std::mem::take(&mut self.pending_intervals);
        }
    }
}

impl PlayerRecords {
    pub(super) fn capture_starting_items(
        &mut self,
        tick: u32,
        player: usize,
        name: &str,
        items: &[(usize, Arc<str>)],
        target_player_id: Option<usize>,
    ) -> Range<usize> {
        let begin = self.starting_items.len();
        let combat_log_index = self.combat_log_count;
        if let Entry::Vacant(slot) = self.first_snapshot_tick.entry(player) {
            slot.insert(tick);
            self.starting_items.extend(
                items
                    .iter()
                    .filter(|(slot, item)| {
                        *slot < STARTING_ITEM_SLOTS
                            && !item.is_empty()
                            && !item.starts_with("item_recipe")
                    })
                    .map(|(_, item)| StartingItem {
                        tick,
                        game_time_s: None,
                        npc_name: name.to_owned(),
                        item_name: item.to_string(),
                        combat_log_index,
                        target_player_id,
                    }),
            );
        }
        begin..self.starting_items.len()
    }
}
