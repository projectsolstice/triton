//! Gallery showcase pages for `triton-demo`.

pub mod chrome;
pub mod collections;
pub mod controls;
pub mod navigation;
pub mod overlays;
pub mod overview;
pub mod preferences;
pub mod status;

use triton_design::icon::Icon;
use triton_design::material;
use triton_design::shape::{CORNER_SMOOTHING, RADII};
use triton_engine::ui::{Element, col};
use triton_kit::Theme;

/// Shared grounded surface card container used across gallery pages
/// (`surface_container`, continuous `16px` squircle, 1px top specular rim,
/// and subtle variant-aware contact shadow).
pub fn grounded_card<M>(theme: &Theme) -> Element<M> {
    col()
        .w_full()
        .min_w(0.0)
        .rounded(RADII.md)
        .smoothing(CORNER_SMOOTHING)
        .bg(theme.scheme.surface_container)
        .top_highlight(material::surface_rim(theme.variant))
        .shadow(material::card_shadow(theme.variant))
}

/// Every showcase section in the `triton-demo` sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DemoPage {
    #[default]
    Overview,
    Chrome,
    Navigation,
    Preferences,
    Controls,
    Collections,
    Overlays,
    Status,
}

impl DemoPage {
    pub const ALL: [Self; 8] = [
        Self::Overview,
        Self::Chrome,
        Self::Navigation,
        Self::Preferences,
        Self::Controls,
        Self::Collections,
        Self::Overlays,
        Self::Status,
    ];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Overview => "overview",
            Self::Chrome => "chrome",
            Self::Navigation => "navigation",
            Self::Preferences => "preferences",
            Self::Controls => "controls",
            Self::Collections => "collections",
            Self::Overlays => "overlays",
            Self::Status => "status",
        }
    }

    pub fn from_slug(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "overview" | "home" => Some(Self::Overview),
            "chrome" | "toolbar" | "layout" => Some(Self::Chrome),
            "navigation" | "nav" | "split" => Some(Self::Navigation),
            "preferences" | "prefs" | "forms" => Some(Self::Preferences),
            "controls" | "buttons" | "inputs" => Some(Self::Controls),
            "collections" | "cards" | "data" | "tables" => Some(Self::Collections),
            "overlays" | "dialogs" | "toasts" => Some(Self::Overlays),
            "status" | "empty" => Some(Self::Status),
            _ => None,
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Chrome => "Layout & Chrome",
            Self::Navigation => "Navigation",
            Self::Preferences => "Preferences & Forms",
            Self::Controls => "Buttons & Controls",
            Self::Collections => "Collections & Data",
            Self::Overlays => "Overlays & Feedback",
            Self::Status => "Status & Empty",
        }
    }

    pub const fn subtitle(self) -> &'static str {
        match self {
            Self::Overview => "Balanced Futura Desktop · Living Reference",
            Self::Chrome => "ToolbarView, HeaderBar, Clamp & ViewSwitcher",
            Self::Navigation => "NavigationView drill-in stack & SplitView",
            Self::Preferences => "PreferencesGroup & all typed Libadwaita rows",
            Self::Controls => "Buttons, toggles, checkboxes, sliders & waves",
            Self::Collections => "CardGrid, dense tables, virtual_list & console",
            Self::Overlays => "Tooltip handoff, PopoverMenu, ToastOverlay & AlertDialog",
            Self::Status => "StatusPage tones & calm loading indicators",
        }
    }

    pub const fn section(self) -> &'static str {
        match self {
            Self::Overview => "Foundations",
            Self::Chrome | Self::Navigation => "Structure",
            Self::Preferences | Self::Controls | Self::Collections => "Inputs & Data",
            Self::Overlays | Self::Status => "Feedback",
        }
    }

    pub const fn icon(self) -> Icon {
        match self {
            Self::Overview => Icon::Home,
            Self::Chrome => Icon::Toolbar,
            Self::Navigation => Icon::AccountTree,
            Self::Preferences => Icon::Tune,
            Self::Controls => Icon::Shapes,
            Self::Collections => Icon::GridView,
            Self::Overlays => Icon::Notifications,
            Self::Status => Icon::Info,
        }
    }
}
