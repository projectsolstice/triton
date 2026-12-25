//! Per-surface metrics of the shell, in logical px unless the name says
//! otherwise (`_MS` milliseconds, `_ALPHA`/ratios unitless).
//!
//! Re-exports the kit's control metrics (`triton_kit::metric`), so a surface
//! reads `crate::metric::bar` and `crate::metric::lock` from one place.

pub use triton_kit::metric::*;

pub mod agenda {
    pub const DAY_GAP: f32 = 14.0;
    pub const DOT: f32 = 4.0;
    pub const DOT_GAP: f32 = 2.0;
    pub const DOT_INSET: f32 = 3.0;
    pub const DOTS: f32 = 3.0;
    pub const GAP: f32 = 10.0;
    pub const HEADING_GAP: f32 = 6.0;
    pub const HEADING_PAD: f32 = 2.0;
    pub const MARK_H: f32 = 28.0;
    pub const MARK_W: f32 = 4.0;
    pub const PAD_X: f32 = 12.0;
    pub const PAD_Y: f32 = 6.0;
    pub const PLUS: f32 = 5.0;
    pub const PLUS_LINE: f32 = 1.5;
    pub const ROW: f32 = 44.0;
    pub const TIME: f32 = 60.0;
}

pub mod centre {
    pub const CELL: f32 = 45.0;
    pub const DAY: f32 = 32.0;
    pub const FADE_MS: f32 = 150.0;
    pub const GAP: f32 = 20.0;
    pub const HEIGHT: f32 = 404.0;
    pub const LEFT: f32 = 304.0;
    pub const MUSIC_HEIGHT: f32 = 272.0;
    pub const MUSIC_LEFT: f32 = 240.0;
    pub const MUSIC_WIDTH: f32 = 600.0;
    pub const PAD: f32 = 16.0;
    pub const PICKED_RADIUS: f32 = 10.0;
    pub const PLAYERS_HEIGHT: f32 = 348.0;
    pub const SPACE: f32 = 10.0;
    pub const WEATHER_WIDTH: f32 = 800.0;
    pub const WEEK_PAD: f32 = 4.0;
    pub const WIDTH: f32 = 720.0;
}

pub mod cheatsheet {
    pub const CAP_GAP: f32 = 4.0;
    pub const COLUMNS_GAP: f32 = 12.0;
    pub const GAP: f32 = 10.0;
    pub const HEIGHT: f32 = 620.0;
    pub const PAD: f32 = 14.0;
    pub const ROW: f32 = 36.0;
    pub const ROW_PAD: f32 = 10.0;
    pub const SECTION_GAP: f32 = 20.0;
    pub const SIDEBAR: f32 = 248.0;
    pub const TAB: f32 = 36.0;
    pub const TAB_PAD: f32 = 14.0;
    pub const WIDTH: f32 = 1000.0;
}

pub mod clipboard {
    pub const CHIP_GAP: f32 = 6.0;
    pub const CHIPS: f32 = 28.0;
    pub const GAP: f32 = 10.0;
    pub const HEIGHT: f32 = 479.0;
    pub const IMAGE_HEIGHT: f32 = 320.0;
    pub const LIST: f32 = 330.0;
    pub const PAD: f32 = 14.0;
    pub const RING: f32 = 30.0;
    pub const RING_STROKE: f32 = 3.0;
    pub const STAGE_RADIUS: f32 = 20.0;
    pub const SWATCH: f32 = 88.0;
    pub const WIDTH: f32 = 760.0;
}

pub mod enter {
    pub const RISE: f32 = 16.0;
    pub const SCALE: f32 = 0.96;
}

pub mod greeter {
    pub const CHOICE_PAD: f32 = 10.0;
    pub const GAP: f32 = 8.0;
    pub const MENU: f32 = 220.0;
    pub const WHO: f32 = 40.0;
    pub const WHO_GAP: f32 = 8.0;
}

pub mod launcher {
    pub const ACTIONS_GAP: f32 = 8.0;
    pub const BODY: f32 = 360.0;
    pub const GAP: f32 = 10.0;
    pub const HEADER: f32 = 56.0;
    pub const PAD: f32 = 14.0;
    pub const TOP: f32 = 0.14;
    pub const TOP_DISC: f32 = 72.0;
    pub const TOP_HIT: f32 = 248.0;
    pub const WIDTH: f32 = 720.0;
    pub const WIDTH_NARROW: f32 = 520.0;
}

