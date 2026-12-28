//! The per-surface interaction state the runtime keeps between frames.

use std::collections::HashMap;
use std::time::Instant;

use super::{CursorShape, Modifiers, NodeKey, PointerButton};

/// Live scroll geometry and edge flags recorded for a scroll container during
/// the most recent paint pass (and kept in sync as the user scrolls).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ScrollMetrics {
    pub offset_y: f32,
    pub max_scroll_y: f32,
    pub viewport_h: f32,
    pub content_h: f32,
    pub offset_x: f32,
    pub max_scroll_x: f32,
    pub viewport_w: f32,
    pub content_w: f32,
}

impl ScrollMetrics {
    /// Whether the vertical scroll position is at (or within 0.5 px of) the top edge.
    pub fn is_scrolled_top(&self) -> bool {
        self.offset_y <= 0.5
    }

    /// Whether the vertical scroll position is at (or within 0.5 px of) the bottom edge.
    pub fn is_scrolled_bottom(&self) -> bool {
        self.offset_y >= (self.max_scroll_y - 0.5).max(0.0)
    }

    /// Whether the horizontal scroll position is at (or within 0.5 px of) the left edge.
    pub fn is_scrolled_left(&self) -> bool {
        self.offset_x <= 0.5
    }

    /// Whether the horizontal scroll position is at (or within 0.5 px of) the right edge.
    pub fn is_scrolled_right(&self) -> bool {
        self.offset_x >= (self.max_scroll_x - 0.5).max(0.0)
    }

    /// Whether vertical content overflows the viewport.
    pub fn can_scroll_y(&self) -> bool {
        self.max_scroll_y > 0.5
    }

    /// Whether horizontal content overflows the viewport.
    pub fn can_scroll_x(&self) -> bool {
        self.max_scroll_x > 0.5
    }

