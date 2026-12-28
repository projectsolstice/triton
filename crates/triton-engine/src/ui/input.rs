//! What pointer and keyboard input reaches a view as.

use crate::style::Rect;

/// Interactive event payload produced by pointer and keyboard interaction.
#[derive(Debug, Clone, PartialEq)]
pub enum InputEvent {
    PointerMove {
        x: f32,
        y: f32,
    },
    PointerLeave,
    PointerDown {
        x: f32,
        y: f32,
        button: u32,
    },
    PointerUp {
        x: f32,
        y: f32,
        button: u32,
    },
    /// Vertical wheel or touchpad scroll (positive = content moves up).
    Scroll {
        x: f32,
        y: f32,
        delta_y: f32,
    },
    /// Horizontal wheel or touchpad scroll (positive = content moves left).
    ScrollX {
        x: f32,
        y: f32,
        delta_x: f32,
    },
    /// High-resolution continuous touchpad scroll (`wl_pointer::AxisSource::Finger`
    /// or `Continuous`) driving kinetic momentum, rubber-band overscroll, and
    /// 1:1 2-finger swipe-back gestures (Phase 5 · #119).
    TouchpadScroll {
        x: f32,
        y: f32,
        delta_x: f32,
        delta_y: f32,
    },
    /// Wayland `wl_pointer::axis_stop`: fingers lifted from the touchpad,
    /// releasing kinetic scroll momentum, overscroll snap-back, or swipe-back
    /// commit/cancel (Phase 5 · #119).
    ScrollStop {
        x: f32,
        y: f32,
        horizontal: bool,
        vertical: bool,
    },
    /// A key was pressed or repeats. `modifiers` is what is held with it,
    /// Super and Caps Lock included.
    KeyDown {
        key: Key,
        utf8: Option<String>,
        modifiers: Modifiers,
    },
    /// A key was let go. Delivered like [`Self::KeyDown`]: to the focused
    /// handler, then [`Element::on_surface_key`], then any `on_key`.
    /// Modifier keys arrive as [`Key::Alt`], [`Key::Ctrl`], [`Key::Shift`]
    /// and [`Key::Super`]; `modifiers` is the state *after* the release.
    KeyUp {
        key: Key,
        modifiers: Modifiers,
    },
    /// UTF-8 text pasted from the Wayland clipboard (`wl_data_device` selection)
    /// or [`crate::HeadlessSession::paste`]. Delivered to the focused element.
    Paste(String),
}

/// Low-level Wayland input events delivered to [`crate::ShellApp::on_raw_input`]
/// and [`crate::DesktopApp::on_raw_input`] for VM viewports, games, and remote
/// desktop surfaces that need hardware scancodes, unaccelerated relative mouse
/// motion, pointer lock state, or `axis_value120` smooth scrolling.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RawInputEvent {
    /// Hardware Linux evdev key press (`raw_code` is the evdev keycode, e.g.
    /// `KEY_A = 30`, `KEY_LEFTCTRL = 29`, `KEY_RIGHTCTRL = 97`).
    KeyPress { raw_code: u32, repeat: bool },
    /// Hardware Linux evdev key release.
    KeyRelease { raw_code: u32 },
    /// Absolute logical pointer position on a grabbed surface (emitted while
    /// [`crate::AppCommand::SetInputGrab`] is active with `lock_pointer: false`).
    PointerMotion { x: f32, y: f32 },
    /// Raw pointer button press/release on a grabbed surface (consumed before
    /// host UI widgets when the pointer is locked).
    PointerButton {
        x: f32,
        y: f32,
        button: u32,
        pressed: bool,
    },
    /// Relative pointer motion from `zwp_relative_pointer_v1` (typically while
    /// the pointer is locked via [`crate::AppCommand::SetInputGrab`]).
    RelativeMotion {
        dx: f64,
        dy: f64,
        dx_unaccel: f64,
        dy_unaccel: f64,
    },
    /// High-resolution pointer scroll (`wl_pointer::axis_value120`, where 120
    /// equals one logical wheel detent; positive vertical = scroll down).
    AxisValue120 {
        x: f32,
        y: f32,
        horizontal_120: i32,
        vertical_120: i32,
    },
    /// Compositor granted or revoked the `zwp_locked_pointer_v1` constraint.
    PointerLockChanged { locked: bool },
    /// Active input grab was revoked due to keyboard focus loss, capability
    /// removal, or surface teardown; apps should synthesize key/button releases.
    InputGrabLost,
}