pub mod lock {
    pub const COUNT: f32 = 18.0;
    pub const COUNT_PAD: f32 = 5.0;
    pub const DATE_TOP: f32 = 44.0;
    pub const DIGIT: f32 = 230.0;
    pub const DIGIT_COLUMN: f32 = 89.7;
    pub const DIGIT_CUT: f32 = 5.75;
    pub const DIGIT_ROW: f32 = 161.0;
    pub const DIM: f32 = 0.18;
    pub const EDGE: f32 = 24.0;
    pub const FACE: f32 = 44.0;
    pub const FACE_GAP: f32 = 12.0;
    pub const FACE_HEIGHT: f32 = 352.0;
    pub const FACE_WIDTH: f32 = 288.0;
    pub const LINE: f32 = 6.0;
    pub const LINE_HEIGHT: f32 = 20.0;
    pub const LINE_WIDTH: f32 = 480.0;
    pub const MENU: f32 = 200.0;
    pub const MENU_GAP: f32 = 8.0;
    pub const NOTE_GAP: f32 = 6.0;
    pub const NOTE_MAX: f32 = 160.0;
    pub const NOTES: f32 = 38.0;
    pub const NOTES_GAP: f32 = 16.0;
    pub const NOTES_HEIGHT: f32 = 32.0;
    pub const NOTES_PAD: f32 = 12.0;
    pub const PILL: f32 = 320.0;
    pub const PILL_HEIGHT: f32 = 44.0;
    pub const POWER: f32 = 44.0;
    pub const POWER_OPEN: f32 = 14.0;
    pub const SIDE: f32 = 48.0;
    pub const STATUS_BUTTON: f32 = 28.0;
    pub const STATUS_GAP: f32 = 14.0;
    pub const STATUS_HEIGHT: f32 = 32.0;
    pub const STATUS_ITEM_GAP: f32 = 6.0;
    pub const STATUS_TITLE: f32 = 260.0;
    pub const STATUS_TOP: f32 = 20.0;
}

pub mod media {
    pub const ARTIST_MAX: f32 = 90.0;
    pub const BAR_ART: f32 = 28.0;
    pub const BAR_GAP: f32 = 8.0;
    pub const GAP: f32 = 10.0;
    pub const LIST_MAX: f32 = 120.0;
    pub const METER: f32 = 14.0;
    pub const PAD: f32 = 14.0;
    pub const PAUSED: f32 = 0.75;
    pub const PLAY: f32 = 56.0;
    pub const SIDE: f32 = 36.0;
    pub const TITLE_MAX: f32 = 180.0;
    pub const WIDTH: f32 = 400.0;
}

pub mod notification_center {
    pub const DISC: f32 = 28.0;
    pub const GAP: f32 = 10.0;
    pub const PAD: f32 = 14.0;
    pub const PEEK: f32 = 8.0;
    pub const PEEK_INSET: f32 = 10.0;
    pub const PREVIEW: f32 = 3.0;
    pub const WIDTH: f32 = 380.0;
}

pub mod osd {
    pub const BOTTOM: f32 = 48.0;
    pub const DISC: f32 = 30.0;
    pub const GAP: f32 = 10.0;
    pub const HEIGHT: f32 = 44.0;
    pub const LEVEL: f32 = 140.0;
    pub const PAD_END: f32 = 14.0;
    pub const PAD_START: f32 = 7.0;
    pub const RING_DISC: f32 = 32.0;
    pub const RING_GAP: f32 = 10.0;
    pub const RING_SIDE: f32 = 24.0;
    pub const STROKE: f32 = 4.0;
    pub const TEXT_MAX: f32 = 220.0;
}

pub mod popover {
    pub const TOP: f32 = 50.0;
}

pub mod preview {
    pub const GAP: f32 = 8.0;
    pub const ICON: f32 = 32.0;
    pub const MIN_WIDTH: f32 = 240.0;
    pub const PAD: f32 = 14.0;
    pub const TILE_HEIGHT: f32 = 88.0;
    pub const TILE_RADIUS: f32 = 12.0;
    pub const TILE_WIDTH: f32 = 112.0;
    pub const TILES: f32 = 4.0;
}

pub mod quick_settings {
    pub const WIDTH: f32 = 340.0;
    pub const GAP: f32 = 10.0;
    pub const LIST_MAX: f32 = 320.0;
    pub const PAD: f32 = 14.0;
    pub const TILE_GAP: f32 = 6.0;
    pub const EDIT_TILE_H: f32 = 68.0;
    pub const EDIT_TILE_PAD: f32 = 8.0;
    pub const EDIT_GRID_MAX: f32 = 340.0;
    pub const EDIT_LIBRARY_MAX: f32 = 132.0;
}

