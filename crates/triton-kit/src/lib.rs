//! Core Triton Material 3 Futura widgets built 100% in safe Rust on [`triton_engine::ui`].
//!
//! Organized by component family:
//! - [`surface`]: [`panel`] & [`island`] (materials, top highlight, blur reporting,
//!   [`shadow_gutter`]), [`card`], [`scrim`], [`dialog_card`], [`divider`],
//!   [`list_group`] + [`list_row`], [`scroll_area`].
//! - [`button`]: [`button`], [`icon_button`], [`chip`], [`toggle_tile`],
//!   [`segmented`], and their spec structs.
//! - [`power_menu`]: the power menu's expanding, holdable cells.
//! - [`control`]: [`switch`], [`slider`] (`Animator`-driven).
//! - [`input`]: [`TextInputState`] + [`text_input`], [`search_field`]
//!   (mode-aware Wave disc), and [`password_field`] (masked dots, reveal
//!   toggle, submit disc, Caps Lock chip, failure shake).
//! - [`chrome`]: [`status_pill`], [`overflow_pill`],
//!   [`wave_avatar`], [`badge`], [`keycap`], [`hint_strip`].
//! - [`progress`]: [`wavy_progress`], [`wavy_slider`], [`wavy_ring`], [`level_meter`].
//! - [`overlay`]: the concentric [`menu`].
//! - [`table`]: dense [`table_header`] + [`table_row`].
//! - [`toast`]: the notification [`toast_card`].
//!
//! Depends only on `triton-design` and `triton-engine`: no D-Bus, tokio, or IPC.

#![forbid(unsafe_code)]

mod about;
mod app_window;
mod button;
mod card_grid;
mod chart;
mod chrome;
mod console;
mod control;
mod feedback;
mod input;
pub mod metric;
mod navigation;
mod overlay;
mod picker;
mod power_menu;
mod preferences;
mod progress;
mod surface;
mod table;
mod theme;
mod toast;
mod toolbar;
pub mod verify;

/// Expressive Shell-only chrome widgets separated from the core desktop toolkit
/// (see `docs/hig/layers.md`).
pub mod shell {
    pub use crate::button::{ToggleTile, toggle_tile};
    pub use crate::chrome::{
        CapPart, KeyHint, PillStatus, StatusPill, hint_strip, overflow_pill, status_pill,
    };
    pub use crate::input::{SearchField, SearchHeader, search_field, search_header};
    pub use crate::picker::{PickerRow, picker_disc, picker_row};
    pub use crate::power_menu::{PowerCellTone, PowerItem, power_menu};
    pub use crate::surface::{island, panel, shadow_gutter};
    pub use crate::toast::{ToastCard, ToastIdentity, ToastVariant, toast_card};
}

pub use about::{AboutCreditSection, AboutDialog, AboutLink, about_dialog, with_about_dialog};
pub use app_window::{
    ApplicationHost, ApplicationWindow, LiveThemeWatcher, MultiWindowHost, TritonApp,
    TritonMultiWindowApp, WindowShortcuts, application_window, run_triton_app,
    run_triton_multi_window,
};
pub use triton_design::shape::Density;

pub use button::{
    Button, ButtonSize, ButtonTone, Chip, ChipKind, IconButton, SegmentedItem, SegmentedStyle,
    ToggleTile, button, chip, icon_button, segmented, segmented_animated, toggle_tile,
};
pub use card_grid::{CardGrid, CollectionCard, card_grid, collection_card};
pub use chart::{area_chart, chart_card};
pub use chrome::{
    Badge, CapPart, KeyHint, PillStatus, ShortcutTriggerControls, StatusPill, TagSize, badge,
    badged, hint_strip, keycap, overflow_pill, shortcut_trigger_controls, status_pill, tag,
    wave_avatar, wave_avatar_image,
};
pub use console::{ConsoleLevel, ConsoleLine, ConsoleView, console_view};
pub use control::{Slider, SliderMode, SliderOptions, SliderSurface, Switch, slider, switch};
pub use feedback::{
    AlertAction, AlertDialog, CheckRow, CheckState, Checkbox, StatusPage, StatusTone,
    TOAST_DEFAULT_TIMEOUT, TOOLTIP_HANDOFF_WINDOW, TOOLTIP_OPEN_DELAY, Toast, ToastQueue, Tooltip,
    check_row, checkbox, is_toast_hovered, status_page, with_alert_dialog, with_dialog,
    with_toast_overlay, with_tooltip,
};
pub use input::{
    CapsHint, PasswordField, PasswordStatus, PasswordStyle, SearchField, SearchHeader,
    SelectableTextState, TextArea, TextInput, TextInputAction, TextInputState, caps_lock_chip,
    password_field, search_field, search_header, selectable_text, text_area, text_input,
};
pub use navigation::{
    NavigationStack, NavigationView, SPLIT_INSPECTOR_WIDTH, SPLIT_SIDEBAR_WIDTH, SplitNavItem,
    SplitSidebarEntry, SplitView, navigation_view, split_nav_item, split_section_header,
    split_view, split_view_show_sidebar,
};
pub use overlay::{
    Menu, MenuEntry, MenuItem, menu, menu_rows, with_context_menu, with_popover_menu,
};
pub use picker::{PickerRow, picker_disc, picker_row};
pub use power_menu::{PowerCellTone, PowerItem, power_menu};
pub use preferences::{
    ActionRow, ComboRow, EntryRow, ExpanderRow, PasswordRow, PreferencesGroup, PreferencesPage,
    SpinRow, SwitchRow, action_row, combo_row, entry_row, expander_row, password_row,
    preferences_group, preferences_page, spin_row, switch_row,
};
pub use progress::{Progress, WavySlider, level_meter, wavy_progress, wavy_ring, wavy_slider};
pub use surface::{
    DialogCard, ListFill, ListRow, Orientation, ReflowStack, ScrollArea, ScrollAreaOptions,
    ScrollExtent, SectionStyle, card, dialog_card, divider, island, list_group, list_row,
    list_row_text, loading_state, panel, row_inks, scrim, scroll_area, section, section_header,
    shadow_gutter,
};
pub use table::{SortDir, TableColumn, TableRow, table_header, table_row};
pub use theme::{MaterialExt, MotionExt, StateLayerExt, Theme};
pub use toast::{ToastCard, ToastIdentity, ToastVariant, toast_card};
pub use toolbar::{
    CLAMP_DEFAULT_WIDTH, Clamp, FullscreenChrome, HeaderBar, ToolbarStyle, ToolbarView, ViewStack,
    ViewStackPage, ViewSwitcher, ViewSwitcherItem, clamp, header_bar, toolbar_view, view_stack,
    view_switcher,
};

use triton_engine::ui::NodeKey;

/// The key a spec's `Default` carries. A widget built with it would share its
/// hover, press, focus and animation channels with every other widget that
/// forgot its key, so building one is a bug, caught in debug builds and tests.
fn unkeyed() -> NodeKey {
    NodeKey::named("triton-kit: unkeyed")
}

fn require_key(key: NodeKey, widget: &str) {
    debug_assert!(key != unkeyed(), "{widget} built without a key");
}
