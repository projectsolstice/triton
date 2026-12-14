//! Style-agnostic drag-to-reorder target calculations shared across surfaces
//! (Dock pins, Quick Settings tile grid, Settings bar widget sections).

/// Target index for a 1D linear drag (horizontal or vertical list) given the
/// item's starting index, list length, pointer displacement along the axis,
/// and the pitch (item size + gap) in logical pixels.
pub fn linear_target(origin: usize, len: usize, delta_px: f32, step_px: f32) -> usize {
    if len <= 1 {
        return 0;
    }
    let step = step_px.max(1.0);
    let offset = (delta_px / step).round() as isize;
    (origin as isize + offset).clamp(0, (len - 1) as isize) as usize
}

/// Target index for a 2D row-major grid drag with `cols` columns given the
/// item's starting index, item count, `(dx, dy)` displacement, and
/// `(col_step, row_step)` cell pitch in logical pixels.
pub fn grid_target(
    origin: usize,
    len: usize,
    cols: usize,
    delta: (f32, f32),
    step: (f32, f32),
) -> usize {
    if len <= 1 || cols == 0 {
        return 0;
    }
    let cols_i = cols as isize;
    let origin_col = (origin % cols) as isize;
    let origin_row = (origin / cols) as isize;
    let max_row = ((len - 1) / cols) as isize;
    let target_col =
        (origin_col + (delta.0 / step.0.max(1.0)).round() as isize).clamp(0, cols_i - 1);
    let target_row = (origin_row + (delta.1 / step.1.max(1.0)).round() as isize).clamp(0, max_row);
    ((target_row * cols_i + target_col) as usize).min(len - 1)
}

/// Nearest `(section, index)` drop slot along a vertical stack of sections
/// given the dragged item's starting center `origin_y`, pointer `delta_y`,
/// and candidate `(section, index, center_y)` slots.
pub fn sectioned_target<S: Copy>(
    origin_y: f32,
    delta_y: f32,
    slots: &[(S, usize, f32)],
) -> Option<(S, usize)> {
    let pointer_y = origin_y + delta_y;
    slots
        .iter()
        .min_by(|a, b| (a.2 - pointer_y).abs().total_cmp(&(b.2 - pointer_y).abs()))
        .map(|&(section, index, _)| (section, index))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linear_clamps_to_bounds() {
        assert_eq!(linear_target(1, 4, 52.0, 50.0), 2);
        assert_eq!(linear_target(1, 4, -500.0, 50.0), 0);
        assert_eq!(linear_target(1, 4, 500.0, 50.0), 3);
        assert_eq!(linear_target(0, 0, 100.0, 50.0), 0);
    }

    #[test]
    fn grid_maps_two_columns_and_clamps_last_row() {
        // 5 items in 2 columns: row 0 = [0, 1], row 1 = [2, 3], row 2 = [4]
        assert_eq!(grid_target(0, 5, 2, (160.0, 0.0), (150.0, 60.0)), 1);
        assert_eq!(grid_target(0, 5, 2, (0.0, 62.0), (150.0, 60.0)), 2);
        // Bottom-right empty cell clamps to the last item (4).
        assert_eq!(grid_target(1, 5, 2, (0.0, 125.0), (150.0, 60.0)), 4);
    }

    #[test]
    fn sectioned_picks_nearest_slot_across_sections() {
        let slots = [(0, 0, 20.0), (0, 1, 64.0), (1, 0, 160.0), (2, 0, 260.0)];
        assert_eq!(sectioned_target(20.0, 130.0, &slots), Some((1, 0)));
        assert_eq!(sectioned_target(20.0, 300.0, &slots), Some((2, 0)));
    }
}
