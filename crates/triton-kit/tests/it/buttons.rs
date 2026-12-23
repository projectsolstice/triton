//! Behavioral `DrawList` integration tests for triton-kit button family:
//! `button`, `icon_button`, `toggle_tile`, `segmented`, and `power_menu`.
//! Everything is exercised through public APIs: `layout_and_paint`,
//! `BuiltFrame::dispatch_event`, and deterministic `Animator::begin_frame`.

use std::time::{Duration, Instant};

use triton_design::color::STATE_LAYER;
use triton_design::icon::{Icon, IconStyle};
use triton_design::motion::PRESS_SCALE;
use triton_design::shape::{CORNER_SMOOTHING, SIZE};
use triton_engine::TextEngine;
use triton_engine::anim::Animator;
use triton_engine::draw::{DrawBatch, DrawList, KIND_FILL, QuadInstance};
use triton_engine::image::ImageStore;
use triton_engine::style::Rgba;
use triton_engine::ui::{
    BuiltFrame, ClickHandler, Element, ElementContent, InputEvent, InteractionState, NodeKey,
    layout_and_paint,
};
use triton_kit::Theme;
use triton_kit::metric;
use triton_kit::{
    Button, ButtonSize, ButtonTone, IconButton, PowerCellTone, PowerItem, SegmentedItem,
    SegmentedStyle, ToggleTile, button, icon_button, power_menu, segmented, toggle_tile,
};

const EPS: f32 = 1e-3;

#[derive(Debug, Clone, PartialEq)]
enum Msg {
    Click(&'static str),
    Index(usize),
}

fn assert_rgba(actual: [f32; 4], expected: [f32; 4], label: &str) {
    for (i, (&a, &e)) in actual.iter().zip(expected.iter()).enumerate() {
        assert!(
            (a - e).abs() <= EPS,
            "{label}[{i}]: expected {e}, got {a} (full={actual:?})"
        );
    }
}

fn quads(dl: &DrawList) -> Vec<QuadInstance> {
    let mut out = Vec::new();
    for b in &dl.batches {
        if let DrawBatch::Quads { instances, .. } = b {
            out.extend(instances.iter().copied());
        }
    }
    out
}

fn paint<M>(
    root: Element<M>,
    size: (f32, f32),
    scale: f32,
    interaction: &InteractionState,
    text: &mut TextEngine,
    dl: &mut DrawList,
) -> BuiltFrame<M> {
    layout_and_paint(
        root,
        (Some(size.0), Some(size.1)),
        scale,
        interaction,
        text,
        &ImageStore::new(),
        dl,
    )
}

fn hit_rect<M>(frame: &BuiltFrame<M>, key: &str) -> triton_engine::style::Rect {
    frame
        .hits
        .iter()
        .find(|h| h.key == Some(NodeKey::named(key)))
        .unwrap_or_else(|| panic!("no hit entry for {key}"))
        .rect
}

fn click<M>(frame: &BuiltFrame<M>, interaction: &mut InteractionState, x: f32, y: f32) -> Vec<M> {
    frame.dispatch_event(&InputEvent::PointerDown { x, y, button: 272 }, interaction);
    frame
        .dispatch_event(&InputEvent::PointerUp { x, y, button: 272 }, interaction)
        .0
}

fn text_font(el: &Element<Msg>) -> &triton_engine::style::FontSpec {
    match &el.content {
        ElementContent::Text { font, .. } => font,
        other => panic!("expected text content, got {other:?}"),
    }
}

fn plain_button(tone: ButtonTone, size: ButtonSize, theme: &Theme) -> Element<Msg> {
    button(
        theme,
        triton_engine::WidgetContext {
            interaction: &InteractionState::default(),
            anim: &mut Animator::new(),
        },
        Button {
            key: "b".into(),
            label: "Go".into(),
            tone,
            size,
            on_click: Some(ClickHandler::new(|| Msg::Click("b"))),
            ..Default::default()
        },
    )
}

// ── button: click, disabled, press scale, hover/press routing ────────────────

#[test]
fn button_click_dispatches_and_disabled_suppresses() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let theme = Theme::dark();