pub mod screenshot {
    pub const GAP: f32 = 8.0;
    pub const PAD: f32 = 14.0;
    pub const PROGRESS: f32 = 4.0;
    pub const RADIUS: f32 = 20.0;
    pub const TEXT_INSET: f32 = 4.0;
    pub const THUMB: f32 = 140.0;
    pub const THUMB_RADIUS: f32 = 10.0;
    pub const WIDTH: f32 = 280.0;
}

pub mod settings {
    pub const ARRANGE: f32 = 220.0;
    pub const ARRANGE_PAD: f32 = 24.0;
    pub const ARRANGE_RADIUS: f32 = 10.0;
    pub const CONTENT: f32 = 720.0;
    pub const GAP: f32 = 14.0;
    pub const HEADING_GAP: f32 = 8.0;
    pub const HERO: f32 = 168.0;
    pub const HERO_RADIUS: f32 = 20.0;
    pub const ISLAND: f32 = 48.0;
    pub const NARROW: f32 = 760.0;
    pub const NAV_HEIGHT: f32 = 32.0;
    pub const OPTION_PREVIEW: f32 = 56.0;
    pub const PAD: f32 = 24.0;
    pub const PREVIEW_RADIUS: f32 = 12.0;
    pub const ROW_GAP: f32 = 10.0;
    pub const ROW_HEIGHT: f32 = 44.0;
    pub const ROW_PAD: f32 = 12.0;
    pub const SIDEBAR: f32 = 220.0;
    pub const SNAP: f32 = 25.0;
    pub const STRIP: f32 = 8.0;
    pub const SWATCH: f32 = 36.0;
    pub const TEST_AREA: f32 = 120.0;
}

pub mod stats {
    pub const CHART: f32 = 118.0;
    pub const COLUMN: f32 = 76.0;
    pub const FACTS: f32 = 180.0;
    pub const GAP: f32 = 12.0;
    pub const LEGEND_GAP: f32 = 2.0;
    pub const LINE_GAP: f32 = 6.0;
    pub const PAD: f32 = 16.0;
    pub const SWATCH: f32 = 8.0;
    pub const THREAD_GAP: f32 = 3.0;
    pub const THREADS: f32 = 28.0;
    pub const TILE: f32 = 70.0;
    pub const TILE_CHART: f32 = 24.0;
    pub const TILE_GAP: f32 = 6.0;
    pub const TILE_LABEL_GAP: f32 = 4.0;
    pub const TILE_PAD: f32 = 10.0;
    pub const TILE_TOP: f32 = 8.0;
    pub const WIDTH: f32 = 600.0;
}

pub mod switcher {
    pub const CARD: f32 = 224.0;
    pub const CARD_FOOT: f32 = 10.0;
    pub const CARD_GAP: f32 = 8.0;
    pub const CARD_PAD: f32 = 8.0;
    pub const CARD_RADIUS: f32 = 20.0;
    pub const FADE: f32 = 48.0;
    pub const ICON: f32 = 56.0;
    pub const MAX_WIDTH: f32 = 1176.0;
    pub const PAD: f32 = 12.0;
    pub const RADIUS: f32 = 28.0;
    pub const SIDE: f32 = 8.0;
    pub const THUMB: f32 = 130.0;
    pub const THUMB_RADIUS: f32 = 12.0;
}

pub mod system_monitor {
    pub const BAR: f32 = 6.0;
    pub const CARD_PAD: f32 = 16.0;
    pub const CHART: f32 = 140.0;
    pub const CHART_GAP: f32 = 6.0;
    pub const CPU: f32 = 68.0;
    pub const DISK: f32 = 92.0;
    pub const GAP: f32 = 16.0;
    pub const GPU: f32 = 60.0;
    pub const HEIGHT: f32 = 760.0;
    pub const INDENT: f32 = 16.0;
    pub const LABEL: f32 = 132.0;
    pub const MEMORY: f32 = 84.0;
    pub const MIN_CONTENT: f32 = 240.0;
    pub const MIN_HEIGHT: f32 = 480.0;
    pub const MIN_WIDTH: f32 = 760.0;
    pub const NAV: f32 = 40.0;
    pub const NAV_CHART: f32 = 32.0;
    pub const PAD: f32 = 24.0;
    pub const PID: f32 = 68.0;
    pub const SECTION_GAP: f32 = 28.0;
    pub const SIDEBAR: f32 = 248.0;
    pub const SMALL_GAP: f32 = 8.0;
    pub const THREAD_CELL: f32 = 150.0;
    pub const THREAD_CHART: f32 = 52.0;
    pub const TIGHT_GAP: f32 = 4.0;
    pub const USER: f32 = 96.0;
    pub const WIDTH: f32 = 1080.0;
}

