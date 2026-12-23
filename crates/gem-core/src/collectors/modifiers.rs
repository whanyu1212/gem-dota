//! Live ActiveModifiers writes (pinned Manta modifier.go and Clarity Modifiers.java).
//! Decode once for enabled layers. Both resolve against completed packet state.

use std::sync::Arc;

use prost::Message;

use crate::proto::{CdotaModifierBuffTableEntry as Buff, DotaModifierEntryType};
use crate::state::string_table::{StringTable, StringTables, TableEntry};

const TABLE: &str = "ActiveModifiers";
pub(super) type Identity = (u32, i32, i32);

#[derive(Default)]
pub(super) struct ModifierBatch {
    pub table: Option<(u64, usize)>,
    pub writes: Vec<(i64, Option<Buff>)>,
}

impl ModifierBatch {
    fn select(&mut self, table: Option<(u64, usize)>) {
        if self.table != table {
            self.table = table;
            self.writes.clear();
        }
    }

    pub fn queue(&mut self, epoch: u64, table: &StringTable, changes: &[TableEntry]) {
        if table.name() == TABLE {
            self.select(Some((epoch, table.index())));
            self.writes.extend(
                changes
                    .iter()
                    .map(|e| (e.index, Buff::decode(e.value.as_slice()).ok())),
            );
        }
    }

    pub fn finish(&mut self, tables: &StringTables) {
        self.select(tables.by_name(TABLE).map(|t| (tables.epoch(), t.index())));
    }
}

pub(super) fn valid_entry(buff: &Buff) -> Option<(&Buff, Identity, DotaModifierEntryType)> {
    let kind = DotaModifierEntryType::try_from(
        buff.entry_type
            .unwrap_or(DotaModifierEntryType::Active as i32),
    )
    .ok()?;
    let parent = buff.parent.filter(|&h| h != 0xff_ffff)?;
    Some((buff, (parent, buff.index?, buff.serial_num?), kind))
}

pub(super) fn modifier_name<'a>(tables: &'a StringTables, buff: &Buff) -> Option<&'a Arc<str>> {
    let entry = tables
        .by_name("ModifierNames")?
        .get(i64::from(buff.modifier_class?))?;
    (!entry.key.is_empty()).then_some(&entry.key)
}