    let frame = paint(
        plain_button(ButtonTone::Filled, ButtonSize::M, &theme),
        (200.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let r = hit_rect(&frame, "b");
    let (cx, cy) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
    assert_eq!(
        click(&frame, &mut interaction, cx, cy),
        vec![Msg::Click("b")]
    );

    let mut dl = DrawList::default();
    let frame = paint(
        button(
            &theme,
            triton_engine::WidgetContext {
                interaction: &interaction,
                anim: &mut Animator::new(),
            },
            Button {
                key: "dis".into(),
                label: "Nope".into(),
                disabled: true,
                on_click: Some(ClickHandler::new(|| Msg::Click("dis"))),
                ..Default::default()
            },
        ),
        (200.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    // A disabled button is inert: it may report a NotAllowed cursor, but owns no click handler.
    assert!(
        frame
            .hits
            .iter()
            .filter(|h| h.key == Some("dis".into()))
            .all(|h| h.on_click.is_none()
                && h.cursor == Some(triton_engine::CursorShape::NotAllowed)),
        "disabled button should not be clickable"
    );
    let q0 = quads(&dl)[0];
    assert!(
        click(&frame, &mut interaction, q0.dst[0] + 2.0, q0.dst[1] + 2.0).is_empty(),
        "disabled button must not emit"
    );
}

/// Rest radius of a default (M) button: a full pill.
const REST_R: f32 = SIZE.control_m * 0.5;
/// Corner radius of a toggled M icon button.
const TOGGLED_R: f32 = 10.0;

#[test]
fn a_pressed_button_shrinks_at_once_and_lets_go() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let mut anim = Animator::new();
    let theme = Theme::dark();

    let mut frame = |interaction: &InteractionState, dl: &mut DrawList| {
        anim.begin_frame(Instant::now(), false);
        let el = button(
            &theme,
            triton_engine::WidgetContext {
                interaction,
                anim: &mut anim,
            },
            Button {
                key: "press".into(),
                label: "Hold".into(),
                on_click: Some(ClickHandler::new(|| Msg::Click("press"))),
                ..Default::default()
            },
        );
        paint(el, (200.0, 100.0), 1.0, interaction, &mut text, dl)
    };

    let first = frame(&interaction, &mut dl);
    let rest = quads(&dl)[0].dst;
    let r = hit_rect(&first, "press");
    first.dispatch_event(
        &InputEvent::PointerDown {
            x: r.x + r.w * 0.5,
            y: r.y + r.h * 0.5,
            button: 272,
        },
        &mut interaction,
    );
    frame(&interaction, &mut dl);
    let held = quads(&dl)[0].dst;
    assert!(
        (held[2] - rest[2] * PRESS_SCALE).abs() < 0.1,
        "{held:?} from {rest:?}"
    );

    frame(&InteractionState::default(), &mut dl);
    assert_eq!(quads(&dl)[0].dst, rest);
}

#[test]
fn button_hover_and_press_apply_state_layers() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let mut anim = Animator::new();
    let theme = Theme::dark();
    let t0 = Instant::now();
    let bg = theme.scheme.primary;
    let fg = theme.scheme.on_primary;

    let build = |interaction: &InteractionState, anim: &mut Animator| {
        button(
            &theme,
            triton_engine::WidgetContext { interaction, anim },
            Button {
                key: "hp".into(),
                label: "Hi".into(),
                on_click: Some(ClickHandler::new(|| Msg::Click("hp"))),
                ..Default::default()
            },
        )
    };

    anim.begin_frame(t0, false);
    let frame = paint(
        build(&interaction, &mut anim),
        (200.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let r = hit_rect(&frame, "hp");
    let (cx, cy) = (r.x + r.w * 0.5, r.y + r.h * 0.5);

    // Hover → fg at 8% over the primary fill.
    frame.dispatch_event(&InputEvent::PointerMove { x: cx, y: cy }, &mut interaction);
    paint(
        build(&interaction, &mut anim),
        (200.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    assert_rgba(
        quads(&dl)[0].fill,
        tint(bg, fg, STATE_LAYER.hover),
        "hover state layer",
    );

    // Press → fg at 10%.
    frame.dispatch_event(
        &InputEvent::PointerDown {
            x: cx,
            y: cy,
            button: 272,
        },
        &mut interaction,
    );
    paint(
        build(&interaction, &mut anim),
        (200.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    assert_rgba(
        quads(&dl)[0].fill,
        tint(bg, fg, STATE_LAYER.press),
        "press state layer",
    );
}

/// `ink` laid over an opaque `fill` at `opacity`, worked out by hand.
fn tint(fill: Rgba, ink: Rgba, opacity: f32) -> [f32; 4] {
    let m = |f: f32, i: f32| f * (1.0 - opacity) + i * opacity;
    [m(fill.r, ink.r), m(fill.g, ink.g), m(fill.b, ink.b), 1.0]
}

#[test]
fn hovering_a_transparent_icon_button_shows_its_ink_not_a_shadow() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let mut anim = Animator::new();
    let theme = Theme::dark();
    let ink = theme.scheme.on_surface_variant;

    anim.begin_frame(Instant::now(), false);
    let frame = paint(
        icon_btn(false, &interaction, &mut anim),
        (100.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let r = hit_rect(&frame, "ib");
    frame.dispatch_event(
        &InputEvent::PointerMove {
            x: r.x + r.w * 0.5,
            y: r.y + r.h * 0.5,
        },
        &mut interaction,
    );
    paint(
        icon_btn(false, &interaction, &mut anim),
        (100.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    assert_rgba(
        quads(&dl)[0].fill,
        [ink.r, ink.g, ink.b, STATE_LAYER.hover],
        "hover over a transparent fill",
    );
}

// ── icon_button: circle↔squircle morph, glyph style swap, disabled ──────────

fn icon_btn(toggled: bool, interaction: &InteractionState, anim: &mut Animator) -> Element<Msg> {
    icon_button(
        &Theme::dark(),
        triton_engine::WidgetContext { interaction, anim },
        IconButton {
            key: "ib".into(),
            icon: Icon::Settings,
            toggled,
            on_click: Some(ClickHandler::new(|| Msg::Click("ib"))),
            ..Default::default()
        },
    )
}

#[test]
fn icon_button_springs_circle_to_squircle_and_swaps_glyph_style() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut anim = Animator::new();
    let interaction = InteractionState::default();
    let t0 = Instant::now();

    // At rest: glyph in the Outlined family, no container quad.
    anim.begin_frame(t0, false);
    let el = icon_btn(false, &interaction, &mut anim);
    assert_eq!(
        text_font(&el.children[0]).family,
        IconStyle::Outlined.family(SIZE.icon_m)
    );
    paint(el, (100.0, 100.0), 1.0, &interaction, &mut text, &mut dl);
    assert!(
        quads(&dl).is_empty(),
        "standard icon button at rest emits no quad"
    );

    // Toggle on → retarget; mid-flight radius between circle and squircle.
    anim.begin_frame(t0 + Duration::from_millis(16), false);
    paint(
        icon_btn(true, &interaction, &mut anim),
        (100.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    anim.begin_frame(t0 + Duration::from_millis(80), false);
    paint(
        icon_btn(true, &interaction, &mut anim),
        (100.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let mid = quads(&dl)[0];
    assert!(
        mid.radii[0] < REST_R && mid.radii[0] > TOGGLED_R,
        "radius morphing: {}",
        mid.radii[0]
    );
    assert!(
        mid.misc[1] > 0.0 && mid.misc[1] < CORNER_SMOOTHING,
        "smoothing morphing: {}",
        mid.misc[1]
    );

    // Settled: squircle with Filled glyph.
    anim.begin_frame(t0 + Duration::from_millis(1200), false);
    let el = icon_btn(true, &interaction, &mut anim);
    assert_eq!(
        text_font(&el.children[0]).family,
        IconStyle::Filled.family(SIZE.icon_m)
    );
    paint(el, (100.0, 100.0), 1.0, &interaction, &mut text, &mut dl);
    let done = quads(&dl)[0];
    assert!(
        (done.radii[0] - TOGGLED_R).abs() < 0.3,
        "toggled squircle: {}",
        done.radii[0]
    );
    assert!(
        (done.misc[1] - CORNER_SMOOTHING).abs() < EPS,
        "toggled smoothing: {}",
        done.misc[1]
    );
}

#[test]
fn icon_button_toggle_morph_respects_reduce_motion() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut anim = Animator::new();
    let interaction = InteractionState::default();
    let t0 = Instant::now();

    anim.begin_frame(t0, true);
    paint(
        icon_btn(false, &interaction, &mut anim),
        (100.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    anim.begin_frame(t0 + Duration::from_millis(200), true);
    paint(
        icon_btn(true, &interaction, &mut anim),
        (100.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    anim.begin_frame(t0 + Duration::from_millis(400), true);
    paint(
        icon_btn(true, &interaction, &mut anim),
        (100.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let q = quads(&dl)[0];
    assert!(
        (q.radii[0] - TOGGLED_R).abs() < EPS,
        "reduce_motion lands toggled: {}",
        q.radii[0]
    );
    assert!((q.misc[1] - CORNER_SMOOTHING).abs() < EPS);
}

#[test]
fn icon_button_disabled_suppresses_click() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let theme = Theme::dark();

    let frame = paint(
        icon_button(
            &theme,
            triton_engine::WidgetContext {
                interaction: &interaction,
                anim: &mut Animator::new(),
            },
            IconButton {
                key: "ibd".into(),
                icon: Icon::Lock,
                disabled: true,
                on_click: Some(ClickHandler::new(|| Msg::Click("ibd"))),
                ..Default::default()
            },
        ),
        (100.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    assert!(
        frame
            .hits
            .iter()
            .filter(|h| h.key == Some("ibd".into()))
            .all(|h| h.on_click.is_none()
                && h.cursor == Some(triton_engine::CursorShape::NotAllowed))
    );
    let r = hit_rect(&frame, "ibd");
    assert!(
        click(&frame, &mut interaction, r.x + r.w * 0.5, r.y + r.h * 0.5).is_empty(),
        "disabled icon button must not emit"
    );
}

// ── toggle_tile: morph, sub-page chevron hit area ────────────────────────────

fn tile(on: bool, anim: &mut Animator) -> Element<Msg> {
    toggle_tile(
        &Theme::dark(),
        anim,
        ToggleTile {
            key: "tile".into(),
            icon: Icon::Wifi,
            lead: None,
            title: "Wi-Fi".into(),
            subtitle: Some("Neptuno-5G".into()),
            on,
            on_click: Some(ClickHandler::new(|| Msg::Click("tile"))),
            on_sub_page: Some(ClickHandler::new(|| Msg::Click("chevron"))),
        },
    )
}

#[test]
fn toggle_tile_springs_veil_pill_to_primary_squircle() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut anim = Animator::new();
    let interaction = InteractionState::default();
    let t0 = Instant::now();

    anim.begin_frame(t0, false);
    paint(
        tile(false, &mut anim),
        (300.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let off = quads(&dl)[0];

    // Toggle on → corners spring mid-flight.
    anim.begin_frame(t0 + Duration::from_millis(16), false);
    paint(
        tile(true, &mut anim),
        (300.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    anim.begin_frame(t0 + Duration::from_millis(120), false);
    paint(
        tile(true, &mut anim),
        (300.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let mid = quads(&dl)[0];
    assert!(
        mid.radii[0] < off.radii[0] && mid.radii[0] > metric::tile::ON_RADIUS,
        "corner morph mid-flight: {}",
        mid.radii[0]
    );

    // Settled.
    anim.begin_frame(t0 + Duration::from_millis(1500), false);
    paint(
        tile(true, &mut anim),
        (300.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let done = quads(&dl)[0];
    assert!(
        (done.radii[0] - metric::tile::ON_RADIUS).abs() < 0.3,
        "on radius: {}",
        done.radii[0]
    );
}

#[test]
fn toggle_tile_body_and_chevron_are_separate_hit_areas() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let mut anim = Animator::new();

    anim.begin_frame(Instant::now(), false);
    let frame = paint(
        tile(true, &mut anim),
        (300.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let body = hit_rect(&frame, "tile");
    let chevron = frame
        .hits
        .iter()
        .find(|h| h.key.is_some() && h.key != Some("tile".into()))
        .expect("chevron hit area")
        .rect;

    assert_eq!(
        click(
            &frame,
            &mut interaction,
            body.x + 20.0,
            body.y + body.h * 0.5
        ),
        vec![Msg::Click("tile")],
        "tile body toggles"
    );
    assert_eq!(
        click(
            &frame,
            &mut interaction,
            chevron.x + chevron.w * 0.5,
            chevron.y + chevron.h * 0.5
        ),
        vec![Msg::Click("chevron")],
        "chevron opens sub-page"
    );
}

#[test]
fn toggle_tile_morph_respects_reduce_motion() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut anim = Animator::new();
    let interaction = InteractionState::default();
    let t0 = Instant::now();

    anim.begin_frame(t0, true);
    paint(
        tile(false, &mut anim),
        (300.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    anim.begin_frame(t0 + Duration::from_millis(200), true);
    paint(
        tile(true, &mut anim),
        (300.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    anim.begin_frame(t0 + Duration::from_millis(400), true);
    paint(
        tile(true, &mut anim),
        (300.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let q = quads(&dl)[0];
    assert!(
        (q.radii[0] - metric::tile::ON_RADIUS).abs() < EPS,
        "reduce_motion lands on the on radius: {}",
        q.radii[0]
    );
}

// ── segmented: per-cell clicks ───────────────────────────────────────────────

fn seg(style: SegmentedStyle, selected: Option<usize>, theme: &Theme) -> Element<Msg> {
    segmented(
        "seg",
        style,
        selected,
        theme,
        (0..3)
            .map(|i| SegmentedItem {
                icon: Some(Icon::Settings),
                label: Some(format!("S{i}")),
                on_click: Some(ClickHandler::new(move || Msg::Index(i))),
            })
            .collect(),
    )
}

#[test]
fn segmented_clicks_emit_per_cell_message() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let theme = Theme::dark();

    let frame = paint(
        seg(SegmentedStyle::Standard, None, &theme),
        (400.0, 100.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let cells: Vec<_> = frame
        .hits
        .iter()
        .filter(|h| h.key.is_some() && h.key != Some("seg".into()))
        .collect();
    assert_eq!(cells.len(), 3, "three interactive cells");
    for (i, cell) in cells.iter().enumerate() {
        assert_eq!(
            click(
                &frame,
                &mut interaction,
                cell.rect.x + cell.rect.w * 0.5,
                cell.rect.y + cell.rect.h * 0.5,
            ),
            vec![Msg::Index(i)],
            "cell {i} click"
        );
    }
}

// ── power_menu: expanding cell morph, clicks, reduce-motion ──────────────────

const CELL: f32 = metric::power::CELL;
const EXPANDED: f32 = metric::power::EXPANDED;

fn power(focused: usize, anim: &mut Animator) -> Element<Msg> {
    power_menu(
        "pm",
        focused,
        &Theme::dark(),
        anim,
        vec![
            PowerItem {
                icon: Icon::Lock,
                label: "Lock".into(),
                hint: None,
                tone: PowerCellTone::Primary,
                on_click: Some(ClickHandler::new(|| Msg::Index(0))),
                on_hold: None,
                held: 0.0,
            },
            PowerItem {
                icon: Icon::Bedtime,
                label: "Sleep".into(),
                hint: None,
                tone: PowerCellTone::Secondary,
                on_click: Some(ClickHandler::new(|| Msg::Index(1))),
                on_hold: None,
                held: 0.0,
            },
            PowerItem {
                icon: Icon::PowerSettingsNew,
                label: "Shut down".into(),
                hint: Some("Press Enter".into()),
                tone: PowerCellTone::Tertiary,
                on_click: Some(ClickHandler::new(|| Msg::Index(2))),
                on_hold: None,
                held: 0.0,
            },
        ],
    )
}

/// Fill quads for the three cells, in paint order.
fn power_cells(dl: &DrawList) -> Vec<QuadInstance> {
    quads(dl)
        .into_iter()
        .filter(|q| q.misc[0] == KIND_FILL && q.dst[3] >= metric::power::CELL - 1.0)
        .collect()
}

#[test]
fn power_menu_focused_cell_expands_into_labeled_pill() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut anim = Animator::new();
    let interaction = InteractionState::default();
    let t0 = Instant::now();

    anim.begin_frame(t0, false);
    paint(
        power(usize::MAX, &mut anim),
        (600.0, 200.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let rest = power_cells(&dl);
    assert_eq!(rest.len(), 3);

    // Focus cell 2 → width springs toward expanded pill while siblings stay compact.
    anim.begin_frame(t0 + Duration::from_millis(16), false);
    paint(
        power(2, &mut anim),
        (700.0, 200.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    anim.begin_frame(t0 + Duration::from_millis(120), false);
    paint(
        power(2, &mut anim),
        (700.0, 200.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let mid = power_cells(&dl);
    assert!(
        mid[2].dst[2] > CELL && mid[2].dst[2] < EXPANDED,
        "expanding mid-flight: {}",
        mid[2].dst[2]
    );
    assert!(
        mid[0].dst[2] < CELL + 1.0 && mid[1].dst[2] < CELL + 1.0,
        "siblings stay compact"
    );

    // Settled at expanded width.
    anim.begin_frame(t0 + Duration::from_millis(1500), false);
    paint(
        power(2, &mut anim),
        (700.0, 200.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let done = power_cells(&dl);
    assert!(
        (done[2].dst[2] - EXPANDED).abs() < 1.0,
        "expanded width: {}",
        done[2].dst[2]
    );
}

#[test]
fn power_menu_clicks_emit_per_cell_message() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let mut anim = Animator::new();

    anim.begin_frame(Instant::now(), false);
    let frame = paint(
        power(1, &mut anim),
        (700.0, 200.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let cells: Vec<_> = frame
        .hits
        .iter()
        .filter(|h| h.key.is_some() && h.key != Some("pm".into()))
        .collect();
    assert_eq!(cells.len(), 3);
    for (i, cell) in cells.iter().enumerate() {
        assert_eq!(
            click(
                &frame,
                &mut interaction,
                cell.rect.x + cell.rect.w * 0.5,
                cell.rect.y + cell.rect.h * 0.5,
            ),
            vec![Msg::Index(i)],
            "cell {i} click"
        );
    }
}

#[test]
fn power_menu_expansion_respects_reduce_motion() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut anim = Animator::new();
    let interaction = InteractionState::default();
    let t0 = Instant::now();

    anim.begin_frame(t0, true);
    paint(
        power(usize::MAX, &mut anim),
        (600.0, 200.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    anim.begin_frame(t0 + Duration::from_millis(200), true);
    paint(
        power(0, &mut anim),
        (700.0, 200.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    anim.begin_frame(t0 + Duration::from_millis(400), true);
    paint(
        power(0, &mut anim),
        (700.0, 200.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let cells = power_cells(&dl);
    assert!(
        (cells[0].dst[2] - EXPANDED).abs() < EPS,
        "reduce_motion expands immediately: {}",
        cells[0].dst[2]
    );
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "button built without a key")]
fn a_button_without_a_key_is_caught() {
    let mut anim = Animator::new();
    let _: Element<Msg> = button(
        &Theme::dark(),
        triton_engine::WidgetContext {
            interaction: &InteractionState::default(),
            anim: &mut anim,
        },
        Button {
            label: "Shared".into(),
            ..Default::default()
        },
    );
}
