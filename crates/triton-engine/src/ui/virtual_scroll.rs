//! Virtualized list and grid scrolling (`virtual_list`, `virtual_list_variable`,
//! `virtual_grid`).
//!
//! Only builds, lays out, and paints the visible viewport range plus a small
//! overscan buffer while preserving exact total content height, scrollbar thumb
//! sizing/dragging, `ScrollMetrics`, keyboard navigation, offscreen reveal, and
//! `tree_json()` inspection for collections of arbitrary size.

use std::ops::Range;

use super::{Element, InputEvent, Key, LocalEventCtx, NodeKey, WidgetStateStore, box_, col, row};
use crate::platform::ViewContext;

/// Widget-local navigation & reveal state stored per virtual list/grid key.
#[derive(Debug, Clone, Default)]
pub struct VirtualScrollState {
    /// Currently selected / active logical item index (for keyboard navigation).
    pub active_index: Option<usize>,
    /// Pending offscreen reveal request resolved before building the viewport.
    pub pending_reveal: Option<usize>,
}

/// Request a virtual list or grid (`key`) to reveal `index` on the next frame.
///
/// The offset is resolved before computing the visible window so offscreen
/// items that have not been constructed yet are materialized immediately.
pub fn virtual_scroll_to_index(
    state: &mut WidgetStateStore,
    key: impl Into<NodeKey>,
    index: usize,
) {
    let key = key.into();
    let vs = state.get_or_default::<VirtualScrollState>(key);
    vs.active_index = Some(index);
    vs.pending_reveal = Some(index);
}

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
    /// Enable keyboard Up/Down/PageUp/PageDown/Home/End navigation when focused.
    pub keyboard_navigation: bool,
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
            keyboard_navigation: true,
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

    #[must_use]
    pub fn keyboard_navigation(mut self, enabled: bool) -> Self {
        self.keyboard_navigation = enabled;
        self
    }

    /// Compute the visible item index range `(range, top_spacer_h, bottom_spacer_h)`
    /// for a given `scroll_y` and `viewport_h`.
    ///
    /// Clamps `scroll_y` against the current `total_height()` so shrinking
    /// `item_count` never yields an empty viewport, and accounts for the exact
    /// boundary gap so `top_spacer + window_height + bottom_spacer == total_height()`.
    pub fn visible_window(&self, scroll_y: f32, viewport_h: f32) -> (Range<usize>, f32, f32) {
        if self.item_count == 0 {
            return (0..0, 0.0, 0.0);
        }
        let total = self.total_height();
        let vp = viewport_h.max(1.0);
        let max_scroll = (total - vp).max(0.0);
        let clamped_scroll = scroll_y.clamp(0.0, max_scroll);
        let stride = (self.item_height + self.gap).max(1.0);

        let first_visible =
            ((clamped_scroll / stride).floor() as usize).min(self.item_count.saturating_sub(1));
        let visible_count = (vp / stride).ceil() as usize + 1;
        let start = first_visible
            .saturating_sub(self.overscan)
            .min(self.item_count.saturating_sub(1));
        let end = first_visible
            .saturating_add(visible_count)
            .saturating_add(self.overscan)
            .min(self.item_count)
            .max(start.saturating_add(1).min(self.item_count));

        let top_spacer = if start == 0 {
            0.0
        } else {
            start as f32 * stride
        };
        let window_count = end.saturating_sub(start);
        let window_height = if window_count == 0 {
            0.0
        } else {
            window_count as f32 * self.item_height + (window_count - 1) as f32 * self.gap
        };
        // Exact trailing extent including the gap between item `end - 1` and item `end`.
        let bottom_spacer = (total - top_spacer - window_height).max(0.0);
        (start..end, top_spacer, bottom_spacer)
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
    ctx: &mut ViewContext<'_>,
    spec: VirtualList,
    mut render_item: impl FnMut(usize) -> Element<M>,
) -> Element<M> {
    let viewport_h = spec.viewport_height.unwrap_or_else(|| {
        let m = ctx.scroll_metrics(spec.key);
        if m.viewport_h > 1.0 {
            m.viewport_h
        } else {
            ctx.logical_size.1 as f32
        }
    });

    // Resolve any pending offscreen reveal request before computing the window.
    let mut scroll_y = ctx.scroll_offset(spec.key);
    let mut revealed_scroll_y = None;
    if let Some(target_idx) = ctx
        .state
        .get_or_default::<VirtualScrollState>(spec.key)
        .pending_reveal
        .take()
    {
        scroll_y = spec.scroll_offset_for_index(target_idx, scroll_y, viewport_h);
        revealed_scroll_y = Some(scroll_y);
    }

    let (range, top_spacer, bottom_spacer) = spec.visible_window(scroll_y, viewport_h);

    let mut container = col().id(spec.key).scroll_y();
    container.scroll_y_override = revealed_scroll_y;
    if spec.keyboard_navigation && spec.item_count > 0 {
        let nav_spec = spec;
        let nav_vp = viewport_h;
        container = container
            .focusable()
            .on_key_local(move |ev, cx| handle_virtual_list_key(ev, cx, nav_spec, nav_vp));
    }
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

fn handle_virtual_list_key(
    ev: &InputEvent,
    cx: &mut LocalEventCtx<'_>,
    spec: VirtualList,
    viewport_h: f32,
) -> bool {
    let InputEvent::KeyDown { key, modifiers, .. } = ev else {
        return false;
    };
    if modifiers.ctrl || modifiers.alt || modifiers.logo || spec.item_count == 0 {
        return false;
    }
    let stride = (spec.item_height + spec.gap).max(1.0);
    let page_step = ((viewport_h / stride).floor() as usize).max(1);
    let cur = cx
        .state
        .get_or_default::<VirtualScrollState>(spec.key)
        .active_index;
    let last = spec.item_count - 1;
    let next = match key {
        Key::Down => cur.map_or(0, |i| (i + 1).min(last)),
        Key::Up => cur.map_or(0, |i| i.saturating_sub(1)),
        Key::PageDown => cur.map_or(0, |i| i.saturating_add(page_step).min(last)),
        Key::PageUp => cur.map_or(0, |i| i.saturating_sub(page_step)),
        Key::Home => 0,
        Key::End => last,
        _ => return false,
    };
    let vs = cx.state.get_or_default::<VirtualScrollState>(spec.key);
    vs.active_index = Some(next);
    vs.pending_reveal = None;
    let cur_scroll = cx.interaction.scroll_offset(spec.key);
    let target_scroll = spec.scroll_offset_for_index(next, cur_scroll, viewport_h);
    cx.interaction.set_scroll_offset(spec.key, target_scroll);
    cx.mark_dirty();
    true
}

/// Cached cumulative item start positions for O(log N) variable-height lookup.
#[derive(Debug, Default)]
struct VariableHeightCache {
    len: usize,
    gap_bits: u32,
    fingerprint: u64,
    /// `starts[i]` is the top y-offset of item `i`; `starts.len() == len`.
    starts: Vec<f32>,
    total_h: f32,
}

impl VariableHeightCache {
    fn fingerprint(heights: &[f32]) -> u64 {
        // Full FNV-1a over length + every item height so any single-row edit
        // invalidates prefix sums accurately (even past 256 items).
        let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ (heights.len() as u64);
        for &v in heights {
            h ^= v.to_bits() as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        h
    }

    fn ensure(&mut self, heights: &[f32], gap: f32) {
        let gap_bits = gap.to_bits();
        let fp = Self::fingerprint(heights);
        if self.len == heights.len() && self.gap_bits == gap_bits && self.fingerprint == fp {
            return;
        }
        self.starts.clear();
        self.starts.reserve(heights.len());
        let mut y = 0.0f32;
        for &h in heights {
            self.starts.push(y);
            y += h.max(1.0) + gap;
        }
        self.total_h = if heights.is_empty() {
            0.0
        } else {
            (y - gap).max(0.0)
        };
        self.len = heights.len();
        self.gap_bits = gap_bits;
        self.fingerprint = fp;
    }

    /// Binary search for the first item whose bottom edge `>= scroll_y` and
    /// last item whose top edge `<= scroll_y + viewport_h`.
    fn visible_window(
        &self,
        heights: &[f32],
        scroll_y: f32,
        viewport_h: f32,
        overscan: usize,
    ) -> (Range<usize>, f32, f32) {
        if heights.is_empty() {
            return (0..0, 0.0, 0.0);
        }
        let vp = viewport_h.max(1.0);
        let max_scroll = (self.total_h - vp).max(0.0);
        let clamped_scroll = scroll_y.clamp(0.0, max_scroll);
        let view_bottom = clamped_scroll + vp;

        // First index `i` where `starts[i] + heights[i] >= clamped_scroll`.
        let first_vis = self
            .starts
            .partition_point(|&start| start < clamped_scroll)
            .saturating_sub(1);
        let first_vis = if self.starts[first_vis] + heights[first_vis].max(1.0) < clamped_scroll
            && first_vis + 1 < heights.len()
        {
            first_vis + 1
        } else {
            first_vis
        };

        // First index `i` where `starts[i] > view_bottom`.
        let last_vis = self
            .starts
            .partition_point(|&start| start <= view_bottom)
            .max(first_vis + 1)
            .min(heights.len());

        let start = first_vis.saturating_sub(overscan);
        let end = last_vis.saturating_add(overscan).min(heights.len());

        let top_spacer = self.starts[start];
        let rendered_end_y = if start < end {
            self.starts[end - 1] + heights[end - 1].max(1.0)
        } else {
            top_spacer
        };
        let bottom_spacer = (self.total_h - rendered_end_y).max(0.0);
        (start..end, top_spacer, bottom_spacer)
    }

    fn scroll_offset_for_index(
        &self,
        heights: &[f32],
        index: usize,
        current_scroll: f32,
        viewport_h: f32,
    ) -> f32 {
        if heights.is_empty() || self.starts.is_empty() {
            return 0.0;
        }
        let idx = index.min(heights.len() - 1);
        let item_top = self.starts[idx];
        let item_bottom = item_top + heights[idx].max(1.0);
        let max_scroll = (self.total_h - viewport_h).max(0.0);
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

/// Build a virtualized vertical list with per-item variable heights (`heights`),
/// only constructing, laying out, and painting items intersecting the viewport
/// plus `overscan` items on each side.
///
/// Caches cumulative prefix heights in `ctx.state` and uses O(log N) binary
/// search on scroll frames.
pub fn virtual_list_variable<M>(
    ctx: &mut ViewContext<'_>,
    key: impl Into<NodeKey>,
    heights: &[f32],
    gap: f32,
    overscan: usize,
    viewport_height: Option<f32>,
    mut render_item: impl FnMut(usize) -> Element<M>,
) -> Element<M> {
    let key = key.into();
    let mut scroll_y = ctx.scroll_offset(key);
    let viewport_h = viewport_height.unwrap_or_else(|| {
        let m = ctx.scroll_metrics(key);
        if m.viewport_h > 1.0 {
            m.viewport_h
        } else {
            ctx.logical_size.1 as f32
        }
    });
    let gap = gap.max(0.0);

    let pending_reveal = ctx
        .state
        .get_or_default::<VirtualScrollState>(key)
        .pending_reveal
        .take();
    let mut revealed_scroll_y = None;

    let (range, top_spacer, bottom_spacer) = {
        let cache = ctx.state.get_or_default::<VariableHeightCache>(key);
        cache.ensure(heights, gap);
        if let Some(target_idx) = pending_reveal {
            scroll_y = cache.scroll_offset_for_index(heights, target_idx, scroll_y, viewport_h);
            revealed_scroll_y = Some(scroll_y);
        }
        cache.visible_window(heights, scroll_y, viewport_h, overscan)
    };

    let mut container = col().id(key).scroll_y();
    container.scroll_y_override = revealed_scroll_y;
    if top_spacer > 0.0 {
        container = container.child(box_().w_full().h(top_spacer).flex_shrink(0.0));
    }
    if !range.is_empty() {
        let mut window = col().w_full().gap(gap).flex_shrink(0.0);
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
    pub keyboard_navigation: bool,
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
            keyboard_navigation: true,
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

    #[must_use]
    pub fn keyboard_navigation(mut self, enabled: bool) -> Self {
        self.keyboard_navigation = enabled;
        self
    }

    pub fn row_count(&self) -> usize {
        self.item_count.div_ceil(self.columns.max(1))
    }
}

/// Build a virtualized grid that only constructs, lays out, and paints the
/// visible rows plus overscan.
pub fn virtual_grid<M>(
    ctx: &mut ViewContext<'_>,
    spec: VirtualGrid,
    mut render_item: impl FnMut(usize) -> Element<M>,
) -> Element<M> {
    let cols = spec.columns.max(1);
    let viewport_h = spec.viewport_height.unwrap_or_else(|| {
        let m = ctx.scroll_metrics(spec.key);
        if m.viewport_h > 1.0 {
            m.viewport_h
        } else {
            ctx.logical_size.1 as f32
        }
    });
    let row_list = VirtualList {
        key: spec.key,
        item_count: spec.row_count(),
        item_height: spec.row_height,
        gap: spec.gap_y,
        overscan: spec.overscan_rows,
        viewport_height: Some(viewport_h),
        keyboard_navigation: false,
    };

    // Resolve pending item-level reveal by mapping item index -> row index.
    let mut scroll_y = ctx.scroll_offset(spec.key);
    let mut revealed_scroll_y = None;
    if let Some(target_item) = ctx
        .state
        .get_or_default::<VirtualScrollState>(spec.key)
        .pending_reveal
        .take()
    {
        let target_row = target_item.min(spec.item_count.saturating_sub(1)) / cols;
        scroll_y = row_list.scroll_offset_for_index(target_row, scroll_y, viewport_h);
        revealed_scroll_y = Some(scroll_y);
    }

    let (row_range, top_spacer, bottom_spacer) = row_list.visible_window(scroll_y, viewport_h);

    let mut container = col().id(spec.key).scroll_y();
    container.scroll_y_override = revealed_scroll_y;
    if spec.keyboard_navigation && spec.item_count > 0 {
        container = container.focusable().on_key_local(move |ev, cx| {
            handle_virtual_grid_key(ev, cx, spec, row_list, viewport_h)
        });
    }
    if top_spacer > 0.0 {
        container = container.child(box_().w_full().h(top_spacer).flex_shrink(0.0));
    }
    if !row_range.is_empty() {
        let mut window = col().w_full().gap(spec.gap_y).flex_shrink(0.0);
        for row_idx in row_range {
            let start = row_idx * cols;
            let end = (start + cols).min(spec.item_count);
            let mut r = row().w_full().h(spec.row_height).gap(spec.gap_x);
            for item_idx in start..end {
                r = r.child(render_item(item_idx).flex_shrink(0.0).flex_1().min_w(0.0));
            }
            // Fill trailing slots in a partial last row so item widths stay uniform.
            for _ in end..(start + cols) {
                r = r.child(box_().flex_1().min_w(0.0));
            }
            window = window.child(r.flex_shrink(0.0));
        }
        container = container.child(window);
    }
    if bottom_spacer > 0.0 {
        container = container.child(box_().w_full().h(bottom_spacer).flex_shrink(0.0));
    }
    container
}

fn handle_virtual_grid_key(
    ev: &InputEvent,
    cx: &mut LocalEventCtx<'_>,
    spec: VirtualGrid,
    row_list: VirtualList,
    viewport_h: f32,
) -> bool {
    let InputEvent::KeyDown { key, modifiers, .. } = ev else {
        return false;
    };
    if modifiers.ctrl || modifiers.alt || modifiers.logo || spec.item_count == 0 {
        return false;
    }
    let cols = spec.columns.max(1);
    let last = spec.item_count - 1;
    let cur = cx
        .state
        .get_or_default::<VirtualScrollState>(spec.key)
        .active_index;
    let next = match key {
        Key::Right => cur.map_or(0, |i| (i + 1).min(last)),
        Key::Left => cur.map_or(0, |i| i.saturating_sub(1)),
        Key::Down => cur.map_or(0, |i| i.saturating_add(cols).min(last)),
        Key::Up => cur.map_or(0, |i| i.saturating_sub(cols)),
        Key::Home => 0,
        Key::End => last,
        _ => return false,
    };
    let vs = cx.state.get_or_default::<VirtualScrollState>(spec.key);
    vs.active_index = Some(next);
    vs.pending_reveal = None;
    let target_row = next / cols;
    let cur_scroll = cx.interaction.scroll_offset(spec.key);
    let target_scroll = row_list.scroll_offset_for_index(target_row, cur_scroll, viewport_h);
    cx.interaction.set_scroll_offset(spec.key, target_scroll);
    cx.mark_dirty();
    true
}
