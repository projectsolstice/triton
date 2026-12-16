//! Virtualized list and grid scrolling (`virtual_list`, `virtual_list_variable`,
//! `virtual_grid`).
//!
//! Only builds, lays out, and paints the visible viewport range plus a small
//! overscan buffer while preserving exact total content height, scrollbar thumb
//! sizing/dragging, `ScrollMetrics`, and `tree_json()` inspection for
//! collections of arbitrary size.

use std::ops::Range;

use super::{Element, NodeKey, box_, col, row};
use crate::platform::ViewContext;

/// Configuration for a fixed-height [`virtual_list`].
#[derive(Debug, Clone, Copy)]
pub struct VirtualList {
    /// Stable scroll container key (used for scroll offset & metrics).
    pub key: NodeKey,
    /// Total number of logical items in the collection.
    pub item_count: usize,
    /// Fixed height of each item in logical px.
    pub item_height: f32,
    /// Vertical gap between adjacent items in logical px.
    pub gap: f32,
    /// Extra items rendered above and below the viewport to absorb fast scrolls.
    pub overscan: usize,
    /// Optional explicit viewport height; when `None`, uses the last painted
    /// [`crate::ScrollMetrics::viewport_h`] or `ctx.logical_size.1`.
    pub viewport_height: Option<f32>,
}

impl VirtualList {
    pub fn new(key: impl Into<NodeKey>, item_count: usize, item_height: f32) -> Self {
        Self {
            key: key.into(),
            item_count,
            item_height: item_height.max(1.0),
            gap: 0.0,
            overscan: 3,
            viewport_height: None,
        }
    }

    #[must_use]
    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = gap.max(0.0);
        self
    }

    #[must_use]
    pub fn overscan(mut self, count: usize) -> Self {
        self.overscan = count;
        self
    }

    #[must_use]
    pub fn viewport_height(mut self, height: f32) -> Self {
        self.viewport_height = Some(height.max(1.0));
        self
    }

    /// Compute the visible item index range `(range, top_spacer_h, bottom_spacer_h)`
    /// for a given `scroll_y` and `viewport_h`.
    pub fn visible_window(&self, scroll_y: f32, viewport_h: f32) -> (Range<usize>, f32, f32) {
        if self.item_count == 0 {
            return (0..0, 0.0, 0.0);
        }
        let stride = (self.item_height + self.gap).max(1.0);
        let first_visible = (scroll_y.max(0.0) / stride).floor() as usize;
        let visible_count = (viewport_h.max(1.0) / stride).ceil() as usize + 1;
        let start = first_visible
            .saturating_sub(self.overscan)
            .min(self.item_count);
        let end = (first_visible + visible_count + self.overscan).min(self.item_count);
        let top_spacer = if start == 0 {
            0.0
        } else {
            start as f32 * stride
        };
        let remaining = self.item_count.saturating_sub(end);
        let bottom_spacer = if remaining == 0 {
            0.0
        } else {
            remaining as f32 * stride - self.gap
        };
        (start..end, top_spacer, bottom_spacer.max(0.0))
    }

    /// Total content height in logical px.
    pub fn total_height(&self) -> f32 {
        if self.item_count == 0 {
            0.0
        } else {
            self.item_count as f32 * self.item_height + (self.item_count - 1) as f32 * self.gap
        }
    }

    /// Compute the minimum vertical scroll offset needed to reveal `index`
    /// inside a viewport of `viewport_h` logical px.
    pub fn scroll_offset_for_index(
        &self,
        index: usize,
        current_scroll: f32,
        viewport_h: f32,
    ) -> f32 {
        if self.item_count == 0 {
            return 0.0;
        }
        let idx = index.min(self.item_count - 1);
        let stride = self.item_height + self.gap;
        let item_top = idx as f32 * stride;
        let item_bottom = item_top + self.item_height;
        let max_scroll = (self.total_height() - viewport_h).max(0.0);
        let next = if item_top < current_scroll {
            item_top
        } else if item_bottom > current_scroll + viewport_h {
            item_bottom - viewport_h
        } else {
            current_scroll
        };
        next.clamp(0.0, max_scroll)
    }
}

/// Build a virtualized vertical list that only constructs, lays out, and paints
/// the visible viewport window plus overscan.
pub fn virtual_list<M>(
    ctx: &ViewContext<'_>,
    spec: VirtualList,
    mut render_item: impl FnMut(usize) -> Element<M>,
) -> Element<M> {
    let scroll_y = ctx.scroll_offset(spec.key);
    let viewport_h = spec.viewport_height.unwrap_or_else(|| {
        let m = ctx.scroll_metrics(spec.key);
        if m.viewport_h > 1.0 {
            m.viewport_h
        } else {
            ctx.logical_size.1 as f32
        }
    });
    let (range, top_spacer, bottom_spacer) = spec.visible_window(scroll_y, viewport_h);

    let mut container = col().id(spec.key).scroll_y();
    if top_spacer > 0.0 {
        container = container.child(box_().w_full().h(top_spacer).flex_shrink(0.0));
    }
    if !range.is_empty() {
        let mut window = col().w_full().gap(spec.gap).flex_shrink(0.0);
        for i in range {
            window = window.child(render_item(i).flex_shrink(0.0));
        }
        container = container.child(window);
    }
    if bottom_spacer > 0.0 {
        container = container.child(box_().w_full().h(bottom_spacer).flex_shrink(0.0));
    }
    container
}