    /// Normalized vertical scroll progress in `0.0..=1.0`.
    pub fn progress_y(&self) -> f32 {
        if self.max_scroll_y > 0.5 {
            (self.offset_y / self.max_scroll_y).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

/// Where a scroll container puts an element it brings into view (see
/// [`InteractionState::request_scroll_into_view_aligned`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScrollAlign {
    /// Move by the least amount that shows the element, padding included;
    /// no motion when it is already visible.
    #[default]
    Nearest,
    /// Put the element's centre at the viewport's centre, as far as the
    /// content allows.
    Center,
}

/// Tuning preset for kinetic scroll deceleration and rubber-band snap-back.
const SCROLL_FRICTION: f32 = 5.5;
const STRETCH_FREQUENCY: f32 = 15.0;
const SWIPE_SPRING_K: f32 = 280.0;
const SWIPE_SPRING_DAMP: f32 = 34.0;
const MAX_OVERSCROLL_PX: f32 = 72.0;
const OVERSCROLL_RESISTANCE_SPAN: f32 = 90.0;

/// Single-axis kinetic scroll velocity and rubber-band overscroll state.
#[derive(Debug, Clone, Copy, Default)]
pub struct AxisPhysics {
    /// Kinetic velocity in logical px/s.
    pub vel: f32,
    /// Rubber-band overscroll displacement in logical px.
    pub overscroll: f32,
    /// `true` while fingers are actively scrolling on this axis.
    pub finger_active: bool,
}

impl AxisPhysics {
    pub fn is_animating(&self) -> bool {
        !self.finger_active && (self.vel.abs() > 12.0 || self.overscroll != 0.0)
    }

    fn apply_touchpad(&mut self, cur: f32, delta: f32, max_scroll: f32, dt: f32) -> (f32, bool) {
        self.finger_active = true;
        let mut next = cur + delta;
        let mut over = self.overscroll;

        if over.abs() > 0.01 && (over * delta) < 0.0 {
            let absorbed = delta.abs().min(over.abs()) * delta.signum();
            over += absorbed;
            let rem = delta - absorbed;
            next = cur + rem;
        }
        if next < 0.0 {
            let past = next;
            next = 0.0;
            let resist = 1.0 / (1.0 + over.abs() / OVERSCROLL_RESISTANCE_SPAN);
            over = (over + past * resist).clamp(-MAX_OVERSCROLL_PX, MAX_OVERSCROLL_PX);
        } else if next > max_scroll {
            let past = next - max_scroll;
            next = max_scroll;
            let resist = 1.0 / (1.0 + over.abs() / OVERSCROLL_RESISTANCE_SPAN);
            over = (over + past * resist).clamp(-MAX_OVERSCROLL_PX, MAX_OVERSCROLL_PX);
        }
        let changed = (next - cur).abs() > 0.001 || (over - self.overscroll).abs() > 0.001;
        self.overscroll = over;
        let inst_vel = (delta / dt).clamp(-4500.0, 4500.0);
        self.vel = self.vel * 0.45 + inst_vel * 0.55;
        (next, changed)
    }

    fn step(&mut self, cur: f32, max_scroll: f32, dt: f32) -> (Option<f32>, bool) {
        if max_scroll <= 0.5 {
            let changed = self.overscroll != 0.0 || cur != 0.0;
            *self = Self::default();
            return ((cur != 0.0).then_some(0.0), changed);
        }
        if self.finger_active {
            return (None, false);
        }
        if self.overscroll != 0.0 {
            // Exact critically damped solution. Stop at the edge so a quick
            // reversal cannot turn the spring's residual speed into a fling.
            let x = self.overscroll;
            let decay = (-STRETCH_FREQUENCY * dt).exp();
            let impulse = (self.vel + STRETCH_FREQUENCY * x) * dt;
            let next = (x + impulse) * decay;
            self.vel = (self.vel - STRETCH_FREQUENCY * impulse) * decay;
            self.overscroll = next.clamp(-MAX_OVERSCROLL_PX, MAX_OVERSCROLL_PX);
            if next * x <= 0.0 || (next.abs() < 0.25 && self.vel.abs() < 12.0) {
                self.overscroll = 0.0;
                self.vel = 0.0;
            }
            return (None, true);
        }
        if self.vel.abs() > 12.0 {
            let decay = (-SCROLL_FRICTION * dt).exp();
            let step = self.vel * dt;
            self.vel *= decay;
            let raw = cur + step;
            let next = if raw < 0.0 {
                self.overscroll = (raw * 0.35).clamp(-MAX_OVERSCROLL_PX, 0.0);
                self.vel *= 0.25;
                0.0
            } else if raw > max_scroll {
                self.overscroll = ((raw - max_scroll) * 0.35).clamp(0.0, MAX_OVERSCROLL_PX);
                self.vel *= 0.25;
                max_scroll
            } else {
                raw
            };
            if self.vel.abs() <= 12.0 {
                self.vel = 0.0;
            }
            return (Some(next), true);
        }
        (None, false)
    }
}

/// Per-container kinetic scroll momentum and rubber-band overscroll physics
/// (Phase 5 · #119). Settles cleanly to 0fps at rest and collapses to instant
/// clamped scrolling under `reduce_motion`.
#[derive(Debug, Clone, Copy, Default)]
pub struct ScrollPhysics {
    pub x: AxisPhysics,
    pub y: AxisPhysics,
    /// Timestamp of the last touchpad scroll sample (for velocity estimation).
    pub last_input_at: Option<Instant>,
    /// Timestamp of the last physics integration step.
    pub last_step_at: Option<Instant>,
}

impl ScrollPhysics {
    /// Whether this container still has active kinetic glide or overscroll
    /// spring-back that requires vsync frames.
    pub fn is_animating(&self) -> bool {
        self.y.is_animating() || self.x.is_animating()
    }
}

/// Live 1:1 2-finger touchpad swipe-back gesture state (Phase 5 · #119).
#[derive(Debug, Clone, Copy, Default)]
pub struct SwipeBackState {
    /// Key of the `NavigationView` (or `on_back_click` container) that owns
    /// this active swipe gesture, so adjacent views never move together.
    pub target: Option<NodeKey>,
    /// Current rightward drag offset in logical px (`>= 0.0`).
    pub offset_x: f32,
    /// Estimated rightward velocity in logical px/s.
    pub vel_x: f32,
    /// `true` while fingers are actively swiping horizontally.
    pub active: bool,
    /// Timestamp of the last swipe sample.
    pub last_input_at: Option<Instant>,
    /// Timestamp of the last spring-back integration step.
    pub last_step_at: Option<Instant>,
}

impl SwipeBackState {
    /// Distance (logical px) past which releasing commits back navigation.
    pub const COMMIT_DISTANCE: f32 = 88.0;
    /// Rightward release velocity (logical px/s) that commits back navigation
    /// even on a short flick.
    pub const COMMIT_VELOCITY: f32 = 360.0;

    pub fn is_animating(&self) -> bool {
        !self.active && (self.offset_x.abs() > 0.25 || self.vel_x.abs() > 12.0)
    }

    /// Record a horizontal touchpad scroll sample (`delta_x`) for `target`.
    pub fn sample(&mut self, target: NodeKey, delta_x: f32, now: Instant) -> bool {
        let rightward = -delta_x;
        if !self.active && rightward <= 0.0 {
            return false;
        }
        let dt = self
            .last_input_at
            .map(|p| now.saturating_duration_since(p).as_secs_f32())
            .unwrap_or(0.016)
            .clamp(0.004, 0.08);
        self.target = Some(target);
        self.active = true;
        self.last_input_at = Some(now);
        self.last_step_at = Some(now);
        let next = (self.offset_x + rightward).clamp(0.0, 240.0);
        let inst_vel = (rightward / dt).clamp(-3000.0, 3000.0);
        self.vel_x = self.vel_x * 0.45 + inst_vel * 0.55;
        if (next - self.offset_x).abs() > 0.01 {
            self.offset_x = next;
            true
        } else {
            false
        }
    }

    /// Complete a horizontal touchpad swipe on `axis_stop`. Returns
    /// `(Some(committed_target), dirty)` when the swipe passed the commit
    /// threshold, or `(None, dirty)` when springing back to `0`.
    pub fn finish(&mut self, now: Instant) -> (Option<NodeKey>, bool) {
        if !self.active {
            return (None, false);
        }
        self.active = false;
        self.last_step_at = Some(now);
        let commit = self.offset_x >= Self::COMMIT_DISTANCE
            || (self.offset_x > 24.0 && self.vel_x >= Self::COMMIT_VELOCITY);
        if commit {
            let target = self.target.take();
            self.offset_x = 0.0;
            self.vel_x = 0.0;
            (target, true)
        } else {
            (None, self.offset_x > 0.0)
        }
    }

    /// Advance spring-back to `0` after a cancelled swipe.
    pub fn step_spring(&mut self, now: Instant, reduce_motion: bool) -> bool {
        if self.active {
            return false;
        }
        if reduce_motion {
            if self.offset_x != 0.0 || self.vel_x != 0.0 || self.target.is_some() {
                self.offset_x = 0.0;
                self.vel_x = 0.0;
                self.target = None;
                return true;
            }
            return false;
        }
        if !self.is_animating() {
            return false;
        }
        let dt = self
            .last_step_at
            .map(|p| now.saturating_duration_since(p).as_secs_f32())
            .unwrap_or(0.016)
            .clamp(0.001, 0.05);
        self.last_step_at = Some(now);
        let acc = -SWIPE_SPRING_K * self.offset_x - SWIPE_SPRING_DAMP * self.vel_x;
        self.vel_x += acc * dt;
        self.offset_x = (self.offset_x + self.vel_x * dt).max(0.0);
        if self.offset_x < 0.25 && self.vel_x.abs() < 12.0 {
            self.offset_x = 0.0;
            self.vel_x = 0.0;
            self.target = None;
        }
        true
    }
}

/// Persistent per-surface interaction state owned by the engine runtime.
#[derive(Debug, Default)]
pub struct InteractionState {
    pub hovered: Option<NodeKey>,
    /// Keyed elements under the pointer from topmost downward, stopping at any
    /// `input_opaque` barrier. Lets containers (e.g. hover-pausing toasts or
    /// menus) detect pointer presence even over interactive children.
    pub hovered_keys: Vec<NodeKey>,
    pub pressed: Option<NodeKey>,
    pub dragging: Option<NodeKey>,
    /// Active scrollbar thumb drag target, if the user is dragging a scroll
    /// container's scrollbar directly.
    pub scrollbar_dragging: Option<NodeKey>,
    pub scrollbar_grab_offset: f32,
    pub focused: Option<NodeKey>,
    /// Uncommitted input method text, scoped to the field being edited.
    pub preedit: Option<(NodeKey, String)>,
    /// Ancestor key chain down to [`Self::focused`] (for `is_focused_within`).
    pub focused_keys: Vec<NodeKey>,
    /// `true` when the most recent user input was a keyboard event (drives
    /// `:focus-visible` so keyboard navigation paints crisp focus rings while
    /// pointer clicks do not).
    pub last_input_was_keyboard: bool,
    /// Saved focus targets for active focus traps `(trap_key, previous_focus)`
    /// so dismissing a modal/popover restores focus to the trigger element.
    pub focus_restore_stack: Vec<(NodeKey, Option<NodeKey>)>,
    /// The topmost scroll container under the pointer, if any. Unlike
    /// [`Self::hovered`] this also tracks non-interactive children, so it is
    /// always set while the pointer is anywhere over a scroll viewport.
    pub scroll_hovered: Option<NodeKey>,
    pub scroll_offsets: HashMap<NodeKey, f32>,
    /// Horizontal offsets of `scroll_x()` containers.
    pub scroll_offsets_x: HashMap<NodeKey, f32>,
    /// Last painted geometry and edge state for each keyed scroll container.
    pub scroll_metrics: HashMap<NodeKey, ScrollMetrics>,
    /// Per-container kinetic scroll velocity and rubber-band overscroll state.
    pub scroll_physics: HashMap<NodeKey, ScrollPhysics>,
    /// Active 2-finger swipe-back gesture state for `NavigationView`.
    pub swipe_back: SwipeBackState,
    /// Active pointer cursor shape requested by the topmost hovered element.
    pub cursor: CursorShape,
    pub pointer_pos: Option<(f32, f32)>,
    /// Live keyboard Caps Lock latch state (synced from Wayland modifiers and
    /// [`InputEvent::KeyDown`]).
    pub caps_lock: bool,
    /// Modifiers held right now, kept live from the seat (including the state
    /// when the surface took the keyboard).
    pub modifiers: Modifiers,
    /// Button of the press in progress, if any.
    pub pressed_button: Option<PointerButton>,
    /// Multi-click tracking (for double-click word select and triple-click line select).
    pub last_click_pos: Option<(f32, f32)>,
    pub last_click_time: Option<Instant>,
    pub click_count: u8,
    /// Where the drag in progress began (see [`DragEvent::origin`]).
    pub drag_origin: Option<(f32, f32)>,
    /// Elements to bring into view on the next paint (see
    /// [`InteractionState::request_scroll_into_view`]). Cleared once resolved.
    pub scroll_into_view: Vec<(NodeKey, ScrollAlign)>,
}

impl InteractionState {
    pub fn is_hovered(&self, key: NodeKey) -> bool {
        self.hovered == Some(key)
    }

    /// Whether the pointer is anywhere within `key` (including over interactive
    /// descendants), respecting `input_opaque` barriers above it.
    pub fn is_hovered_within(&self, key: NodeKey) -> bool {
        self.hovered_keys.contains(&key)
    }

    /// Whether the pointer is anywhere over the scroll viewport of `key`,
    /// including over interactive children inside it.
    pub fn is_scroll_hovered(&self, key: NodeKey) -> bool {
        self.scroll_hovered == Some(key)
    }

    pub fn is_pressed(&self, key: NodeKey) -> bool {
        self.pressed == Some(key)
    }

    pub fn is_dragging(&self, key: NodeKey) -> bool {
        self.dragging == Some(key)
    }

    pub fn is_scrollbar_dragging(&self, key: NodeKey) -> bool {
        self.scrollbar_dragging == Some(key)
    }

    pub fn is_focused(&self, key: NodeKey) -> bool {
        self.focused == Some(key)
    }

    /// Whether `key` or any of its descendants currently holds keyboard focus.
    pub fn is_focused_within(&self, key: NodeKey) -> bool {
        self.focused == Some(key) || self.focused_keys.contains(&key)
    }

    /// Whether `key` is focused AND the user is navigating via keyboard
    /// (`:focus-visible`).
    pub fn is_focus_visible(&self, key: NodeKey) -> bool {
        self.focused == Some(key) && self.last_input_was_keyboard
    }

    pub fn caps_lock(&self) -> bool {
        self.caps_lock
    }

    pub fn scroll_offset(&self, key: NodeKey) -> f32 {
        self.scroll_offsets.get(&key).copied().unwrap_or(0.0)
    }

    pub fn set_scroll_offset(&mut self, key: NodeKey, offset: f32) {
        let clamped = offset.max(0.0);
        self.scroll_offsets.insert(key, clamped);
        if let Some(m) = self.scroll_metrics.get_mut(&key) {
            m.offset_y = clamped;
        }
    }

    pub fn scroll_offset_x(&self, key: NodeKey) -> f32 {
        self.scroll_offsets_x.get(&key).copied().unwrap_or(0.0)
    }

    pub fn set_scroll_offset_x(&mut self, key: NodeKey, offset: f32) {
        let clamped = offset.max(0.0);
        self.scroll_offsets_x.insert(key, clamped);
        if let Some(m) = self.scroll_metrics.get_mut(&key) {
            m.offset_x = clamped;
        }
    }

    /// Live scroll metrics for `key` from the most recent paint pass.
    pub fn scroll_metrics(&self, key: NodeKey) -> ScrollMetrics {
        self.scroll_metrics.get(&key).copied().unwrap_or_default()
    }

    /// Whether scroll container `key` is at the top edge (`offset_y <= 0.5`).
    pub fn is_scrolled_top(&self, key: NodeKey) -> bool {
        self.scroll_metrics(key).is_scrolled_top()
    }

    /// Whether scroll container `key` is at the bottom edge.
    pub fn is_scrolled_bottom(&self, key: NodeKey) -> bool {
        self.scroll_metrics(key).is_scrolled_bottom()
    }

    /// Current vertical rubber-band overscroll displacement for `key` (logical px).
    pub fn overscroll_y(&self, key: NodeKey) -> f32 {
        self.scroll_physics
            .get(&key)
            .map_or(0.0, |p| p.y.overscroll)
    }

    /// Current horizontal rubber-band overscroll displacement for `key` (logical px).
    pub fn overscroll_x(&self, key: NodeKey) -> f32 {
        self.scroll_physics
            .get(&key)
            .map_or(0.0, |p| p.x.overscroll)
    }

    /// Live rightward pixel offset of an active 2-finger swipe-back gesture
    /// owned by `key` (`0.0` if another view owns the gesture).
    pub fn swipe_back_offset_for(&self, key: NodeKey) -> f32 {
        if self.swipe_back.target == Some(key) {
            self.swipe_back.offset_x.max(0.0)
        } else {
            0.0
        }
    }

    /// Live rightward pixel offset of any active 2-finger swipe-back gesture (`>= 0.0`).
    pub fn swipe_back_offset(&self) -> f32 {
        self.swipe_back.offset_x.max(0.0)
    }

    /// Whether any kinetic scroll, overscroll snap-back, or swipe-back spring
    /// requires vsync frames. Returns `false` at rest (0fps idle budget).
    pub fn is_scroll_animating(&self) -> bool {
        self.swipe_back.is_animating()
            || self
                .scroll_physics
                .values()
                .any(ScrollPhysics::is_animating)
    }

    /// Apply a continuous touchpad scroll `delta: (dx, dy)` to container `key`
    /// with bounds `max: (max_x, max_y)` and axis flags `axes: (scrollable_x, scrollable_y)`,
    /// applying rubber-band resistance at boundaries and velocity tracking for
    /// kinetic glide on release.
    pub fn apply_touchpad_scroll(
        &mut self,
        key: NodeKey,
        delta: (f32, f32),
        max: (f32, f32),
        axes: (bool, bool),
        now: Instant,
    ) -> bool {
        let (dx, dy) = delta;
        let (max_x, max_y) = max;
        let (scrollable_x, scrollable_y) = axes;
        let can_y = scrollable_y && max_y > 0.5 && dy.abs() > 0.001;
        let can_x = scrollable_x && max_x > 0.5 && dx.abs() > 0.001;
        if !can_y && !can_x {
            return false;
        }

        let cur_y = self.scroll_offsets.get(&key).copied().unwrap_or(0.0);
        let cur_x = self.scroll_offsets_x.get(&key).copied().unwrap_or(0.0);
        let phys = self.scroll_physics.entry(key).or_default();
        let dt = phys
            .last_input_at
            .map(|prev| now.saturating_duration_since(prev).as_secs_f32())
            .unwrap_or(0.016)
            .clamp(0.004, 0.08);
        phys.last_input_at = Some(now);
        phys.last_step_at = Some(now);

        let mut changed = false;
        let mut next_y = None;
        let mut next_x = None;

        if can_y {
            let (ny, c) = phys.y.apply_touchpad(cur_y, dy, max_y, dt);
            next_y = Some(ny);
            changed |= c;
        }
        if can_x {
            let (nx, c) = phys.x.apply_touchpad(cur_x, dx, max_x, dt);
            next_x = Some(nx);
            changed |= c;
        }

        if let Some(ny) = next_y {
            self.set_scroll_offset(key, ny);
        }
        if let Some(nx) = next_x {
            self.set_scroll_offset_x(key, nx);
        }
        changed
    }

    /// Release finger-scroll contact (on Wayland `wl_pointer::axis_stop`),
    /// allowing kinetic glide and rubber-band snap-back to run to rest.
    pub fn stop_touchpad_scroll(&mut self, horizontal: bool, vertical: bool, now: Instant) -> bool {
        let mut animating = false;
        for phys in self.scroll_physics.values_mut() {
            let stale = phys
                .last_input_at
                .is_some_and(|t| now.saturating_duration_since(t).as_millis() > 60);
            if vertical && phys.y.finger_active {
                phys.y.finger_active = false;
                if stale {
                    phys.y.vel = 0.0;
                }
                phys.last_step_at = Some(now);
            }
            if horizontal && phys.x.finger_active {
                phys.x.finger_active = false;
                if stale {
                    phys.x.vel = 0.0;
                }
                phys.last_step_at = Some(now);
            }
            animating |= phys.is_animating();
        }
        animating
    }

    /// Advance kinetic scroll momentum, rubber-band overscroll springs, and
    /// cancelled swipe-back spring-back by one frame. Returns `true` if any
    /// scroll offset, overscroll, or swipe offset changed.
    pub fn step_scroll_physics(&mut self, now: Instant, reduce_motion: bool) -> bool {
        let mut changed = self.swipe_back.step_spring(now, reduce_motion);

        if reduce_motion {
            for phys in self.scroll_physics.values_mut() {
                if phys.y.vel != 0.0
                    || phys.x.vel != 0.0
                    || phys.y.overscroll != 0.0
                    || phys.x.overscroll != 0.0
                {
                    phys.y.vel = 0.0;
                    phys.x.vel = 0.0;
                    phys.y.overscroll = 0.0;
                    phys.x.overscroll = 0.0;
                    changed = true;
                }
            }
            return changed;
        }

        let keys: Vec<NodeKey> = self.scroll_physics.keys().copied().collect();
        for key in keys {
            let metrics = self.scroll_metrics.get(&key).copied().unwrap_or_default();
            let cur_y = self.scroll_offsets.get(&key).copied().unwrap_or(0.0);
            let cur_x = self.scroll_offsets_x.get(&key).copied().unwrap_or(0.0);
            let Some(phys) = self.scroll_physics.get_mut(&key) else {
                continue;
            };
            if !phys.is_animating() {
                continue;
            }
            let dt = phys
                .last_step_at
                .map(|p| now.saturating_duration_since(p).as_secs_f32())
                .unwrap_or(0.016)
                .clamp(0.001, 0.05);
            phys.last_step_at = Some(now);

            let (next_y, cy) = phys.y.step(cur_y, metrics.max_scroll_y, dt);
            let (next_x, cx) = phys.x.step(cur_x, metrics.max_scroll_x, dt);
            changed |= cy || cx;

            if let Some(y) = next_y {
                self.set_scroll_offset(key, y);
            }
            if let Some(x) = next_x {
                self.set_scroll_offset_x(key, x);
            }
        }

        // Prune settled physics entries for unmounted containers.
        self.scroll_physics.retain(|k, p| {
            p.is_animating()
                || p.y.finger_active
                || p.x.finger_active
                || self.scroll_metrics.contains_key(k)
        });

        changed
    }

    /// Current pointer cursor shape resolved from hovered elements.
    pub fn cursor(&self) -> CursorShape {
        self.cursor
    }

    /// Ask the next paint to scroll every scroll container enclosing the
    /// element keyed `key` just far enough that it is fully visible (nearest
    /// edge; no motion when it already is). Requests for keys not in the next
    /// frame are dropped.
    pub fn request_scroll_into_view(&mut self, key: NodeKey) {
        self.request_scroll_into_view_aligned(key, ScrollAlign::Nearest);
    }

    /// Like [`Self::request_scroll_into_view`], with a choice of where the
    /// element lands. [`ScrollAlign::Center`] moves even when the element is
    /// already visible. A later request for the same key replaces its alignment.
    pub fn request_scroll_into_view_aligned(&mut self, key: NodeKey, align: ScrollAlign) {
        if let Some(entry) = self.scroll_into_view.iter_mut().find(|(k, _)| *k == key) {
            entry.1 = align;
        } else {
            self.scroll_into_view.push((key, align));
        }
    }

    /// Modifiers held right now.
    pub fn modifiers(&self) -> Modifiers {
        self.modifiers
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn kinetic_scroll_glides_rubber_bands_and_collapses_under_reduce_motion() {
        let mut interaction = InteractionState::default();
        let key = NodeKey::named("list");
        interaction.scroll_metrics.insert(
            key,
            ScrollMetrics {
                offset_y: 0.0,
                max_scroll_y: 500.0,
                viewport_h: 300.0,
                content_h: 800.0,
                ..ScrollMetrics::default()
            },
        );
        let t0 = Instant::now();
        // Fast downward flick on touchpad.
        interaction.apply_touchpad_scroll(key, (0.0, 24.0), (0.0, 500.0), (false, true), t0);
        interaction.apply_touchpad_scroll(
            key,
            (0.0, 24.0),
            (0.0, 500.0),
            (false, true),
            t0 + Duration::from_millis(16),
        );
        assert!(interaction.stop_touchpad_scroll(false, true, t0 + Duration::from_millis(20)));
        assert!(interaction.is_scroll_animating());

        let before_glide = interaction.scroll_offset(key);
        let mut t = t0 + Duration::from_millis(36);
        for _ in 0..10 {
            interaction.step_scroll_physics(t, false);
            t += Duration::from_millis(16);
        }
        assert!(interaction.scroll_offset(key) > before_glide);

        // Pulling past top edge produces negative rubber-band overscroll.
        interaction.set_scroll_offset(key, 0.0);
        interaction.apply_touchpad_scroll(key, (0.0, -40.0), (0.0, 500.0), (false, true), t);
        assert!(interaction.overscroll_y(key) < 0.0);

        // Under reduce_motion, velocity and overscroll collapse immediately to 0.
        assert!(interaction.step_scroll_physics(t + Duration::from_millis(16), true));
        assert_eq!(interaction.overscroll_y(key), 0.0);
        assert!(!interaction.is_scroll_animating());
    }

    #[test]
    fn stretch_release_settles_at_the_edge_without_a_reverse_fling() {
        for dt in [0.05, 1.0 / 60.0, 1.0 / 144.0] {
            let mut axis = AxisPhysics {
                overscroll: -35.0,
                vel: 1100.0,
                finger_active: false,
            };
            for _ in 0..160 {
                let (offset, _) = axis.step(0.0, 500.0, dt);
                assert_eq!(offset, None);
                assert!(axis.overscroll <= 0.0);
            }
            assert!(!axis.is_animating());
            assert_eq!(axis.overscroll, 0.0);
        }
    }

    #[test]
    fn non_overflowing_container_never_rubber_bands() {
        let mut interaction = InteractionState::default();
        let key = NodeKey::named("short-list");
        let t0 = Instant::now();

        // Content fits inside the viewport (max_scroll_y == 0): touchpad scroll
        // must be a no-op and never produce rubber-band overscroll.
        assert!(!interaction.apply_touchpad_scroll(
            key,
            (0.0, 40.0),
            (0.0, 0.0),
            (false, true),
            t0
        ));
        assert!(!interaction.apply_touchpad_scroll(
            key,
            (0.0, -40.0),
            (0.0, 0.0),
            (false, true),
            t0 + Duration::from_millis(16),
        ));
        assert_eq!(interaction.scroll_offset(key), 0.0);
        assert_eq!(interaction.overscroll_y(key), 0.0);
        assert!(!interaction.is_scroll_animating());
    }
}