pub mod tray {
    pub const COLUMNS: f32 = 3.0;
    pub const GAP: f32 = 8.0;
    pub const ICON: f32 = 20.0;
    pub const LABEL_GAP: f32 = 4.0;
    pub const LIST_MAX: f32 = 360.0;
    pub const PAD: f32 = 14.0;
    pub const RADIUS: f32 = 16.0;
    pub const TILE: f32 = 44.0;
    pub const WIDTH: f32 = 264.0;
}

pub mod wallpapers {
    pub const BADGE: f32 = 28.0;
    pub const BADGE_INSET: f32 = 6.0;
    pub const CAPTION: f32 = 18.0;
    pub const CAPTION_GAP: f32 = 6.0;
    pub const FADE: f32 = 28.0;
    pub const GAP: f32 = 10.0;
    pub const MARGIN: f32 = 14.0;
    pub const PAD: f32 = 14.0;
    pub const PALETTE: f32 = 300.0;
    pub const SWATCH: f32 = 36.0;
    pub const SWATCH_GAP: f32 = 8.0;
    pub const THUMB_HEIGHT: f32 = 96.0;
    pub const THUMB_RADIUS: f32 = 14.0;
    pub const THUMB_WIDTH: f32 = 160.0;
}

pub mod weather {
    pub const BIG: f32 = 42.0;
    pub const BLOCK_RADIUS: f32 = 16.0;
    pub const CHIP_GAP: f32 = 10.0;
    pub const CHIP_PAD_X: f32 = 12.0;
    pub const CHIP_PAD_Y: f32 = 10.0;
    pub const CHIP_RADIUS: f32 = 12.0;
    pub const DAY_GLYPH: f32 = 24.0;
    pub const DAY_NAME: f32 = 44.0;
    pub const DAY_RAIN: f32 = 34.0;
    pub const DAY_TEMP: f32 = 26.0;
    pub const GAP: f32 = 6.0;
    pub const GLYPH: f32 = 18.0;
    pub const GRID_GAP: f32 = 6.0;
    pub const HEAD_PAD: f32 = 14.0;
    pub const HOURS_PAD: f32 = 10.0;
    pub const RANGE: f32 = 4.0;
    pub const ROW_RADIUS: f32 = 4.0;
    pub const STALE: f32 = 0.5;
    pub const STALE_HOURS: f32 = 3.0;
}

pub mod bar {
    pub use triton_kit::metric::bar::*;
    pub const CHIP_TEXT_MAX: f32 = 120.0;
    pub const CLOCK_GAP: f32 = 8.0;
    pub const CLOCK_PAD: f32 = 10.0;
    pub const CRITICAL_BATTERY: f32 = 5.0;
    pub const DIVIDER: f32 = 16.0;
    pub const DOCKED_END: f32 = 4.0;
    pub const DOCKED_START: f32 = 6.0;
    pub const ISLAND_GAP: f32 = 6.0;
    pub const LOW_BATTERY: f32 = 20.0;
    pub const SIDE: f32 = 8.0;
    pub const TITLE_FADE: f32 = 16.0;
    pub const TITLE_GAP: f32 = 6.0;
    pub const TITLE_MAX: f32 = 200.0;
    pub const TITLE_PAD: f32 = 8.0;
    pub const TOP: f32 = 6.0;
    pub const WORKSPACE: f32 = 24.0;
    pub const WORKSPACE_MIN_W: f32 = 28.0;
    pub const WORKSPACE_ACTIVE: f32 = 36.0;
    pub const WORKSPACE_NAME_MAX: f32 = 140.0;
}

