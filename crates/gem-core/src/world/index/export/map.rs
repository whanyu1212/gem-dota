//! Lifetimes for map objects and change-only building and team views.

use super::{ExportBatch, StateIndex};

impl StateIndex {
    pub(super) fn map_page(&self, table: &str, offset: usize) -> Option<ExportBatch> {
        Some(match table {
            "pauses" => batch!(offset, self.clock.pauses.iter(), |p| {
                start_tick: i64 = p.start_tick,
                end_tick: i64 = p.end_tick,
            }),
            "wards" => batch!(offset, self.wards.iter().enumerate(), |(i, w)| {
                ward_id: u64 = i as u64,
                placed_tick: u32 = w.placed_tick,
                end_tick: u32 = w.end_tick,
                ward_type: &str = w.ward_type.as_str(),
                team: i64 = w.team,
                player_id: i64 = w.player_id,
                placer: &str = w.placer.as_ref(),
                x: f64 = w.position.map(|p| p.0),
                y: f64 = w.position.map(|p| p.1),
            }),
            "runes" => batch!(offset, self.runes.iter().enumerate(), |(i, r)| {
                rune_id: u64 = i as u64,
                spawn_tick: u32 = r.spawn_tick,
                end_tick: u32 = r.end_tick,
                rune_type: i64 = r.rune_type,
                x: f64 = r.position.map(|p| p.0),
                y: f64 = r.position.map(|p| p.1),
            }),
            "buildings" => {
                let rows = self
                    .buildings
                    .iter()
                    .enumerate()
                    .flat_map(|(i, h)| h.export_ticks().map(move |t| (i, t, h.at_tick(t))));
                batch!(offset, rows, |(i, t, v)| {
                    building_id: u64 = i as u64,
                    tick: u32 = t,
                    present: bool = v.is_some(),
                    handle: u32 = v.as_ref().map(|r| r.handle),
                    name: &str = v.as_ref().and_then(|r| r.name.as_deref()),
                    kind: &str = v.as_ref().map(|r| r.kind.as_str()),
                    lane: &str = v.as_ref().and_then(|r| r.lane),
                    tier: i64 = v.as_ref().and_then(|r| r.tier),
                    tier4_side: &str = v.as_ref().and_then(|r| r.tier4_side),
                    barracks_type: &str = v.as_ref().and_then(|r| r.barracks_type),
                    team: i64 = v.as_ref().and_then(|r| r.team),
                    health: i64 = v.as_ref().and_then(|r| r.health),
                    max_health: i64 = v.as_ref().and_then(|r| r.max_health),
                    life_state: i64 = v.as_ref().and_then(|r| r.life_state),
                    x: f64 = v.as_ref().and_then(|r| r.position).map(|p| p.0),
                    y: f64 = v.as_ref().and_then(|r| r.position).map(|p| p.1),
                    first_observed_tick: u32 = v.as_ref().map(|r| r.first_observed_tick),
                    observed_tick: u32 = v.as_ref().map(|r| r.observed_tick),
                    destroyed_tick: u32 = v.as_ref().and_then(|r| r.destroyed_tick),
                    glyph_active: bool = v.as_ref().and_then(|r| r.glyph_active),
                    glyph_applied_tick: u32 = v.as_ref().and_then(|r| r.glyph_applied_tick),
                    backdoor_ability: &str = v.as_ref().and_then(|r| r.backdoor_ability),
                    backdoor_active: bool = v.as_ref().and_then(|r| r.backdoor_active),
                    backdoor_applied_tick: u32 = v.as_ref().and_then(|r| r.backdoor_applied_tick),
                    protection_observed_tick: u32 = v.as_ref().and_then(|r| r.protection_observed_tick),
                })
            }
            "glyphs" => {
                let rows = self.glyphs.iter().flat_map(|g| {
                    g.export_ticks().map(move |(team, t)| {
                        let state = g.at_tick(t).into_iter().find(|r| r.team == team);
                        (team, t, state)
                    })
                });
                batch!(offset, rows, |(id, t, v)| {
                    team: i32 = id,
                    tick: u32 = t,
                    present: bool = v.is_some(),
                    last_use_tick: u32 = v.as_ref().and_then(|r| r.last_use_tick),
                    charges: i64 = v.as_ref().and_then(|r| r.charges),
                    cooldown_end_s: f64 = v.as_ref().and_then(|r| r.cooldown_end_s),
                    active_end_s: f64 = v.as_ref().and_then(|r| r.active_end_s),
                    observed_tick: u32 = v.as_ref().map(|r| r.observed_tick),
                })
            }
            _ => return None,
        })
    }
}
