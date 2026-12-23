//! `triton-demo` — interactive Libadwaita-class widget gallery and living
//! reference specification for `triton-kit` (Balanced Futura Desktop).
//!
//! Built purely on `triton-design`, `triton-engine`, and `triton-kit` with
//! zero shell or D-Bus dependencies so it proves standalone desktop app
//! ergonomics out of the box.

#![forbid(unsafe_code)]

pub mod data;
pub mod pages;
pub mod theme_seeds;

use std::time::Instant;

use data::DataMode;
use pages::DemoPage;
use pages::navigation::NavDemoPage;
use theme_seeds::SeedPreset;
use triton_design::color::{Color, Variant};
use triton_design::icon::Icon;
use triton_design::material;
use triton_design::shape::{Density, RADII, SPACE};
use triton_design::typography::TypeStyle;
use triton_engine::style::{Edges, FontSpec};
use triton_engine::ui::{Element, InputEvent, NodeKey, OverlayPlacement, box_, col, row, text};
use triton_engine::{AppCommand, DesktopWindow, SizeClass, ViewContext, WindowSpec};
use triton_kit::{
    AboutCreditSection, AboutDialog, AboutLink, AlertAction, AlertDialog, ApplicationWindow,
    ButtonSize, ButtonTone, CheckState, HeaderBar, IconButton, NavigationStack, SplitNavItem,
    SplitSidebarEntry, SplitView, TextInputState, Theme, Toast, ToastQueue, ToolbarStyle,
    ToolbarView, Tooltip, TritonApp, application_window, header_bar, icon_button, split_view,
    split_view_show_sidebar, toolbar_view, with_about_dialog, with_tooltip,
};

pub const APP_ID: &str = "org.triton.Demo";
pub const DEFAULT_SIZE: (u32, u32) = (1180, 780);
pub const MIN_SIZE: (u32, u32) = (440, 480);

/// Optional responsive width simulation inside the gallery canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WidthPreview {
    #[default]
    Auto,
    Expanded,
    Medium,
    Compact,
}

impl WidthPreview {
    pub const ALL: [Self; 4] = [Self::Auto, Self::Expanded, Self::Medium, Self::Compact];

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Expanded => "Wide",
            Self::Medium => "Med",
            Self::Compact => "Narrow",
        }
    }

    pub const fn simulated_width(self) -> Option<u32> {
        match self {
            Self::Auto => None,
            Self::Expanded => Some(1180),
            Self::Medium => Some(840),
            Self::Compact => Some(520),
        }
    }
}

/// Sortable columns in the Collections telemetry table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TableCol {
    Name,
    #[default]
    Cpu,
    Memory,
    Pid,
}

/// Active modal dialog kind in the gallery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DemoAlert {
    Standard,
    Destructive,
}

/// Complete state of the interactive `triton-demo` gallery.
pub struct DemoState {
    pub page: DemoPage,
    pub variant: Variant,
    pub seed: SeedPreset,
    pub density: Density,
    pub data_mode: DataMode,
    pub width_preview: WidthPreview,
    pub show_inspector: bool,
    pub show_about: bool,

    // Chrome page state
    pub toolbar_preview_style: ToolbarStyle,
    pub toolbar_preview_scrolled: bool,
    pub chrome_stack_tab: usize,

    // Navigation page state
    pub nav_stack: NavigationStack<NavDemoPage>,

    // Preferences page state
    pub pref_wallpaper_tint: bool,
    pub pref_renderer_idx: usize,
    pub pref_scale_pct: f64,
    pub pref_hostname: TextInputState,
    pub pref_passphrase: TextInputState,
    pub pref_vrr: bool,
    pub pref_frame_log: bool,
    pub pref_notes: String,

