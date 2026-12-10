//! Cached paths, minute frames and terminal counters from the HLTV team entities.

use super::{SLOTS, team_slot_field};
use crate::collectors::fields::{
    as_coordinate, read_integer, resolve, sig_mask, updated_hits_sig_with,
};
use crate::schema::{FieldPath, SendTableSchema};
use crate::state::entities::Entity;

const SERIES_FIELDS: [&str; 5] = [
    "m_iTotalEarnedGold",
    "m_iTotalEarnedXP",
    "m_iLastHitCount",
    "m_iDenyCount",
    "m_iNetWorth",
];
const COUNTER_FIELDS: [&str; 6] = [
    "m_iCampsStacked",
    "m_iCreepsStacked",
    "m_iObserverWardsPlaced",
    "m_iSentryWardsPlaced",
    "m_iRunePickups",
    "m_iTowerKills",
];
const DAMAGE_COUNTER_FIELDS: [&str; 2] = ["m_flTowerDamage", "m_flHeroDamage"];

#[derive(Default, Clone, Copy)]
pub(super) struct SlotValues {
    pub(super) gold: i64,
    pub(super) xp: i64,
    pub(super) lh: i64,
    pub(super) dn: i64,
    pub(super) net_worth: i64,
    pub(super) camps_stacked: Option<i64>,
    pub(super) tower_damage: Option<i64>,
    pub(super) hero_damage: Option<i64>,
    pub(super) ledger: Option<GoldLedger>,
}

pub(super) type FrameValues = [SlotValues; SLOTS];

const REQUIRED_FIELDS: [&str; 19] = [
    "m_iHeroKillGold",
    "m_iCreepKillGold",
    "m_iNeutralKillGold",
    "m_iIncomeGold",
    "m_iBuildingGold",
    "m_iRoshanGold",
    "m_iBountyGold",
    "m_iWardKillGold",
    "m_iCourierGold",
    "m_iAbilityGold",
    "m_iComebackGold",
    "m_iCreepDenyGold",
    "m_iOtherGold",
    "m_iSharedGold",
    "m_iGoldSpentOnItems",
    "m_iGoldSpentOnConsumables",
    "m_iGoldSpentOnSupport",
    "m_iGoldSpentOnBuybacks",
    "m_iGoldLostToDeath",
];
const OPTIONAL_FIELDS: [&str; 4] = [
    "m_iSummonKillGold",
    "m_iMidasGold",
    "m_iExperimentalGold",
    "m_iExperimental2Gold",
];

/// A complete raw ledger in the field order of Python's interval collector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GoldLedger {
    pub required: [i64; REQUIRED_FIELDS.len()],
    pub optional: [Option<i64>; OPTIONAL_FIELDS.len()],
}

pub(super) struct SlotPaths {
    series: [Option<FieldPath>; 5],
    counters: [Option<FieldPath>; 6],
    damage_counters: [Option<FieldPath>; 2],
    required: [Option<FieldPath>; REQUIRED_FIELDS.len()],
    optional: [Option<FieldPath>; OPTIONAL_FIELDS.len()],
}

impl SlotPaths {
    pub(super) fn for_slot(slot: usize, schema: &SendTableSchema, entity: &Entity) -> Self {
        let field = |name| resolve(entity, schema, &team_slot_field(slot, name));
        Self {
            series: SERIES_FIELDS.map(field),
            counters: COUNTER_FIELDS.map(field),
            damage_counters: DAMAGE_COUNTER_FIELDS.map(field),
            required: REQUIRED_FIELDS.map(field),
            optional: OPTIONAL_FIELDS.map(field),
        }
    }

    pub(super) fn update_counters(&self, entity: &Entity, counters: &mut [i64; 6]) {
        for (counter, path) in counters.iter_mut().zip(&self.counters) {
            if let Some(value) = read_integer(entity, path) {
                *counter = value;
            }
        }
    }

    pub(super) fn read(&self, entity: &Entity) -> SlotValues {
        let [gold, xp, lh, dn, net_worth] = self
            .series
            .each_ref()
            .map(|path| read_integer(entity, path).unwrap_or_default());
        let [tower_damage, hero_damage] = self
            .damage_counters
            .each_ref()
            .map(|path| read_rounded(entity, path));
        SlotValues {
            gold,
            xp,
            lh,
            dn,
            net_worth,
            camps_stacked: read_integer(entity, &self.counters[0]),
            tower_damage,
            hero_damage,
            ledger: self.ledger(entity),
        }
    }

    fn ledger(&self, entity: &Entity) -> Option<GoldLedger> {
        let mut required = [0; REQUIRED_FIELDS.len()];
        for (value, path) in required.iter_mut().zip(&self.required) {
            *value = read_integer(entity, path)?;
        }
        Some(GoldLedger {
            required,
            optional: self
                .optional
                .each_ref()
                .map(|path| read_integer(entity, path)),
        })
    }
}

fn read_rounded(entity: &Entity, path: &Option<FieldPath>) -> Option<i64> {
    let value = entity.state.get(path.as_ref()?).and_then(as_coordinate)?;
    // Match Java Math.round (half toward +inf) for OpenDota parity.
    let rounded = (value + 0.5).floor();
    (rounded >= i64::MIN as f64 && rounded < -(i64::MIN as f64)).then_some(rounded as i64)
}

