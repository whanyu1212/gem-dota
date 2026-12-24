//! Bounded, lazy projections of the immutable index. No Arrow dependency or
//! additional parse-time storage. Buffers follow Arrow's primitive layout.

use super::{StateIndex, StateLayers};

/// Upper bound on the number of rows crossing the native boundary at once.
const PAGE: usize = 65_536;
// Strings may repeat shared replay values. Flush after the row that crosses
// this threshold, so even a single oversized value still makes progress.
const STRING_BYTES: usize = 8 << 20;

/// One nullable Arrow column. Strings have an extra buffer of i64 byte offsets.
pub struct ExportColumn {
    pub name: &'static str,
    pub data_type: &'static str,
    pub validity: Vec<u8>,
    pub offsets: Vec<u8>,
    pub values: Vec<u8>,
}

/// A page of one table, including typed columns even when there are no rows.
pub struct ExportBatch {
    full: bool,
    pub rows: usize,
    pub columns: Vec<ExportColumn>,
}

impl ExportBatch {
    /// Whether the caller needs to request another page.
    #[must_use]
    pub fn is_full(&self) -> bool {
        self.full
    }
}

// Skip whole histories when resuming a high-volume stream. Visiting every
// preceding point again would make pagination quadratic in the row count.
fn resume<I: ExactSizeIterator>(
    groups: impl Iterator<Item = I>,
    mut offset: usize,
) -> impl Iterator<Item = I::Item> {
    groups.flat_map(move |group| {
        let skip = offset.min(group.len());
        offset -= skip;
        group.skip(skip)
    })
}

fn bit(buffer: &mut Vec<u8>, row: usize, value: bool) {
    if row & 7 == 0 {
        buffer.push(0);
    }
    buffer[row / 8] |= u8::from(value) << (row % 8);
}

trait Scalar: Default {
    const TYPE: &'static str;
    const VARIABLE: bool = false;
    fn append(self, column: &mut ExportColumn, row: usize);
}

macro_rules! number {
    ($ty:ty, $name:literal) => {
        impl Scalar for $ty {
            const TYPE: &'static str = $name;
            fn append(self, column: &mut ExportColumn, _: usize) {
                column.values.extend_from_slice(&self.to_le_bytes());
            }
        }
    };
}
number!(u32, "uint32");
number!(u64, "uint64");
number!(i32, "int32");
number!(i64, "int64");
number!(f32, "float32");
number!(f64, "float64");

impl Scalar for bool {
    const TYPE: &'static str = "bool";
    fn append(self, column: &mut ExportColumn, row: usize) {
        bit(&mut column.values, row, self);
    }
}

impl Scalar for &str {
    const VARIABLE: bool = true;
    const TYPE: &'static str = "large_string";
    fn append(self, column: &mut ExportColumn, _: usize) {
        column.values.extend_from_slice(self.as_bytes());
        column
            .offsets
            .extend_from_slice(&(column.values.len() as i64).to_le_bytes());
    }
}

impl ExportColumn {
    fn new<T: Scalar>(name: &'static str) -> Self {
        Self {
            name,
            data_type: T::TYPE,
            validity: Vec::new(),
            offsets: if T::TYPE == "large_string" {
                vec![0; 8]
            } else {
                Vec::new()
            },
            values: Vec::new(),
        }
    }

    fn push<T: Scalar>(&mut self, row: usize, value: impl Into<Option<T>>) {
        let value = value.into();
        bit(&mut self.validity, row, value.is_some());
        value.unwrap_or_default().append(self, row);
    }
}

// Keep the name, type and projection together. A page owns only its output
// buffers. The iterator borrows the index for the duration of this call.
macro_rules! batch {
    ($offset:expr, $iter:expr, |$row:pat_param| { $($field:ident: $ty:ty = $value:expr),+ $(,)? }) => {{
        use super::{ExportBatch, ExportColumn, PAGE};
        struct Columns { $($field: ExportColumn),+ }
        let mut out = Columns { $($field: ExportColumn::new::<$ty>(stringify!($field))),+ };
        let mut rows = 0;
        let mut full = false;
        for $row in ($iter).skip($offset).take(PAGE) {
            $(out.$field.push::<$ty>(rows, $value);)+
            rows += 1;
            let bytes = 0 $(+ if <$ty as super::Scalar>::VARIABLE { out.$field.values.len() } else { 0 })+;
            if bytes >= super::STRING_BYTES || rows == PAGE {
                full = true;
                break;
            }
        }
        ExportBatch { full, rows, columns: vec![$(out.$field),+] }
    }};
}