    // Controls page state
    pub ctrl_starred: bool,
    pub ctrl_pinned: bool,
    pub ctrl_switch: bool,
    pub ctrl_check: CheckState,
    pub ctrl_chip_tree: bool,
    pub ctrl_chip_all: bool,
    pub ctrl_seg_idx: usize,
    pub ctrl_slider: f32,
    pub ctrl_wavy: f32,

    // Collections page state
    pub selected_card: Option<String>,
    pub table_sort_col: TableCol,
    pub table_sort_desc: bool,
    pub selected_pid: Option<u32>,

    // Overlays & Status page state
    pub popover_open: bool,
    pub toasts: ToastQueue<DemoMsg>,
    pub alert: Option<DemoAlert>,
    pub status_tab: usize,
}

impl Default for DemoState {
    fn default() -> Self {
        Self::new()
    }
}

impl DemoState {
    pub fn new() -> Self {
        Self {
            page: DemoPage::Overview,
            variant: Variant::Dark,
            seed: SeedPreset::CobaltDusk,
            density: Density::Default,
            data_mode: DataMode::Normal,
            width_preview: WidthPreview::Auto,
            show_inspector: false,
            show_about: false,

            toolbar_preview_style: ToolbarStyle::Flat,
            toolbar_preview_scrolled: false,
            chrome_stack_tab: 0,

            nav_stack: NavigationStack::new(NavDemoPage::Root),

            pref_wallpaper_tint: true,
            pref_renderer_idx: 0,
            pref_scale_pct: 125.0,
            pref_hostname: TextInputState::new("mercury-workstation"),
            pref_passphrase: TextInputState::new("solstice-2026"),
            pref_vrr: true,
            pref_frame_log: false,
            pref_notes: "Balanced Futura desktop reference.\nLibadwaita window ergonomics + Material 3 tonal warmth.".to_owned(),

            ctrl_starred: true,
            ctrl_pinned: false,
            ctrl_switch: true,
            ctrl_check: CheckState::Indeterminate,
            ctrl_chip_tree: true,
            ctrl_chip_all: false,
            ctrl_seg_idx: 1,
            ctrl_slider: 0.64,
            ctrl_wavy: 0.48,

            selected_card: Some("mercury-dev".to_owned()),
            table_sort_col: TableCol::Cpu,
            table_sort_desc: true,
            selected_pid: Some(8421),

            popover_open: false,
            toasts: ToastQueue::new(),
            alert: None,
            status_tab: 0,
        }
    }

    /// Resolve the active [`Theme`] from the selected wallpaper seed and variant.
    pub fn active_theme(&self) -> Theme {
        self.seed.theme(self.variant)
    }
}

/// Interactive messages handled by [`DemoApp`].
#[derive(Debug, Clone)]
pub enum DemoMsg {
    Noop,
    SelectPage(DemoPage),
    SetVariant(Variant),
    ToggleVariant,
    SetSeed(SeedPreset),
    SetDensity(Density),
    ToggleDensity,
    SetDataMode(DataMode),
    ToggleDataMode,
    SetWidthPreview(WidthPreview),
    ToggleInspector,
    OpenAbout,
    CloseAbout,

    // Chrome page
    SetToolbarStyle(ToolbarStyle),
    ToggleToolbarScrolled,
    SetChromeTab(usize),

    // Navigation page
    NavPush(NavDemoPage),
    NavPop,
    NavPopToRoot,

    // Preferences page
    TogglePrefWallpaperTint,
    SetPrefRenderer(usize),
    SetPrefScale(f64),
    HostnameEvent(InputEvent),
    PassphraseEvent(InputEvent),
    TogglePrefVrr,
    TogglePrefFrameLog,
    NotesChanged(String),

    // Controls page
    ToggleCtrlStarred,
    ToggleCtrlPinned,
    ToggleCtrlSwitch,
    CycleCtrlCheck,
    ToggleChipTree,
    ToggleChipAll,
    SetCtrlSeg(usize),
    SetCtrlSlider(f32),
    SetCtrlWavy(f32),

