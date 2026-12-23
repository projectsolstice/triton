//! Headless `DrawList` integration tests for triton-kit surface primitives.
//! Focused on behavioral contracts: blur/input rect reporting, scrim blocking,
//! dialog click containment, scroll_area layout/scrolling/reduced-motion,
//! table selection/sorting, and loading_state animation.

use std::time::{Duration, Instant};

use triton_design::material::Material;
use triton_engine::TextEngine;
use triton_engine::anim::Animator;
use triton_engine::draw::{DrawBatch, DrawList, EdgeFade, QuadInstance, ScissorRect};
use triton_engine::image::ImageStore;
use triton_engine::style::{Edges, Rect, Rgba};
use triton_engine::ui::{
    BuiltFrame, ClickHandler, Element, InputEvent, InteractionState, NodeKey, box_, col,
    layout_and_paint, row,
};
use triton_kit::metric;
use triton_kit::{
    Density, DialogCard, MaterialExt, ScrollAreaOptions, ScrollExtent, SortDir, TableColumn, Theme,
    dialog_card, loading_state, panel, scrim, scroll_area, table_header, table_row,
};

const EPS: f32 = 1e-3;
const THUMB: f32 = metric::scrollbar::WIDTH;
const THUMB_ACTIVE: f32 = metric::scrollbar::WIDTH_ACTIVE;

