//! Feedback, overlays & boolean controls (Phase 2 · #108):
//! - [`Tooltip`] / [`with_tooltip`]: engine-anchored `Material::Glass` pill with
//!   delayed first hover, `0ms` instant handoff across adjacent controls, and
//!   optional `Google Sans Flex` shortcut badge.
//! - [`Checkbox`] / [`checkbox`] & [`CheckRow`] / [`check_row`]: multi-select
//!   and deferred-save boolean control with M3E check animation.
//! - [`StatusPage`] / [`status_page`]: standardized empty / welcome / error page.
//! - [`ToastQueue`] / [`Toast`] / [`with_toast_overlay`]: managed non-blocking
//!   `Material::Glass` toast queue with hover-pause, auto-dismiss, and inline action.
//! - [`AlertDialog`] / [`with_alert_dialog`] / [`with_dialog`]: managed
//!   `Material::Thick` modals over the engine portal with focus trap, `Esc`
//!   dismissal, and enforced accent restraint.

mod checkbox;
mod dialog;
mod status_page;
mod toast_overlay;
mod tooltip;

pub use checkbox::{CheckRow, CheckState, Checkbox, check_row, checkbox};
pub use dialog::{AlertAction, AlertDialog, with_alert_dialog, with_dialog};
pub use status_page::{StatusPage, StatusTone, status_page};
pub use toast_overlay::{
    TOAST_DEFAULT_TIMEOUT, Toast, ToastQueue, is_toast_hovered, with_toast_overlay,
};
pub use tooltip::{TOOLTIP_HANDOFF_WINDOW, TOOLTIP_OPEN_DELAY, Tooltip, with_tooltip};