pub mod power {
    pub use triton_kit::metric::power::*;
    pub const DIM_MS: f32 = 200.0;
    pub const HINT_GAP: f32 = 14.0;
    pub const NOTE_HEIGHT: f32 = 36.0;
    pub const NOTE_MAX: f32 = 460.0;
    pub const NOTE_PAD: f32 = 14.0;
    pub const PARTS_MS: f32 = 240.0;
    pub const RING: f32 = 112.0;
    pub const RING_STROKE: f32 = 6.0;
    pub const SCRIM_ALPHA: f32 = 0.6;
    pub const SCRIM_BLUE: f32 = 0.1176;
    pub const SCRIM_GREEN: f32 = 0.0392;
    pub const SCRIM_RED: f32 = 0.0;
    pub const SECTION: f32 = 28.0;
}

pub mod toast {
    pub use triton_kit::metric::toast::*;
    pub const GAP_STACK: f32 = 8.0;
    pub const SLIDE: f32 = 48.0;
}

pub mod hints {
    pub use triton_kit::metric::hints::*;
    pub const BOTTOM: f32 = 48.0;
    pub const OFFSET: f32 = 12.0;
}

pub mod dock {
    /// Bottom gap between the floating Glass dock pill and the screen edge.
    pub const BOTTOM: f32 = 10.0;
    /// Base icon size at rest (1.0× scale).
    pub const ICON: f32 = 44.0;
    /// Base interactive slot size at rest (matches `ICON` for exact concentricity).
    pub const SLOT: f32 = 44.0;
    /// Horizontal gap between adjacent app slots.
    pub const GAP: f32 = 8.0;
    /// Uniform inner padding of the dock Glass pill (icons sit dead-center vertically).
    pub const PAD_X: f32 = 10.0;
    pub const PAD_Y: f32 = 10.0;
    /// Corner radius of individual app icon slots and fallback tiles.
    pub const ICON_RADIUS: f32 = 12.0;
    /// Circular corner radius of the floating Glass dock pill, derived
    /// concentrically from `ICON_RADIUS` and `PAD_Y`.
    pub const RADIUS: f32 = triton_design::shape::concentric(ICON_RADIUS, PAD_Y);
    /// Minimum horizontal margin between the dock pill and screen edges when
    /// fitting long docks onto narrow displays.
    pub const SIDE_MARGIN: f32 = 16.0;
    /// Maximum bell-curve hover magnification scale (macOS-style fisheye).
    pub const MAX_SCALE: f32 = 1.55;
    /// Influence radius of the cosine bell curve, in multiples of slot pitch
    /// (wide enough that immediate and secondary neighbors rise visibly).
    pub const MAG_RADIUS_SLOTS: f32 = 3.0;
    /// Subtle upward lift at peak magnification so hovered and neighboring
    /// icons form a sweeping arch above the Glass pill.
    pub const MAX_LIFT: f32 = 6.0;
    /// Height of the running indicator dot/pill, centered inside the bottom padding lane.
    pub const DOT_H: f32 = 3.5;
    /// Width of the running indicator dot (running, not focused).
    pub const DOT_IDLE_W: f32 = 4.0;
    /// Width of the focused app indicator pill.
    pub const DOT_ACTIVE_W: f32 = 14.0;
    /// Distance from the dock pill's bottom edge to the bottom of the indicator dot.
    pub const DOT_INSET: f32 = 3.0;
    /// Height of the separator between pinned and unpinned running apps.
    pub const DIVIDER_H: f32 = 26.0;
    /// Horizontal padding around the pinned/running separator.
    pub const DIVIDER_PAD: f32 = 4.0;
    /// Tooltip pill height, horizontal padding, gap above icon, and radius.
    pub const TOOLTIP_H: f32 = 26.0;
    pub const TOOLTIP_PAD_X: f32 = 10.0;
    pub const TOOLTIP_GAP: f32 = 10.0;
    pub const TOOLTIP_RADIUS: f32 = 13.0;
    /// Context menu gap above the dock pill.
    pub const MENU_GAP: f32 = 10.0;
    /// Context menu width.
    pub const MENU_WIDTH: f32 = 220.0;
    /// Reveal edge height at the very bottom of the screen (instant reveal delay).
    pub const REVEAL_EDGE: f32 = 2.0;
    /// Dwell zone height at the bottom of the screen.
    pub const REVEAL_ZONE: f32 = 8.0;
    /// Stable logical height of the dock layer surface (room for magnified
    /// icons, tooltip pill, context menu, and drop shadow gutter).
    pub const EXTENT_H: u32 = 340;
    /// Exclusive zone reserved in `DockMode::Pinned` (pill height + bottom gap).
    pub const PINNED_EXCLUSIVE: i32 = 76;
}