    // Collections page
    SelectCard(String),
    SortTable(TableCol),
    SelectPid(u32),

    // Overlays & Status
    TogglePopoverMenu,
    ClosePopoverMenu,
    PopoverAction(String),
    PushToast { message: String, undoable: bool },
    UndoToast,
    DismissToast,
    OpenAlert(DemoAlert),
    CloseAlert,
    ConfirmAlert,
    SetStatusTab(usize),
}

impl DemoMsg {
    pub fn toast(message: impl Into<String>) -> Self {
        Self::PushToast {
            message: message.into(),
            undoable: false,
        }
    }

    pub fn undo_toast(message: impl Into<String>) -> Self {
        Self::PushToast {
            message: message.into(),
            undoable: true,
        }
    }
}

/// Standalone `triton-demo` [`TritonApp`] implementation.
#[derive(Default)]
pub struct DemoApp {
    pub state: DemoState,
}

impl DemoApp {
    pub fn new() -> Self {
        Self {
            state: DemoState::new(),
        }
    }

    pub fn with_state(state: DemoState) -> Self {
        Self { state }
    }

    /// Build the root element using `self.state.active_theme()` (convenient
    /// for headless sessions and snapshot runners).
    pub fn build_view(&self, ctx: &mut ViewContext<'_>) -> Element<DemoMsg> {
        let theme = self.state.active_theme();
        build_demo_window(&self.state, &theme, ctx)
    }

