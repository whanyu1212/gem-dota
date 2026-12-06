//! OpenDota interval coordinates from Parse.getPreciseLocation and CreateParsedDataBlob.expand.

pub(super) const CELL_SIZE: f64 = 128.0;

/// Java performs the world-to-cell division in single precision.
pub(super) fn od_cell(world: f64) -> f64 {
    f64::from(world as f32 / CELL_SIZE as f32)
}

// Math.round resolves ties towards positive infinity, including for negative positions.
fn java_round(value: f64) -> i64 {
    let floor = value.floor();
    floor as i64 + i64::from(value - floor >= 0.5)
}

/// expand() multiplies in double precision, then divides the rounded value as a float.
pub(super) fn od_one_decimal(cell: f64) -> f64 {
    f64::from(java_round(cell * 10.0) as f32 / 10.0)
}

/// In-game interval entries pass through expand() before the lane cell key is built.
#[must_use]
pub fn od_cell_index(world: f64, expanded: bool) -> i64 {
    let cell = od_cell(world);
    java_round(if expanded { od_one_decimal(cell) } else { cell })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_cell_boundaries() {
        for (cell, raw, expanded) in [
            (92.5, 93, 93),
            (91.46, 91, 92),
            (-2.5, -2, -2),
            (-2.54, -3, -2),
            (0.499_999_99, 1, 1), // the float32 conversion lands on exactly 0.5
            (1.449_999_99, 1, 2),
        ] {
            let world = cell * 128.0;
            assert_eq!(od_cell_index(world, false), raw, "raw {cell}");
            assert_eq!(od_cell_index(world, true), expanded, "expanded {cell}");
        }
    }
}