mod heroes;
mod map;
mod mobile;
mod projectiles;

fn unknown_mask(slots: &[usize]) -> u32 {
    slots.iter().fold(0, |mask, slot| mask | (1 << slot))
}

impl StateIndex {
    /// Read a page by logical row offset. The layer mask scopes shared movement tables.
    /// Returns None for unknown tables, an unrequested tracking model or legacy
    /// anonymous courier frames without a stable identity for history joins.
    #[must_use]
    pub fn export_page(
        &self,
        table: &str,
        offset: usize,
        layers: StateLayers,
        estimates: bool,
    ) -> Option<ExportBatch> {
        if table.starts_with("courier")
            && self.courier_histories.is_none()
            && !self.courier_entries.is_empty()
        {
            return None;
        }
        if table == "tracking_estimates"
            && !(layers.contains(StateLayers::PROJECTILES)
                && estimates
                && self.config.estimate_tracking())
        {
            return None;
        }
        self.hero_page(table, offset)
            .or_else(|| self.map_page(table, offset))
            .or_else(|| self.mobile_page(table, offset, layers))
            .or_else(|| self.projectile_page(table, offset))
    }

    /// Timer anchor and per-layer recording bounds are distinct from the final replay tick.
    #[must_use]
    pub fn export_bounds(&self) -> (Option<u32>, Option<u32>, Option<u32>) {
        (
            self.timer_anchor_tick,
            self.creeps.as_ref().map(|c| c.horizon),
            self.projectiles.as_ref().map(|p| p.horizon),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collectors::projectiles::{Event, Evidence, History};
    use crate::world::StateConfig;

    #[test]
    fn resume_across_empty_and_partial_histories() {
        let groups = [0..2, 2..2, 2..10, 10..20];
        for offset in 0..=21 {
            assert!(resume(groups.clone().into_iter(), offset).eq((0..20).skip(offset)));
        }
    }

    #[test]
    fn shared_strings_force_a_short_page_and_resume_at_the_next_row() {
        let name = "a".repeat(64 * 1024);
        let page = |offset| {
            batch!(offset, 0u32..129, |i| {
                id: u32 = i,
                value: &str = name.as_str(),
            })
        };
        let first = page(0);
        assert!(first.is_full());
        assert_eq!(first.rows, 128);
        let last = page(first.rows);
        assert!(!last.is_full());
        assert_eq!(last.rows, 1);
        assert_eq!(last.columns[0].values, 128_u32.to_le_bytes());
    }

    #[test]
    fn control_point_and_clear_keep_wire_order_and_validity() {
        let mut history = History::default();
        for (id, vector) in [Some((1.25, -2.5, 0.0)), None].into_iter().enumerate() {
            history.events.push(Event {
                id,
                tick: 12,
                data: Evidence::ControlPoint {
                    handle: 0,
                    point: Some(0),
                    vector,
                },
            });
        }
        let layers = StateLayers::PROJECTILES;
        let index = StateIndex::build(
            StateConfig::try_new(layers).unwrap(),
            Default::default(),
            Default::default(),
        )
        .with_projectiles(Some(Box::new(history)));
        assert!(
            index
                .export_page("tracking_estimates", 0, layers, true)
                .is_none()
        );
        let batch = index
            .export_page("projectile_events", 0, layers, false)
            .unwrap();
        assert_eq!(batch.rows, 2);
        let column = |name| batch.columns.iter().find(|c| c.name == name).unwrap();
        assert_eq!(column("message_id").values, 622_i32.to_le_bytes().repeat(2));
        assert_eq!(column("vector_y").validity, [1]);
        assert_eq!(column("vector_y").values[..4], (-2.5_f32).to_le_bytes());
        assert_eq!(column("vector_z").validity, [1]);
        assert_eq!(column("event_id").values[8..], 1_u64.to_le_bytes());
    }
}