    /// Handle a [`DemoMsg`] directly (useful in headless tests without a host).
    pub fn handle_msg(&mut self, msg: DemoMsg, now: Instant) {
        let st = &mut self.state;
        match msg {
            DemoMsg::Noop => {}
            DemoMsg::SelectPage(page) => {
                st.page = page;
                st.popover_open = false;
            }
            DemoMsg::SetVariant(v) => st.variant = v,
            DemoMsg::ToggleVariant => {
                st.variant = match st.variant {
                    Variant::Dark => Variant::Light,
                    Variant::Light => Variant::Dark,
                };
            }
            DemoMsg::SetSeed(seed) => st.seed = seed,
            DemoMsg::SetDensity(d) => st.density = d,
            DemoMsg::ToggleDensity => {
                st.density = match st.density {
                    Density::Default => Density::Compact,
                    Density::Compact => Density::Default,
                };
            }
            DemoMsg::SetDataMode(mode) => st.data_mode = mode,
            DemoMsg::ToggleDataMode => {
                st.data_mode = match st.data_mode {
                    DataMode::Normal => DataMode::WorstCase,
                    DataMode::WorstCase => DataMode::Normal,
                };
            }
            DemoMsg::SetWidthPreview(wp) => st.width_preview = wp,
            DemoMsg::ToggleInspector => st.show_inspector = !st.show_inspector,
            DemoMsg::OpenAbout => {
                st.popover_open = false;
                st.show_about = true;
            }
            DemoMsg::CloseAbout => st.show_about = false,

            DemoMsg::SetToolbarStyle(style) => st.toolbar_preview_style = style,
            DemoMsg::ToggleToolbarScrolled => {
                st.toolbar_preview_scrolled = !st.toolbar_preview_scrolled;
            }
            DemoMsg::SetChromeTab(idx) => st.chrome_stack_tab = idx,

            DemoMsg::NavPush(page) => st.nav_stack.push(page),
            DemoMsg::NavPop => {
                st.nav_stack.pop();
            }
            DemoMsg::NavPopToRoot => {
                st.nav_stack.pop_to_root();
            }

            DemoMsg::TogglePrefWallpaperTint => st.pref_wallpaper_tint = !st.pref_wallpaper_tint,
            DemoMsg::SetPrefRenderer(idx) => st.pref_renderer_idx = idx,
            DemoMsg::SetPrefScale(val) => st.pref_scale_pct = val,
            DemoMsg::HostnameEvent(ev) => {
                let _ = st.pref_hostname.apply_key(&ev);
            }
            DemoMsg::PassphraseEvent(ev) => {
                let _ = st.pref_passphrase.apply_key(&ev);
            }
            DemoMsg::TogglePrefVrr => st.pref_vrr = !st.pref_vrr,
            DemoMsg::TogglePrefFrameLog => st.pref_frame_log = !st.pref_frame_log,
            DemoMsg::NotesChanged(text) => st.pref_notes = text,

            DemoMsg::ToggleCtrlStarred => st.ctrl_starred = !st.ctrl_starred,
            DemoMsg::ToggleCtrlPinned => st.ctrl_pinned = !st.ctrl_pinned,
            DemoMsg::ToggleCtrlSwitch => st.ctrl_switch = !st.ctrl_switch,
            DemoMsg::CycleCtrlCheck => {
                st.ctrl_check = match st.ctrl_check {
                    CheckState::Unchecked => CheckState::Checked,
                    CheckState::Checked => CheckState::Indeterminate,
                    CheckState::Indeterminate => CheckState::Unchecked,
                };
            }
            DemoMsg::ToggleChipTree => st.ctrl_chip_tree = !st.ctrl_chip_tree,
            DemoMsg::ToggleChipAll => st.ctrl_chip_all = !st.ctrl_chip_all,
            DemoMsg::SetCtrlSeg(idx) => st.ctrl_seg_idx = idx,
            DemoMsg::SetCtrlSlider(v) => st.ctrl_slider = v.clamp(0.0, 1.0),
            DemoMsg::SetCtrlWavy(v) => st.ctrl_wavy = v.clamp(0.0, 1.0),

            DemoMsg::SelectCard(id) => st.selected_card = Some(id),
            DemoMsg::SortTable(col) => {
                if st.table_sort_col == col {
                    st.table_sort_desc = !st.table_sort_desc;
                } else {
                    st.table_sort_col = col;
                    st.table_sort_desc = col != TableCol::Name;
                }
            }
            DemoMsg::SelectPid(pid) => st.selected_pid = Some(pid),

            DemoMsg::TogglePopoverMenu => st.popover_open = !st.popover_open,
            DemoMsg::ClosePopoverMenu => st.popover_open = false,
            DemoMsg::PopoverAction(label) => {
                st.popover_open = false;
                st.toasts
                    .push(Toast::new(label, now).icon(Icon::CheckCircle));
            }
            DemoMsg::PushToast { message, undoable } => {
                let mut toast = Toast::new(message, now).icon(Icon::Notifications);
                if undoable {
                    toast = toast.action("Undo", || DemoMsg::UndoToast);
                }
                st.toasts.push(toast);
            }
            DemoMsg::UndoToast => {
                st.toasts.dismiss_current_at(now);
                st.toasts
                    .push(Toast::new("Change reverted", now).icon(Icon::Undo));
            }
            DemoMsg::DismissToast => {
                st.toasts.dismiss_current_at(now);
            }
            DemoMsg::OpenAlert(kind) => {
                st.popover_open = false;
                st.alert = Some(kind);
            }
            DemoMsg::CloseAlert => st.alert = None,
            DemoMsg::ConfirmAlert => {
                let kind = st.alert.take();
                let msg_text = match kind {
                    Some(DemoAlert::Destructive) => "Gallery state reset to defaults",
                    Some(DemoAlert::Standard) => "Configuration committed",
                    None => "Confirmed",
                };
                if kind == Some(DemoAlert::Destructive) {
                    let variant = st.variant;
                    let seed = st.seed;
                    let page = st.page;
                    *st = DemoState::new();
                    st.variant = variant;
                    st.seed = seed;
                    st.page = page;
                }
                st.toasts
                    .push(Toast::new(msg_text, now).icon(Icon::CheckCircle));
            }
            DemoMsg::SetStatusTab(idx) => st.status_tab = idx,
        }
    }
}