#[derive(Debug, Clone, PartialEq)]
enum Msg {
    Dismiss,
    Action(&'static str),
}

fn quads(dl: &DrawList) -> Vec<(Option<ScissorRect>, Option<EdgeFade>, QuadInstance)> {
    let mut out = Vec::new();
    for b in &dl.batches {
        if let DrawBatch::Quads {
            scissor,
            edge_fade,
            instances,
        } = b
        {
            out.extend(instances.iter().map(|&q| (*scissor, *edge_fade, q)));
        }
    }
    out
}

fn glyph_count(dl: &DrawList) -> usize {
    dl.batches
        .iter()
        .map(|b| match b {
            DrawBatch::Glyphs { instances, .. } => instances.len(),
            _ => 0,
        })
        .sum()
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

// ── panel: blur vs input region reporting ─────────────────────────────────────

#[test]
fn panel_reports_blur_for_translucent_materials_only() {
    let mut text = TextEngine::new();
    for (mat, blurs) in [
        (Material::Solid, 0usize),
        (Material::Mica, 1),
        (Material::Glass, 1),
        (Material::Thick, 1),
    ] {
        for scale in [1.0_f32, 1.75] {
            let mut dl = DrawList::default();
            let frame = paint(
                panel::<Msg>(mat, 20.0, &Theme::dark()).w(120.0).h(80.0),
                (120.0, 80.0),
                scale,
                &InteractionState::default(),
                &mut text,
                &mut dl,
            );
            assert_eq!(frame.blur_rects.len(), blurs, "{mat:?} at {scale}x");
        }
    }
}

#[test]
fn glass_and_thick_panels_collect_blur_and_input_rects_while_solid_only_collects_input() {
    let mut text = TextEngine::new();
    let mut draw_list = DrawList::default();
    let interaction = InteractionState::default();
    let theme = Theme::dark();

    let make_panel = |material: Material, radius: f32| {
        let mut el = col().material(material, &theme).rounded(radius);
        if let Some(sh) = material.shadow() {
            el = el.shadow(sh);
        }
        el
    };

    let root: Element<()> = row()
        .w(400.0)
        .h(120.0)
        .p(12.0)
        .gap(16.0)
        .child(make_panel(Material::Glass, 20.0).w(100.0).h(80.0))
        .child(make_panel(Material::Thick, 24.0).w(120.0).h(80.0))
        .child(make_panel(Material::Solid, 12.0).w(80.0).h(80.0));

    let frame = layout_and_paint(
        root,
        (Some(400.0), Some(120.0)),
        1.75,
        &interaction,
        &mut text,
        &ImageStore::new(),
        &mut draw_list,
    );

    // Only Glass and Thick request compositor blur (Solid has no blur spec).
    assert_eq!(frame.blur_rects.len(), 2);
    assert_eq!(frame.blur_rects[0].rect, Rect::new(12.0, 12.0, 100.0, 80.0));
    assert_eq!(
        frame.blur_rects[1].rect,
        Rect::new(128.0, 12.0, 120.0, 80.0)
    );

    // All three panels capture Wayland input regions (logical surface px).
    assert_eq!(frame.input_rects.len(), 3);
    assert_eq!(
        frame.input_rects[2].rect,
        Rect::new(264.0, 12.0, 80.0, 80.0)
    );
}

// ── scrim + dialog ────────────────────────────────────────────────────────────

fn action_button(
    key: &str,
    label: &str,
    tone: triton_kit::ButtonTone,
    tag: &'static str,
) -> Element<Msg> {
    triton_kit::button(
        &Theme::dark(),
        triton_engine::WidgetContext {
            interaction: &InteractionState::default(),
            anim: &mut Animator::new(),
        },
        triton_kit::Button {
            key: key.into(),
            label: label.into(),
            tone,
            on_click: Some(ClickHandler::new(move || Msg::Action(tag))),
            ..Default::default()
        },
    )
}

#[test]
fn scrim_blocks_clicks_scrolls_and_hover_below() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let mut anim = Animator::new();
    let theme = Theme::dark();
    let t0 = Instant::now();

    // A clickable button and a scrollable column sit *below* the scrim.
    let below = triton_kit::button(
        &theme,
        triton_engine::WidgetContext {
            interaction: &interaction,
            anim: &mut anim,
        },
        triton_kit::Button {
            key: "below".into(),
            label: "Below".into(),
            on_click: Some(ClickHandler::new(|| Msg::Action("below"))),
            ..Default::default()
        },
    );
    let scroller = scroll_area::<Msg>(
        triton_kit::ScrollArea {
            key: ("sa-below").into(),
            extent: ScrollExtent::Fixed(120.0),
            options: ScrollAreaOptions::default(),
        },
        &theme,
        triton_engine::WidgetContext {
            interaction: &interaction,
            anim: &mut anim,
        },
        (0..8).map(|_| box_().w(160.0).h(40.0).bg(Rgba::WHITE)),
    );
    anim.begin_frame(t0, false);
    let frame = paint(
        box_().w_full().h_full().children([
            col().children([below, scroller]),
            scrim().absolute().inset_all(0.0),
        ]),
        (300.0, 200.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );

    // Hover: the covered button key is invisible to hover queries.
    frame.dispatch_event(
        &InputEvent::PointerMove { x: 40.0, y: 30.0 },
        &mut interaction,
    );
    assert!(
        !interaction.hovered_keys.contains(&NodeKey::named("below")),
        "hover must not reach through the scrim: {:?}",
        interaction.hovered_keys
    );
    // Click: press+release on the scrim never fires the button below.
    frame.dispatch_event(
        &InputEvent::PointerDown {
            x: 40.0,
            y: 30.0,
            button: 272,
        },
        &mut interaction,
    );
    let (msgs, _) = frame.dispatch_event(
        &InputEvent::PointerUp {
            x: 40.0,
            y: 30.0,
            button: 272,
        },
        &mut interaction,
    );
    assert!(msgs.is_empty(), "scrim swallows clicks: {msgs:?}");
    // Wheel: the scroll container below receives nothing.
    frame.dispatch_event(
        &InputEvent::Scroll {
            x: 40.0,
            y: 80.0,
            delta_y: 60.0,
        },
        &mut interaction,
    );
    assert!(
        interaction.scroll_offset(NodeKey::named("sa-below")).abs() < EPS,
        "wheel must not scroll content behind the scrim"
    );
}

#[test]
fn dialog_card_blocks_clicks_inside_and_passes_outside() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let theme = Theme::dark();

    let frame = paint(
        box_()
            .w_full()
            .h_full()
            .on_click(|| Msg::Dismiss)
            .child(dialog_card(
                &theme,
                DialogCard {
                    key: "delete".into(),
                    icon: Some(triton_design::icon::Icon::Delete),
                    title: "Delete items?".into(),
                    body: Some("They can be restored for 30 days.".into()),
                    actions: vec![
                        action_button("cancel", "Cancel", triton_kit::ButtonTone::Text, "cancel"),
                        action_button(
                            "del",
                            "Delete",
                            triton_kit::ButtonTone::Destructive,
                            "delete",
                        ),
                    ],
                    ..Default::default()
                },
            )),
        (600.0, 400.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );

    assert_eq!(frame.blur_rects.len(), 1, "Thick card blur region");
    let card_rect = frame.blur_rects[0].rect;
    assert!(glyph_count(&dl) > 0, "title/body/action glyphs");

    // Dead card area never reaches what lies behind; outside it does.
    let click = |x: f32, y: f32, interaction: &mut InteractionState| {
        frame.dispatch_event(&InputEvent::PointerDown { x, y, button: 272 }, interaction);
        frame
            .dispatch_event(&InputEvent::PointerUp { x, y, button: 272 }, interaction)
            .0
    };
    assert!(click(card_rect.x + 4.0, card_rect.y + 4.0, &mut interaction).is_empty());
    assert_eq!(
        click(card_rect.x + card_rect.w + 10.0, 5.0, &mut interaction),
        vec![Msg::Dismiss]
    );
}

// ── scroll_area ───────────────────────────────────────────────────────────────

fn scroll_frame(
    interaction: &InteractionState,
    anim: &mut Animator,
    theme: &Theme,
    text: &mut TextEngine,
    dl: &mut DrawList,
) -> BuiltFrame<Msg> {
    paint(
        scroll_area::<Msg>(
            triton_kit::ScrollArea {
                key: ("sa").into(),
                extent: ScrollExtent::Fixed(100.0),
                options: ScrollAreaOptions {
                    gap: 0.0,
                    padding: Edges::ZERO,
                    edge_fade: Some(Edges::xy(0.0, 12.0)),
                    ..ScrollAreaOptions::default()
                },
            },
            theme,
            triton_engine::WidgetContext { interaction, anim },
            (0..8).map(|_| box_().w(160.0).h(40.0).bg(Rgba::WHITE)),
        ),
        (160.0, 100.0),
        1.0,
        interaction,
        text,
        dl,
    )
}

#[test]
fn a_filling_scroll_area_takes_what_its_column_has_left() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let interaction = InteractionState::default();
    let mut anim = Animator::new();
    let theme = Theme::dark();
    anim.begin_frame(Instant::now(), false);
    let list = |extent| {
        scroll_area::<Msg>(
            triton_kit::ScrollArea {
                key: ("sa").into(),
                extent,
                options: ScrollAreaOptions::default(),
            },
            &theme,
            triton_engine::WidgetContext {
                interaction: &interaction,
                anim: &mut Animator::new(),
            },
            (0..20).map(|_| box_().w(160.0).h(40.0).bg(Rgba::WHITE)),
        )
    };
    // 300 tall: a 50 header, the list, a 70 footer.
    let column = col()
        .h(300.0)
        .w(160.0)
        .child(box_().h(50.0).w_full())
        .child(list(ScrollExtent::Fill))
        .child(box_().id(NodeKey::named("footer")).h(70.0).w_full());
    paint(
        column,
        (160.0, 300.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let qs = quads(&dl);
    assert!(
        qs.iter().any(|q| q.0
            == Some(ScissorRect {
                x: 0,
                y: 50,
                w: 160,
                h: 180
            })),
        "the list is clipped to the 180 between header and footer"
    );

    // Short content under `AtMost` keeps its own height.
    let mut dl = DrawList::default();
    let short = scroll_area::<Msg>(
        triton_kit::ScrollArea {
            key: ("short").into(),
            extent: ScrollExtent::AtMost(200.0),
            options: ScrollAreaOptions::default(),
        },
        &theme,
        triton_engine::WidgetContext {
            interaction: &interaction,
            anim: &mut anim,
        },
        (0..2).map(|_| box_().w(160.0).h(40.0).bg(Rgba::WHITE)),
    );
    let column = col()
        .h(300.0)
        .w(160.0)
        .child(short)
        .child(box_().h(10.0).w_full().bg(theme.scheme.primary));
    paint(
        column,
        (160.0, 300.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    let primary = theme.scheme.primary.to_array();
    let marker = quads(&dl)
        .into_iter()
        .find(|q| q.2.fill == primary)
        .expect("marker");
    assert!((marker.2.dst[1] - 80.0).abs() < EPS, "{:?}", marker.2.dst);
}

#[test]
fn scroll_area_clips_fades_scrolls_and_morphs_thumb() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let mut anim = Animator::new();
    let theme = Theme::dark();
    let t0 = Instant::now();

    anim.begin_frame(t0, false);
    let frame = scroll_frame(&interaction, &mut anim, &theme, &mut text, &mut dl);
    let qs = quads(&dl);
    // Children are scissored to the scroll rect and carry the edge fade.
    assert!(
        qs.iter().any(|q| q.0
            == Some(ScissorRect {
                x: 0,
                y: 0,
                w: 160,
                h: 100
            })),
        "scissor"
    );
    assert!(
        qs.iter().any(|q| q.1.is_some_and(|f| f.widths[3] > 0.0)),
        "bottom edge fade on children when overflow exists below"
    );
    assert!(
        qs.iter()
            .all(|q| q.1.is_none_or(|f| f.widths[2].abs() < EPS)),
        "no top edge fade at scroll_y == 0"
    );

    // Wheel scroll registers the offset.
    frame.dispatch_event(
        &InputEvent::Scroll {
            x: 30.0,
            y: 30.0,
            delta_y: 60.0,
        },
        &mut interaction,
    );
    assert!((interaction.scroll_offset(NodeKey::named("sa")) - 60.0).abs() < EPS);

    // Hover inside → scroll_hovered → thumb springs toward the active width.
    frame.dispatch_event(
        &InputEvent::PointerMove { x: 30.0, y: 30.0 },
        &mut interaction,
    );
    assert!(interaction.is_scroll_hovered(NodeKey::named("sa")));

    anim.begin_frame(t0 + Duration::from_millis(16), false);
    scroll_frame(&interaction, &mut anim, &theme, &mut text, &mut dl);
    let scrolled_qs = quads(&dl);
    assert!(
        scrolled_qs
            .iter()
            .any(|q| q.1.is_some_and(|f| f.widths[2] > 0.0)),
        "top edge fade activates once scrolled down"
    );
    anim.begin_frame(t0 + Duration::from_millis(64), false);
    scroll_frame(&interaction, &mut anim, &theme, &mut text, &mut dl);
    let w_mid = quads(&dl).last().unwrap().2.dst[2];
    assert!(
        w_mid > THUMB && w_mid < THUMB_ACTIVE,
        "thumb widening mid-flight: {w_mid}"
    );

    anim.begin_frame(t0 + Duration::from_millis(600), false);
    scroll_frame(&interaction, &mut anim, &theme, &mut text, &mut dl);
    let thumb2 = quads(&dl).last().unwrap().2;
    assert!(
        (thumb2.dst[2] - THUMB_ACTIVE).abs() < 0.6,
        "hover thumb width: {}",
        thumb2.dst[2]
    );
    assert!(thumb2.fill[3] > 0.6, "hover alpha toward .75");

    // Off-screen rows are culled from the DrawList for smooth scrolling.
    let visible_white: Vec<_> = quads(&dl)
        .into_iter()
        .filter(|q| q.2.fill.iter().all(|c| *c > 0.99))
        .collect();
    assert!(
        !visible_white.is_empty() && visible_white.len() < 8,
        "only viewport-visible white children are emitted (got {})",
        visible_white.len()
    );
    assert!(
        visible_white
            .iter()
            .all(|q| (q.2.dst[3] - 40.0).abs() < EPS),
        "visible children keep their full 40px intrinsic height without flex-shrink"
    );
}

#[test]
fn scroll_area_thumb_respects_reduce_motion() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let mut anim = Animator::new();
    let theme = Theme::dark();
    let t0 = Instant::now();

    anim.begin_frame(t0, true);
    scroll_frame(&interaction, &mut anim, &theme, &mut text, &mut dl);
    assert!((quads(&dl).last().unwrap().2.dst[2] - THUMB).abs() < EPS);

    // Hover under reduce_motion: 120ms fade completes deterministically.
    interaction.scroll_hovered = Some(NodeKey::named("sa"));
    anim.begin_frame(t0 + Duration::from_millis(200), true);
    scroll_frame(&interaction, &mut anim, &theme, &mut text, &mut dl);
    anim.begin_frame(t0 + Duration::from_millis(400), true);
    scroll_frame(&interaction, &mut anim, &theme, &mut text, &mut dl);
    let w = quads(&dl).last().unwrap().2.dst[2];
    assert!(
        (w - THUMB_ACTIVE).abs() < EPS,
        "reduce_motion fade reaches the active width: {w}"
    );
}

// ── table ─────────────────────────────────────────────────────────────────────

#[test]
fn a_table_dispatches_sort_and_row_selection() {
    let mut text = TextEngine::new();
    let mut dl = DrawList::default();
    let mut interaction = InteractionState::default();
    let theme = Theme::dark();
    let figure = |w| box_().w(w).h(10.0).bg(Rgba::WHITE);
    let header = table_header::<Msg>(
        &theme,
        Density::Default,
        vec![
            TableColumn {
                label: "Name".into(),
                ..TableColumn::default()
            },
            TableColumn {
                label: "CPU".into(),
                width: Some(80.0),
                sorted: Some(SortDir::Descending),
                total: Some("12%".into()),
                on_click: Some(ClickHandler::new(|| Msg::Action("sort"))),
            },
        ],
    );
    let picked = table_row(
        triton_kit::TableRow {
            key: ("row").into(),
            density: Density::Default,
            selected: true,
        },
        &theme,
        Some(ClickHandler::new(|| Msg::Action("pick"))),
        vec![(figure(40.0), None), (figure(20.0), Some(80.0))],
    );
    let frame = paint(
        col().w(300.0).child(header).child(picked),
        (300.0, 200.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );

    let click = |x: f32, y: f32, interaction: &mut InteractionState| {
        frame.dispatch_event(&InputEvent::PointerDown { x, y, button: 272 }, interaction);
        frame
            .dispatch_event(&InputEvent::PointerUp { x, y, button: 272 }, interaction)
            .0
    };
    assert_eq!(
        click(260.0, 10.0, &mut interaction),
        vec![Msg::Action("sort")]
    );
    assert_eq!(
        click(100.0, metric::table::HEADER + 5.0, &mut interaction),
        vec![Msg::Action("pick")]
    );
}

// ── loading_state ─────────────────────────────────────────────────────────────

#[test]
fn a_loading_state_turns_its_ring_until_what_it_waits_for_comes() {
    let theme = Theme::dark();
    let interaction = InteractionState::default();
    let mut text = TextEngine::new();
    let mut anim = Animator::new();
    anim.begin_frame(Instant::now(), false);
    let mut dl = DrawList::default();
    paint(
        col()
            .w(300.0)
            .h(200.0)
            .child(loading_state::<Msg>("Reading…", &theme, &mut anim)),
        (300.0, 200.0),
        1.0,
        &interaction,
        &mut text,
        &mut dl,
    );
    assert!(anim.is_animating(), "the ring asks for the next frame");
    assert!(glyph_count(&dl) > 0, "the label is drawn");
}