/// Keyboard modifiers held at a moment (see [`InteractionState::modifiers`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    /// The Super / Logo / Windows key.
    pub logo: bool,
    pub caps_lock: bool,
}

/// A key pressed with its modifiers, named as keyboard shortcuts are written
/// (see [`crate::AppCommand::RecordShortcut`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chord {
    /// The xkb name of the key's unshifted symbol: `a`, `1`, `comma`,
    /// `Return`, `F5`, `XF86AudioMute`.
    pub key: String,
    pub modifiers: Modifiers,
}

/// Which pointer button a click came from (see [`Element::on_secondary_click`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PointerButton {
    /// `BTN_LEFT` (272).
    Primary,
    /// `BTN_RIGHT` (273).
    Secondary,
    /// `BTN_MIDDLE` (274).
    Middle,
    /// `BTN_SIDE` (275) — mouse back button.
    Back,
    /// `BTN_EXTRA` (276) — mouse forward button.
    Forward,
    /// Any other evdev button code.
    Other(u32),
}

impl PointerButton {
    /// Linux evdev code of `BTN_LEFT`.
    pub const BTN_LEFT: u32 = 272;
    /// Linux evdev code of `BTN_RIGHT`.
    pub const BTN_RIGHT: u32 = 273;
    /// Linux evdev code of `BTN_MIDDLE`.
    pub const BTN_MIDDLE: u32 = 274;
    /// Linux evdev code of `BTN_SIDE` (browser/navigation back).
    pub const BTN_SIDE: u32 = 275;
    /// Linux evdev code of `BTN_EXTRA` (browser/navigation forward).
    pub const BTN_EXTRA: u32 = 276;

    /// Classify an evdev button code.
    pub fn from_code(code: u32) -> Self {
        match code {
            Self::BTN_LEFT => Self::Primary,
            Self::BTN_RIGHT => Self::Secondary,
            Self::BTN_MIDDLE => Self::Middle,
            Self::BTN_SIDE => Self::Back,
            Self::BTN_EXTRA => Self::Forward,
            other => Self::Other(other),
        }
    }

    /// The evdev code of this button.
    pub fn code(self) -> u32 {
        match self {
            Self::Primary => Self::BTN_LEFT,
            Self::Secondary => Self::BTN_RIGHT,
            Self::Middle => Self::BTN_MIDDLE,
            Self::Back => Self::BTN_SIDE,
            Self::Forward => Self::BTN_EXTRA,
            Self::Other(c) => c,
        }
    }
}

/// Phase of a drag reported to [`Element::on_drag_gesture`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragPhase {
    /// The press that began the drag (`pos == origin`).
    Start,
    /// The pointer moved while held.
    Move,
    /// The button was released (`pos` is where it was let go).
    End,
    /// The pointer left the surface while held (the compositor took it, so
    /// the release will go elsewhere): the drag is over without a release
    /// and no click follows. `pos` is the last place it was seen.
    Cancel,
}

/// One step of a drag gesture (see [`Element::on_drag_gesture`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DragEvent {
    pub phase: DragPhase,
    /// Where the press began, in logical surface px.
    pub origin: (f32, f32),
    /// Current pointer position, in logical surface px.
    pub pos: (f32, f32),
    /// The dragged element's placed rect.
    pub rect: Rect,
}

impl DragEvent {
    /// `pos - origin`.
    pub fn delta(&self) -> (f32, f32) {
        (self.pos.0 - self.origin.0, self.pos.1 - self.origin.1)
    }
}

/// A wheel or touchpad step delivered to [`Element::on_scroll`], in logical px.
/// Positive `dy` scrolls content up (wheel down); positive `dx` scrolls left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollDelta {
    pub dx: f32,
    pub dy: f32,
}

/// Normalized keyboard keys exposed to safe UI code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    Escape,
    Enter,
    Tab,
    BackSpace,
    Delete,
    /// Input method edit in UTF-8 bytes on either side of the selection.
    DeleteSurrounding {
        before: u32,
        after: u32,
    },
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Space,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    /// Either Shift key.
    Shift,
    /// Either Control key.
    Ctrl,
    /// Either Alt key (`AltGr`, `ISO_Level3_Shift`, is not mapped here).
    Alt,
    /// Either Super / Logo key.
    Super,
    Char(char),
    Other,
}