impl TritonApp for DemoApp {
    type Message = DemoMsg;
    type Timer = ();

    fn window(&self) -> (WindowSpec, (u32, u32)) {
        (
            WindowSpec {
                title: "Triton Demo".to_owned(),
                app_id: APP_ID.to_owned(),
                min_size: Some(MIN_SIZE),
            },
            DEFAULT_SIZE,
        )
    }

    fn wrap_window(&self) -> bool {
        // DemoApp constructs its own ApplicationWindow so it can host its
        // managed ToastQueue and AlertDialog directly.
        false
    }

    fn view(&self, _system_theme: &Theme, ctx: &mut ViewContext<'_>) -> Element<DemoMsg> {
        let theme = self.state.active_theme();
        build_demo_window(&self.state, &theme, ctx)
    }

    fn update(
        &mut self,
        msg: DemoMsg,
        now: Instant,
    ) -> Vec<AppCommand<DesktopWindow, Self::Timer>> {
        self.handle_msg(msg, now);
        vec![AppCommand::Redraw(DesktopWindow)]
    }
}

fn page_scroll_key(page: DemoPage) -> Option<NodeKey> {
    match page {
        DemoPage::Overview => Some(NodeKey::named("demo-scroll-overview")),
        DemoPage::Chrome => Some(NodeKey::named("demo-scroll-chrome")),
        DemoPage::Navigation => None,
        DemoPage::Preferences => Some(NodeKey::named("demo-scroll-preferences")),
        DemoPage::Controls => Some(NodeKey::named("demo-scroll-controls")),
        DemoPage::Collections => Some(NodeKey::named("demo-scroll-collections")),
        DemoPage::Overlays => Some(NodeKey::named("demo-scroll-overlays")),
        DemoPage::Status => None,
    }
}