/// Build a virtualized vertical list with per-item variable heights (`heights`),
/// only constructing, laying out, and painting items intersecting the viewport
/// plus `overscan` items on each side.
pub fn virtual_list_variable<M>(
    ctx: &ViewContext<'_>,
    key: impl Into<NodeKey>,
    heights: &[f32],
    gap: f32,
    overscan: usize,
    viewport_height: Option<f32>,
    mut render_item: impl FnMut(usize) -> Element<M>,
) -> Element<M> {
    let key = key.into();
    let scroll_y = ctx.scroll_offset(key);
    let viewport_h = viewport_height.unwrap_or_else(|| {
        let m = ctx.scroll_metrics(key);
        if m.viewport_h > 1.0 {
            m.viewport_h
        } else {
            ctx.logical_size.1 as f32
        }
    });
    let gap = gap.max(0.0);

    let mut y = 0.0f32;
    let mut first_vis = heights.len();
    let mut last_vis = 0usize;
    let mut starts: Vec<f32> = Vec::with_capacity(heights.len());
    for (i, &h) in heights.iter().enumerate() {
        starts.push(y);
        let h = h.max(1.0);
        let bottom = y + h;
        if bottom >= scroll_y && y <= scroll_y + viewport_h {
            if first_vis == heights.len() {
                first_vis = i;
            }
            last_vis = i + 1;
        }
        y = bottom + gap;
    }
    let total_h = if heights.is_empty() {
        0.0
    } else {
        (y - gap).max(0.0)
    };
    let start = if first_vis == heights.len() {
        0
    } else {
        first_vis.saturating_sub(overscan)
    };
    let end = if first_vis == heights.len() {
        0
    } else {
        (last_vis + overscan).min(heights.len())
    };

    let top_spacer = starts.get(start).copied().unwrap_or(0.0);
    let rendered_end_y = if end == 0 {
        0.0
    } else if end < heights.len() {
        starts[end]
    } else {
        total_h
    };
    let bottom_spacer = (total_h - rendered_end_y).max(0.0);

    let mut container = col().id(key).scroll_y();
    if top_spacer > 0.0 {
        container = container.child(box_().w_full().h(top_spacer).flex_shrink(0.0));
    }
    if start < end {
        let mut window = col().w_full().gap(gap).flex_shrink(0.0);
        for i in start..end {
            window = window.child(render_item(i).flex_shrink(0.0));
        }
        container = container.child(window);
    }
    if bottom_spacer > 0.0 {
        container = container.child(box_().w_full().h(bottom_spacer).flex_shrink(0.0));
    }
    container
}

/// Configuration for a fixed-row-height [`virtual_grid`].
#[derive(Debug, Clone, Copy)]
pub struct VirtualGrid {
    pub key: NodeKey,
    pub item_count: usize,
    pub columns: usize,
    pub row_height: f32,
    pub gap_x: f32,
    pub gap_y: f32,
    pub overscan_rows: usize,
    pub viewport_height: Option<f32>,
}

impl VirtualGrid {
    pub fn new(
        key: impl Into<NodeKey>,
        item_count: usize,
        columns: usize,
        row_height: f32,
    ) -> Self {
        Self {
            key: key.into(),
            item_count,
            columns: columns.max(1),
            row_height: row_height.max(1.0),
            gap_x: 0.0,
            gap_y: 0.0,
            overscan_rows: 2,
            viewport_height: None,
        }
    }

    #[must_use]
    pub fn gap(mut self, gap_x: f32, gap_y: f32) -> Self {
        self.gap_x = gap_x.max(0.0);
        self.gap_y = gap_y.max(0.0);
        self
    }

    #[must_use]
    pub fn overscan_rows(mut self, rows: usize) -> Self {
        self.overscan_rows = rows;
        self
    }

    #[must_use]
    pub fn viewport_height(mut self, height: f32) -> Self {
        self.viewport_height = Some(height.max(1.0));
        self
    }

    pub fn row_count(&self) -> usize {
        self.item_count.div_ceil(self.columns.max(1))
    }
}

/// Build a virtualized grid that only constructs, lays out, and paints the
/// visible rows plus overscan.
pub fn virtual_grid<M>(
    ctx: &ViewContext<'_>,
    spec: VirtualGrid,
    mut render_item: impl FnMut(usize) -> Element<M>,
) -> Element<M> {
    let cols = spec.columns.max(1);
    let row_list = VirtualList {
        key: spec.key,
        item_count: spec.row_count(),
        item_height: spec.row_height,
        gap: spec.gap_y,
        overscan: spec.overscan_rows,
        viewport_height: spec.viewport_height,
    };
    virtual_list(ctx, row_list, |row_idx| {
        let start = row_idx * cols;
        let end = (start + cols).min(spec.item_count);
        let mut r = row().w_full().h(spec.row_height).gap(spec.gap_x);
        for item_idx in start..end {
            r = r.child(render_item(item_idx).flex_1().min_w(0.0));
        }
        // Fill trailing slots in a partial last row so item widths stay uniform.
        for _ in end..(start + cols) {
            r = r.child(box_().flex_1().min_w(0.0));
        }
        r
    })
}