struct TeamFrame {
    tick: u32,
    values: FrameValues,
}

pub(super) struct TeamPaths {
    pub(super) data_team_root: Option<i32>,
    pub(super) slots: [SlotPaths; SLOTS],
    counter_sig: u64,
    fast_counters: Option<(i32, [Option<i32>; COUNTER_FIELDS.len()])>,
}

fn build_fast_counters(
    data_team_root: Option<i32>,
    slots: &[SlotPaths; SLOTS],
) -> Option<(i32, [Option<i32>; COUNTER_FIELDS.len()])> {
    let root = data_team_root?;
    let mut leaves = [None; COUNTER_FIELDS.len()];
    for (c_idx, leaf_slot) in leaves.iter_mut().enumerate() {
        let expected_leaf = match slots[0].counters[c_idx].as_ref() {
            Some(p) => {
                let (r, s, l) = p.components3()?;
                if r != root || s != 0 {
                    return None;
                }
                Some(l)
            }
            None => None,
        };
        for (slot_idx, slot) in slots.iter().enumerate().skip(1) {
            match (slot.counters[c_idx].as_ref(), expected_leaf) {
                (Some(p), Some(exp)) => {
                    let (r, s, l) = p.components3()?;
                    if r != root || s != slot_idx as i32 || l != exp {
                        return None;
                    }
                }
                (None, None) => {}
                _ => return None,
            }
        }
        *leaf_slot = expected_leaf;
    }
    Some((root, leaves))
}

impl TeamPaths {
    pub(super) fn for_entity(schema: &SendTableSchema, entity: &Entity) -> Self {
        let data_team_root = resolve(entity, schema, "m_vecDataTeam")
            .and_then(|path| path.indices().first().copied());
        let slots = std::array::from_fn(|slot| SlotPaths::for_slot(slot, schema, entity));
        let counter_sig = sig_mask(slots.iter().flat_map(|slot| slot.counters.iter().flatten()));
        let fast_counters = build_fast_counters(data_team_root, &slots);
        Self {
            data_team_root,
            slots,
            counter_sig,
            fast_counters,
        }
    }

    #[inline]
    pub(super) fn watches_counters(&self, updated: &[FieldPath], path_sig: u64) -> bool {
        if let Some((root, leaves)) = self.fast_counters {
            return updated.iter().any(|p| {
                let Some((r, s, l)) = p.components3() else {
                    return false;
                };
                r == root && (s as u32) < SLOTS as u32 && leaves.contains(&Some(l))
            });
        }
        if !updated_hits_sig_with(updated, path_sig, self.counter_sig) {
            return false;
        }
        updated.iter().any(|path| {
            self.slots
                .iter()
                .any(|slot| slot.counters.iter().any(|c| c.as_ref() == Some(path)))
        })
    }
}

#[derive(Default)]
pub(super) struct TeamData {
    pub(super) counters: [[i64; 6]; SLOTS],
    pub(super) present: bool,
    last_entity: Option<(u32, u32)>,
    dirty_tick: Option<u32>,
    current: Option<TeamFrame>,
    previous: Option<TeamFrame>,
}

impl TeamData {
    pub(super) fn discard_previous(&mut self) {
        self.previous = None;
    }

    pub(super) fn invalidate_entity(&mut self) {
        self.last_entity = None;
        self.dirty_tick = None;
    }

    #[inline]
    pub(super) fn last_entity(&self) -> Option<(u32, u32)> {
        self.last_entity
    }

    #[inline]
    pub(super) fn is_dirty(&self) -> bool {
        self.dirty_tick.is_some()
    }

    #[inline]
    pub(super) fn mark_dirty(&mut self, entity: (u32, u32), tick: u32) {
        self.present = true;
        self.last_entity = Some(entity);
        self.dirty_tick = Some(tick);
    }

    #[inline]
    pub(super) fn take_dirty(&mut self) -> Option<(u32, (u32, u32))> {
        let tick = self.dirty_tick.take()?;
        let entity = self.last_entity?;
        Some((tick, entity))
    }

    pub(super) fn touch(&mut self, entity: (u32, u32), tick: u32, retain_previous: bool) -> bool {
        if self.last_entity != Some(entity) {
            return false;
        }
        let Some(current) = self.current.as_ref() else {
            return false;
        };
        let values = current.values;
        self.observe(Some(entity), tick, values, retain_previous);
        true
    }

    pub(super) fn observe(
        &mut self,
        entity: Option<(u32, u32)>,
        tick: u32,
        values: FrameValues,
        retain_previous: bool,
    ) {
        self.present = true;
        self.last_entity = entity;
        self.dirty_tick = None;
        let old = self.current.replace(TeamFrame { tick, values });
        if retain_previous {
            if let Some(old) = old.filter(|frame| frame.tick != tick) {
                self.previous = Some(old);
            }
        }
    }

    pub(super) fn values(&self, prefer_previous: bool) -> Option<&FrameValues> {
        if !self.present {
            return None;
        }
        let frame = if prefer_previous {
            self.previous.as_ref().or(self.current.as_ref())
        } else {
            self.current.as_ref()
        };
        frame.map(|frame| &frame.values)
    }
}