fn build_demo_window(
    state: &DemoState,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<DemoMsg> {
    let orig_w = ctx.logical_size.0;
    let simulated_w = state.width_preview.simulated_width();
    if let Some(sim_w) = simulated_w {
        ctx.logical_size.0 = sim_w.min(orig_w);
    }
    let inner = build_demo_shell(state, theme, ctx);
    ctx.logical_size.0 = orig_w;

    let framed = if let Some(sim_w) = simulated_w {
        col()
            .w_full()
            .h_full()
            .flex_1()
            .bg(theme.scheme.surface_container_lowest)
            .items_center()
            .child(
                col()
                    .w_full()
                    .max_w(sim_w as f32)
                    .h_full()
                    .flex_1()
                    .clip()
                    .child(inner),
            )
    } else {
        inner
    };

    let mut win = ApplicationWindow::new("demo-app-window", framed)
        .toasts(&state.toasts)
        .on_toast_dismiss(|| DemoMsg::DismissToast)
        .on_preferences(|| DemoMsg::SelectPage(DemoPage::Preferences));

    if let Some(kind) = state.alert {
        let dialog = match kind {
            DemoAlert::Standard => AlertDialog::new("demo-alert-dialog", "Apply Configuration?")
                .body("Your Balanced Futura desktop settings will take effect immediately across open windows.")
                .icon(Icon::CheckCircle)
                .action(AlertAction::cancel("demo-alert-cancel", "Cancel", || {
                    DemoMsg::CloseAlert
                }))
                .action(AlertAction::primary("demo-alert-confirm", "Apply", || {
                    DemoMsg::ConfirmAlert
                }))
                .on_dismiss(|| DemoMsg::CloseAlert),
            DemoAlert::Destructive => AlertDialog::new("demo-alert-dialog", "Reset Gallery State?")
                .body("This restores all interactive controls, entries, and selections in triton-demo to their initial values.")
                .icon(Icon::RestartAlt)
                .action(AlertAction::cancel("demo-alert-cancel", "Cancel", || {
                    DemoMsg::CloseAlert
                }))
                .action(AlertAction::destructive(
                    "demo-alert-confirm",
                    "Reset",
                    || DemoMsg::ConfirmAlert,
                ))
                .on_dismiss(|| DemoMsg::CloseAlert),
        };
        win = win.alert(dialog);
    }

    let app_win = application_window(theme, ctx, win);
    let about = AboutDialog::new("demo-about-dialog", "Triton Demo", env!("CARGO_PKG_VERSION"))
        .developer_name("Project Solstice")
        .app_icon(Icon::Palette)
        .comments("Interactive Libadwaita-class widget gallery and living reference specification for triton-kit.")
        .copyright("© Project Solstice")
        .license("MIT")
        .link(
            AboutLink::new("Project Repository", || {
                DemoMsg::toast("github.com/projectsolstice/triton")
            })
            .subtitle("Source code and design guidelines")
            .icon(Icon::Public),
        )
        .credit_section(AboutCreditSection::new(
            "Design & Engineering",
            ["Triton Desktop Shell Contributors"],
        ))
        .debug_info(format!(
            "App ID: {APP_ID}\nSeed: {}\nVariant: {:?}\nDensity: {:?}\nSize Class: {:?}",
            state.seed.label(),
            state.variant,
            state.density,
            ctx.size_class(),
        ))
        .on_dismiss(|| DemoMsg::CloseAbout);

    with_about_dialog(app_win, state.show_about, about, theme, ctx)
}

fn build_demo_shell(
    state: &DemoState,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<DemoMsg> {
    let s = &theme.scheme;
    let d = state.density;
    let split_key = NodeKey::named("demo-split");
    let compact = ctx.size_class() == SizeClass::Compact;

    // Sidebar entries grouped under quiet section headers.
    let mut entries = Vec::new();
    let mut current_sec = "";
    for page in DemoPage::ALL {
        if page.section() != current_sec {
            current_sec = page.section();
            entries.push(SplitSidebarEntry::Section(current_sec.to_owned()));
        }
        entries.push(SplitSidebarEntry::Nav(
            SplitNavItem::new(
                format!("demo-nav-{}", page.slug()),
                page.title(),
                state.page == page,
                move || DemoMsg::SelectPage(page),
            )
            .icon(page.icon())
            .density(d),
        ));
    }

    // Sidebar brand header.
    let sidebar_header = row()
        .w_full()
        .h(d.header_bar())
        .px(10.0)
        .items_center()
        .justify_between()
        .child(
            col()
                .min_w(0.0)
                .child(text("Triton Demo", TypeStyle::TITLE_M, s.on_surface).truncate())
                .child(
                    text(
                        "Material 3 Futura",
                        TypeStyle::CAPTION,
                        s.on_surface_variant,
                    )
                    .truncate(),
                ),
        )
        .child(
            box_()
                .px(8.0)
                .h(20.0)
                .rounded(RADII.full)
                .bg(s.surface_container_high)
                .items_center()
                .justify_center()
                .child(text("Kit", TypeStyle::CAPTION, s.on_surface_variant)),
        );

    // HeaderBar actions (each tooltipped with keyboard-friendly hints).
    let scheme_btn_key = NodeKey::named("demo-hb-scheme");
    let scheme_btn = with_tooltip(
        icon_button(
            theme,
            ctx.widgets(),
            IconButton::new(
                scheme_btn_key,
                match state.variant {
                    Variant::Dark => Icon::LightMode,
                    Variant::Light => Icon::DarkMode,
                },
            )
            .tone(ButtonTone::Text)
            .size(ButtonSize::S)
            .on_click(|| DemoMsg::ToggleVariant),
        ),
        scheme_btn_key,
        Tooltip::new(match state.variant {
            Variant::Dark => "Switch to Light Scheme",
            Variant::Light => "Switch to Dark Scheme",
        })
        .placement(OverlayPlacement::BottomCenter),
        theme,
        ctx,
    );

    let data_btn_key = NodeKey::named("demo-hb-data");
    let data_btn = with_tooltip(
        icon_button(
            theme,
            ctx.widgets(),
            IconButton::new(data_btn_key, Icon::Warning)
                .toggled(state.data_mode == DataMode::WorstCase)
                .tone(ButtonTone::Text)
                .size(ButtonSize::S)
                .on_click(|| DemoMsg::ToggleDataMode),
        ),
        data_btn_key,
        Tooltip::new(match state.data_mode {
            DataMode::Normal => "Enable Worst-Case Stress Strings",
            DataMode::WorstCase => "Return to Curated Strings",
        })
        .placement(OverlayPlacement::BottomCenter),
        theme,
        ctx,
    );

    let insp_btn_key = NodeKey::named("demo-hb-inspector");
    let insp_btn = with_tooltip(
        icon_button(
            theme,
            ctx.widgets(),
            IconButton::new(insp_btn_key, Icon::Tune)
                .toggled(state.show_inspector)
                .tone(ButtonTone::Text)
                .size(ButtonSize::S)
                .on_click(|| DemoMsg::ToggleInspector),
        ),
        insp_btn_key,
        Tooltip::new("Toggle Token Inspector").placement(OverlayPlacement::BottomCenter),
        theme,
        ctx,
    );

    let about_btn_key = NodeKey::named("demo-hb-about");
    let about_btn = with_tooltip(
        icon_button(
            theme,
            ctx.widgets(),
            IconButton::new(about_btn_key, Icon::Info)
                .toggled(state.show_about)
                .tone(ButtonTone::Text)
                .size(ButtonSize::S)
                .on_click(|| DemoMsg::OpenAbout),
        ),
        about_btn_key,
        Tooltip::new("About Triton Demo").placement(OverlayPlacement::BottomCenter),
        theme,
        ctx,
    );

    let mut hb = HeaderBar::new("demo-header-bar")
        .density(d)
        .title(state.page.title())
        .subtitle(state.page.subtitle())
        .end(scheme_btn)
        .end(data_btn)
        .end(insp_btn)
        .end(about_btn);

    if compact {
        hb = hb.start(
            icon_button(
                theme,
                ctx.widgets(),
                IconButton::new("demo-compact-back", Icon::ArrowBack)
                    .tone(ButtonTone::Text)
                    .size(ButtonSize::S),
            )
            .on_click_local(move |cx| split_view_show_sidebar(cx, split_key)),
        );
    }

    let scroll_key = page_scroll_key(state.page);
    let top_bar = header_bar(theme, ctx, hb);

    let page_body = match state.page {
        DemoPage::Overview => pages::overview::view(state, theme, ctx),
        DemoPage::Chrome => pages::chrome::view(state, theme, ctx),
        DemoPage::Navigation => pages::navigation::view(state, theme, ctx),
        DemoPage::Preferences => pages::preferences::view(state, theme, ctx),
        DemoPage::Controls => pages::controls::view(state, theme, ctx),
        DemoPage::Collections => pages::collections::view(state, theme, ctx),
        DemoPage::Overlays => pages::overlays::view(state, theme, ctx),
        DemoPage::Status => pages::status::view(state, theme, ctx),
    };

    let mut tv = ToolbarView::new("demo-toolbar-view", page_body).top_bar(top_bar);
    if let Some(sk) = scroll_key {
        tv = tv.scroll_key(sk);
    }
    let content = toolbar_view(theme, ctx, tv);

    let inspector = build_inspector(state, theme, ctx);

    split_view(
        theme,
        ctx,
        SplitView::new(split_key, entries, content)
            .resizable_sidebar(200.0, 360.0)
            .sidebar_header(sidebar_header)
            .inspector(inspector)
            .show_inspector(state.show_inspector),
    )
}

fn build_inspector(state: &DemoState, theme: &Theme, ctx: &ViewContext<'_>) -> Element<DemoMsg> {
    let s = &theme.scheme;
    let d = state.density;
    let size_name = match ctx.size_class() {
        SizeClass::Compact => "Compact",
        SizeClass::Medium => "Medium",
        SizeClass::Expanded => "Expanded",
    };

    let swatches = [
        ("surface", s.surface),
        ("container_low", s.surface_container_low),
        ("container", s.surface_container),
        ("container_high", s.surface_container_high),
        ("primary", s.primary),
        ("primary_cont", s.primary_container),
        ("secondary_cont", s.secondary_container),
        ("error_cont", s.error_container),
    ];

    let mut swatch_list = col().w_full().gap(SPACE[0]);
    for (name, color) in swatches {
        swatch_list = swatch_list.child(swatch_row(name, color, theme));
    }

    col()
        .id(NodeKey::named("demo-inspector-pane"))
        .w_full()
        .h_full()
        .p(Edges::all(SPACE[3]))
        .gap(SPACE[3])
        .child(
            col()
                .gap(2.0)
                .child(text("Token Inspector", TypeStyle::TITLE_M, s.on_surface))
                .child(text(
                    format!(
                        "{} · {} · {size_name}",
                        state.seed.label(),
                        match state.variant {
                            Variant::Dark => "Dark",
                            Variant::Light => "Light",
                        }
                    ),
                    TypeStyle::BODY_S,
                    s.on_surface_variant,
                )),
        )
        .child(
            col()
                .w_full()
                .gap(SPACE[1])
                .child(text(
                    "Surface & Role Ladder",
                    TypeStyle::LABEL_S,
                    s.on_surface_variant,
                ))
                .child(swatch_list),
        )
        .child(
            col()
                .w_full()
                .gap(SPACE[0])
                .child(text(
                    "Active Geometry",
                    TypeStyle::LABEL_S,
                    s.on_surface_variant,
                ))
                .child(spec_line(
                    "HeaderBar",
                    &format!("{:.0} px", d.header_bar()),
                    theme,
                ))
                .child(spec_line(
                    "Row min",
                    &format!("{:.0} px", d.row_min()),
                    theme,
                ))
                .child(spec_line(
                    "Nav item",
                    &format!("{:.0} px", d.nav_item()),
                    theme,
                ))
                .child(spec_line("Outer / Inner", "16 px / 4 px", theme))
                .child(spec_line("Card inset", "16 px → 10 px", theme)),
        )
}

fn swatch_row<M>(name: &str, color: Color, theme: &Theme) -> Element<M> {
    let s = &theme.scheme;
    let hex = format!(
        "#{:02X}{:02X}{:02X}",
        (color.r * 255.0).round() as u8,
        (color.g * 255.0).round() as u8,
        (color.b * 255.0).round() as u8,
    );
    row()
        .w_full()
        .h(26.0)
        .px(SPACE[1])
        .gap(SPACE[1])
        .items_center()
        .rounded(RADII.xs)
        .bg(s.surface_container)
        .child(
            box_()
                .size(14.0, 14.0)
                .rounded(RADII.list_inner)
                .bg(color)
                .border(1.0, material::border(theme.variant)),
        )
        .child(
            row()
                .flex_1()
                .min_w(0.0)
                .child(text(name, TypeStyle::BODY_S, s.on_surface).truncate()),
        )
        .child(text(
            hex,
            FontSpec::from(TypeStyle::BODY_S).tabular(),
            s.on_surface_variant,
        ))
}

fn spec_line<M>(label: &str, value: &str, theme: &Theme) -> Element<M> {
    let s = &theme.scheme;
    row()
        .w_full()
        .justify_between()
        .items_center()
        .child(text(label, TypeStyle::BODY_S, s.on_surface_variant))
        .child(text(
            value,
            FontSpec::from(TypeStyle::BODY_S).tabular(),
            s.on_surface,
        ))
}
