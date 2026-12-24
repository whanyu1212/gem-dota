//! Live row ownership follows pinned Manta modifier.go and Clarity Modifiers.java.
//! A write for an unrelated parent can replace a row without a removal.

use crate::collectors::modifiers::{Identity, ModifierBatch, modifier_name, valid_entry};
use crate::proto::DotaModifierEntryType;
use crate::replay::EntityReplayState;
use crate::state::entities::SLOT_MASK;
use std::collections::HashMap;
use std::sync::Arc;

enum Marker {
    Illusion(Option<Arc<str>>, Option<u32>),
    Projection,
    TempestDouble,
    Dominated,
    Infested,
}

struct Row {
    identity: Identity,
    start: u32,
    marker: Marker,
}

#[derive(Default)]
pub(super) struct Evidence {
    pub illusion: bool,
    pub label: Option<Arc<str>>,
    pub caster: Option<u32>,
    pub projection: bool,
    pub tempest_double: bool,
    pub dominated: bool,
    pub infested: bool,
}

#[derive(Default)]
pub(super) struct Markers {
    table: Option<(u64, usize)>,
    rows: HashMap<i64, Row>,
}

impl Markers {
    pub fn clear(&mut self, pending: &mut Vec<u32>) {
        pending.extend(self.rows.drain().map(|(_, r)| r.identity.0 & SLOT_MASK));
    }

    pub fn forget(&mut self, handle: u32) {
        self.rows.retain(|_, r| r.identity.0 != handle);
    }

    pub fn apply(
        &mut self,
        state: EntityReplayState<'_>,
        batch: &ModifierBatch,
        pending: &mut Vec<u32>,
    ) {
        if self.table != batch.table {
            self.clear(pending);
            self.table = batch.table;
        }
        for (row, buff) in &batch.writes {
            let old = self.rows.remove(row);
            if let Some(r) = &old {
                pending.push(r.identity.0 & SLOT_MASK);
            }
            let Some((b, id, DotaModifierEntryType::Active)) = buff.as_ref().and_then(valid_entry)
            else {
                continue;
            };
            let marker = match modifier_name(state.string_tables, b).map(AsRef::as_ref) {
                Some("modifier_illusion") => Marker::Illusion(
                    b.illusion_label
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .map(Arc::from),
                    b.caster.filter(|&h| h != 0xff_ffff),
                ),
                Some("modifier_dazzle_nothl_projection_soul_clone") => Marker::Projection,
                Some("modifier_arc_warden_tempest_double") => Marker::TempestDouble,
                Some("modifier_dominated") => Marker::Dominated,
                Some("modifier_life_stealer_infest_creep") => Marker::Infested,
                _ => continue,
            };
            if state.manager.find_by_handle(id.0).is_none() {
                continue;
            }
            let start = old
                .filter(|r| r.identity == id)
                .map_or(state.tick, |r| r.start);
            self.rows.insert(
                *row,
                Row {
                    identity: id,
                    start,
                    marker,
                },
            );
            pending.push(id.0 & SLOT_MASK);
        }
    }

    pub fn for_parent(&self, handle: u32, start: u32) -> Evidence {
        let mut result = Evidence::default();
        for row in self.rows.values().filter(|r| r.identity.0 == handle) {
            match &row.marker {
                // These markers identify the entity across repeated lives.
                Marker::Projection => result.projection = true,
                Marker::TempestDouble => result.tempest_double = true,
                _ if row.start < start => continue,
                Marker::Illusion(label, caster) => {
                    if result.illusion {
                        result.label = None;
                        result.caster = None;
                    } else {
                        result.illusion = true;
                        result.label = label.clone();
                        result.caster = *caster;
                    }
                }
                Marker::Dominated => result.dominated = true,
                Marker::Infested => result.infested = true,
            }
        }
        result
    }
}
