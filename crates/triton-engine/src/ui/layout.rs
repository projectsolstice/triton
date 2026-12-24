//! Taffy layout: text measurement and the retained per-surface layout tree.

use crate::anim::Animator;
use taffy::LayoutOutput;
use taffy::prelude::*;

use std::cell::RefCell;

use super::overlay::{
    ActiveOverlay, OverlayAnchor, PendingOverlay, detect_popup_overflow, place_overlay,
};
use super::paint::{Inherited, PaintCtx, paint_node};
use super::{
    BuiltFrame, Element, ElementContent, HitEntry, InteractionState, NodeKey, ScrollbarStyle,
};
use crate::gpu::{DrawList, KIND_FILL, QuadInstance};
use crate::image::ImageStore;
use crate::style::{FontSpec, Rect};
use crate::text::TextEngine;

/// Retained per-surface Taffy layout tree.
///
/// Each frame the freshly built [`Element`] tree is reconciled against the
/// previous frame's Taffy nodes by child position: unchanged styles and text
/// keep their nodes (and Taffy's per-node layout cache), so frames where only
/// paint state changed (hover colors, scroll offsets, transforms, springs
/// driving opacity) skip layout almost entirely, and a size change only
/// re-solves the dirty ancestor chain.
pub struct LayoutTree {
    tree: TaffyTree<TextMeasureContext>,
    root: Option<NodeId>,
    /// Reused child-id stack for reconciliation (no per-container allocation).
    scratch: Vec<NodeId>,

    /// Record [`crate::ui::NodeInfo`] semantic snapshots during paint (headless
    /// inspection / tests). The live Wayland runtime turns this off so a frame
    /// allocates no per-node key paths or text copies.
    pub record_nodes: bool,
}

impl std::fmt::Debug for LayoutTree {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LayoutTree")
            .field("nodes", &self.tree.total_node_count())
            .field("record_nodes", &self.record_nodes)
            .finish_non_exhaustive()
    }
}

impl Default for LayoutTree {
    fn default() -> Self {
        Self::new()
    }
}

impl LayoutTree {
    /// An empty retained tree that records semantic node snapshots.
    pub fn new() -> Self {
        Self {
            tree: TaffyTree::new(),
            root: None,
            scratch: Vec::new(),

            record_nodes: true,
        }
    }

    /// Builder: skip [`crate::ui::NodeInfo`] recording (the live runtime's setting).
    #[must_use]
    pub fn without_node_records(mut self) -> Self {
        self.record_nodes = false;
        self
    }

    /// Forget every retained node and cached text measurement, so the next
    /// frame lays out from scratch (the fonts behind the measurements changed).
    pub fn invalidate(&mut self) {
        self.tree.clear();
        self.root = None;
    }

    /// Number of live Taffy nodes held across frames.
    pub fn node_count(&self) -> usize {
        self.tree.total_node_count()
    }

    /// Reconcile the view and solve only the dirty parts of the tree.
    fn solve<M>(
        &mut self,
        root: &Element<M>,
        available: (Option<f32>, Option<f32>),
        text: &mut TextEngine,
    ) -> NodeId {
        let avail = Size {
            width: available
                .0
                .map_or(AvailableSpace::MaxContent, AvailableSpace::Definite),
            height: available
                .1
                .map_or(AvailableSpace::MaxContent, AvailableSpace::Definite),
        };
        let mut pass = Reconcile {
            ids: std::mem::take(&mut self.scratch),
            position_changes: 0,
        };
        let root_id = reconcile(&mut self.tree, self.root, root, &mut pass);
        self.scratch = pass.ids;
        self.root = Some(root_id);
        compute(&mut self.tree, root_id, avail, text);
        root_id
    }

    /// Natural logical size of `root` (see [`measure_tree`]).
    pub fn measure<M>(
        &mut self,
        root: &Element<M>,
        max_space: (Option<f32>, Option<f32>),
        text: &mut TextEngine,
    ) -> (f32, f32) {
        let root_id = self.solve(root, max_space, text);
        let layout = self.tree.layout(root_id).expect("root layout");
        (layout.size.width, layout.size.height)
    }

    /// Lay out and paint `root` into `draw_list` (see [`layout_and_paint`]).
    /// Hover and press fills and the press scale ease through `anim`, the
    /// surface's animator.
    pub fn layout_and_paint<M>(
        &mut self,
        root: Element<M>,
        available: (Option<f32>, Option<f32>),
        ctx: &mut crate::ViewContext<'_>,
        draw_list: &mut DrawList,
    ) -> BuiltFrame<M> {
        let scale = ctx.scale;
        let interaction = ctx.interaction;
        let anim = &mut *ctx.anim;
        let text = &mut *ctx.text;
        let images = ctx.images;
        draw_list.clear();
        let root_id = self.solve(&root, available, text);
        let root_layout = self.tree.layout(root_id).expect("root layout");
        let mut frame = BuiltFrame {
            content_size: (root_layout.size.width, root_layout.size.height),
            ..BuiltFrame::default()
        };
        let mut pending_overlays: Vec<PendingOverlay<M>> = Vec::new();
        {
            let mut cx = PaintCtx {
                tree: &self.tree,
                scale,
                interaction,
                anim,
                text,
                images,
                scratch_glyphs: Vec::new(),
                key_path: Vec::new(),
                record_nodes: self.record_nodes,
            };
            paint_node(
                &mut cx,
                root_id,
                root,
                Inherited::ROOT,
                draw_list,
                &mut frame,
                &mut pending_overlays,
            );
        }

        // Pass 2: measure, anchor, flip/clamp, and paint portal overlays on top
        // of the main tree using a globally layer-ordered worklist so nested
        // overlays can never paint above a higher layer (e.g. a nested popover
        // never paints above a modal or tooltip).
        let viewport = Rect::new(
            0.0,
            0.0,
            available.0.unwrap_or(frame.content_size.0).max(1.0),
            available.1.unwrap_or(frame.content_size.1).max(1.0),
        );
        const MAX_OVERLAYS_PER_FRAME: usize = 64;
        let mut painted_overlays = 0usize;
        while !pending_overlays.is_empty() {
            if painted_overlays >= MAX_OVERLAYS_PER_FRAME {
                tracing::warn!(
                    remaining = pending_overlays.len(),
                    "overlay limit ({MAX_OVERLAYS_PER_FRAME}) reached; dropping remaining nested overlays"
                );
                break;
            }
            // Pick the earliest pending overlay with the lowest OverlayLayer.
            let next_idx = pending_overlays
                .iter()
                .enumerate()
                .min_by_key(|&(idx, ov)| (ov.spec.layer, idx))
                .map(|(idx, _)| idx)
                .unwrap_or(0);
            let ov = pending_overlays.remove(next_idx);
            painted_overlays += 1;

            if let Some(scrim) = ov.spec.backdrop {
                draw_list.push_quad(
                    None,
                    QuadInstance {
                        dst: [
                            viewport.x * scale,
                            viewport.y * scale,
                            viewport.w * scale,
                            viewport.h * scale,
                        ],
                        radii: [0.0; 4],
                        fill: scrim.to_array(),
                        border: [0.0; 4],
                        misc: [KIND_FILL, 0.0, 0.0, 1.0],
                        xf: [0.0; 4],
                    },
                );
                frame.hits.push(HitEntry {
                    key: None,
                    rect: viewport,
                    rotation: 0.0,
                    clip: None,
                    pointer_events: true,
                    scrollable: false,
                    scrollable_x: false,
                    scrollbar: ScrollbarStyle::default(),
                    scroll_ancestor: None,
                    input_opaque: true,
                    viewport_size: (viewport.w, viewport.h),
                    content_height: viewport.h,
                    content_width: viewport.w,
                    focusable: false,
                    focus_scope: None,
                    focus_trap: None,
                    hoverable: false,
                    track_pointer: false,
                    cursor: None,
                    on_click: None,
                    on_click_local: None,
                    on_click_action: None,
                    on_pointer_down_local: None,
                    on_secondary_click: None,
                    on_secondary_click_local: None,
                    on_middle_click: None,
                    on_back_click: None,
                    on_drag_gesture: None,
                    on_drag_local: None,
                    on_key: None,
                    on_key_local: None,
                    on_key_action: None,
                    on_surface_key: None,
                    on_hover: None,
                    on_hover_local: None,
                    on_scroll: None,
                });
            }

            let margin = match ov.spec.anchor {
                OverlayAnchor::Trigger {
                    viewport_margin, ..
                }
                | OverlayAnchor::ViewportCenter { viewport_margin }
                | OverlayAnchor::Point {
                    viewport_margin, ..
                } => viewport_margin,
                OverlayAnchor::Viewport { margin, .. } => margin,
            };
            let max_w = (viewport.w - margin * 2.0).max(1.0);
            let max_h = (viewport.h - margin * 2.0).max(1.0);
            let max_avail = (Some(max_w), Some(max_h));
            let mut ov_tree = LayoutTree {
                tree: TaffyTree::new(),
                root: None,
                scratch: Vec::new(),
                record_nodes: self.record_nodes,
            };
            let ov_root_id = ov_tree.solve(&ov.spec.content, max_avail, text);
            let ov_layout = ov_tree
                .tree
                .layout(ov_root_id)
                .expect("overlay root layout");
            let natural = (ov_layout.size.width, ov_layout.size.height);
            if ov.spec.allow_popup_overflow
                && let Some(promo) = detect_popup_overflow(
                    ov.spec.anchor,
                    ov.trigger_rect,
                    natural,
                    viewport,
                    ov.spec.layer,
                    ov.trigger_key,
                )
            {
                frame.overflowing_popups.push(promo);
            }
            let measured = (natural.0.min(max_w), natural.1.min(max_h));
            let placed = place_overlay(ov.spec.anchor, ov.trigger_rect, measured, viewport);

            let trap_key = if ov.spec.focus_trap {
                let k =
                    ov.spec.content.key.or(ov.trigger_key).unwrap_or_else(|| {
                        NodeKey::from_pair("__overlay_trap", frame.overlays.len())
                    });
                if !frame.focus_traps.contains(&k) {
                    frame.focus_traps.push(k);
                    frame.trap_triggers.push((k, ov.trigger_key));
                }
                Some(k)
            } else {
                None
            };

            let viewport_clip = Rect::new(viewport.x + margin, viewport.y + margin, max_w, max_h);
            {
                let mut ov_cx = PaintCtx {
                    tree: &ov_tree.tree,
                    scale,
                    interaction,
                    anim,
                    text,
                    images,
                    scratch_glyphs: Vec::new(),
                    key_path: Vec::new(),
                    record_nodes: self.record_nodes,
                };
                paint_node(
                    &mut ov_cx,
                    ov_root_id,
                    ov.spec.content,
                    Inherited {
                        origin: (placed.x, placed.y),
                        clip: Some(viewport_clip),
                        focus_trap: trap_key,
                        ..Inherited::ROOT
                    },
                    draw_list,
                    &mut frame,
                    &mut pending_overlays,
                );
            }

            frame.overlays.push(ActiveOverlay {
                rect: placed,
                trigger_rect: ov.trigger_rect,
                trigger_key: ov.trigger_key,
                layer: ov.spec.layer,
                focus_trap: ov.spec.focus_trap,
                dismiss: ov.spec.dismiss,
            });
        }

        draw_list.coalesce();
        frame
    }
}

const MAX_MEASURE_TREES: usize = 32;

struct MeasureEntry {
    key: Option<NodeKey>,
    font_epoch: u64,
    last_use: u64,
    tree: LayoutTree,
}

#[derive(Default)]
struct MeasureCache {
    entries: Vec<MeasureEntry>,
    clock: u64,
}

impl MeasureCache {
    fn measure<M>(
        &mut self,
        key: Option<NodeKey>,
        root: &Element<M>,
        max_space: (Option<f32>, Option<f32>),
        text: &mut TextEngine,
    ) -> (f32, f32) {
        self.clock = self.clock.wrapping_add(1);
        let now = self.clock;
        let epoch = text.font_epoch();
        if let Some(entry) = self.entries.iter_mut().find(|e| e.key == key) {
            entry.last_use = now;
            if entry.font_epoch != epoch {
                entry.tree.invalidate();
                entry.font_epoch = epoch;
            }
            return entry.tree.measure(root, max_space, text);
        }
        let mut tree = if self.entries.len() >= MAX_MEASURE_TREES {
            let victim = self
                .entries
                .iter()
                .enumerate()
                .min_by_key(|(_, e)| e.last_use)
                .map_or(0, |(i, _)| i);
            let mut old = self.entries.swap_remove(victim).tree;
            old.invalidate();
            old
        } else {
            LayoutTree::new().without_node_records()
        };
        let size = tree.measure(root, max_space, text);
        self.entries.push(MeasureEntry {
            key,
            font_epoch: epoch,
            last_use: now,
            tree,
        });
        size
    }
}

thread_local! {
    static MEASURE_CACHE: RefCell<MeasureCache> = RefCell::new(MeasureCache::default());
}

fn measure_cached<M>(
    key: Option<NodeKey>,
    root: &Element<M>,
    max_space: (Option<f32>, Option<f32>),
    text: &mut TextEngine,
) -> (f32, f32) {
    MEASURE_CACHE.with(|cache| {
        if let Ok(mut cache) = cache.try_borrow_mut() {
            cache.measure(key, root, max_space, text)
        } else {
            LayoutTree::new().measure(root, max_space, text)
        }
    })
}

/// Measure the natural logical size of `root` using Taffy + `TextEngine`,
/// without emitting GPU commands. Reuses a thread-local retained [`LayoutTree`]
/// keyed by `root.key` so repeated measurements across animation frames hit
/// Taffy's layout cache without allocating a fresh tree.
pub fn measure_tree<M>(
    root: &Element<M>,
    max_space: (Option<f32>, Option<f32>),
    text: &mut TextEngine,
) -> (f32, f32) {
    measure_cached(root.key, root, max_space, text)
}

/// Like [`measure_tree`], retaining a dedicated [`LayoutTree`] slot under
/// `key` even when `root` itself has no `NodeKey` (e.g. per-card measurement
/// inside a reflow stack or popout frame).
pub fn measure_tree_keyed<M>(
    key: NodeKey,
    root: &Element<M>,
    max_space: (Option<f32>, Option<f32>),
    text: &mut TextEngine,
) -> (f32, f32) {
    measure_cached(Some(key), root, max_space, text)
}

/// Layout and paint `root` into `draw_list`, returning a [`BuiltFrame`] with
/// blur regions, input regions, and interactive hit targets.
///
/// One-shot convenience over a throwaway [`LayoutTree`]; long-lived surfaces
/// keep a [`LayoutTree`] so unchanged subtrees reuse last frame's layout.
///
/// `images` is the CPU-side [`ImageStore`]; image elements resolve source
/// pixel dimensions from it for `Cover`/`Contain`/`Fill` fitting.
pub fn layout_and_paint<M>(
    root: Element<M>,
    available: (Option<f32>, Option<f32>),
    scale: f32,
    interaction: &InteractionState,
    text: &mut TextEngine,
    images: &ImageStore,
    draw_list: &mut DrawList,
) -> BuiltFrame<M> {
    // A fresh animator: hover and press show at once.
    LayoutTree::new().layout_and_paint(
        root,
        available,
        &mut crate::ViewContext {
            now: std::time::Instant::now(),
            logical_size: (
                available.0.unwrap_or_default() as u32,
                available.1.unwrap_or_default() as u32,
            ),
            scale,
            window_focused: true,
            window_tiled: false,
            window_fullscreen: false,
            window_maximized: false,
            interaction,
            state: &mut super::WidgetStateStore::new(),
            scope: None,
            anim: &mut Animator::new(),
            text,
            images,
        },
        draw_list,
    )
}

pub(super) struct TextMeasureContext {
    text: String,
    font: FontSpec,
    wrap: bool,
    /// Width-independent natural size of a non-wrapping run, memoized for the
    /// node so Taffy's repeated measure passes (and later frames) skip shaping.
    natural: Option<Size<f32>>,
}

impl TextMeasureContext {
    fn new(text: &str, font: &FontSpec, wrap: bool) -> Self {
        Self {
            text: text.to_owned(),
            font: *font,
            wrap,
            natural: None,
        }
    }
}

fn compute(
    tree: &mut TaffyTree<TextMeasureContext>,
    root: NodeId,
    avail: Size<AvailableSpace>,
    text: &mut TextEngine,
) {
    let _ = tree.compute_layout_with_measure(root, avail, |inputs, _node_id, ctx, style| {
        measure_leaf(inputs, ctx, style, text)
    });
}

/// State threaded through one [`reconcile`] pass.
struct Reconcile {
    /// Shared child-id stack (no per-container allocation).
    ids: Vec<NodeId>,
    /// An absolutely placed node was removed, or a node moved in or out of
    /// absolute placement (see [`LayoutTree::solve`]).
    position_changes: usize,
}

/// Layout-relevant leaf kind of an element; a node is reused only when the
/// kind matches (text leaves carry a measure context, containers children).
#[derive(Clone, Copy, PartialEq, Eq)]
enum LeafKind {
    Container,
    Text,
    Leaf,
}

fn leaf_kind<M>(elem: &Element<M>) -> LeafKind {
    match elem.content {
        ElementContent::Container => LeafKind::Container,
        ElementContent::Text { .. } => LeafKind::Text,
        _ => LeafKind::Leaf,
    }
}

fn node_kind(tree: &TaffyTree<TextMeasureContext>, node: NodeId) -> LeafKind {
    if tree.get_node_context(node).is_some() {
        LeafKind::Text
    } else if tree.child_count(node) > 0 {
        LeafKind::Container
    } else {
        // A childless node may be an empty container or a non-text leaf;
        // both are plain styled nodes, so either element kind can reuse it.
        LeafKind::Leaf
    }
}

/// Reconcile `elem` against the retained node `existing` (if any), returning
/// the node id that now represents it. Taffy marks a node and its ancestors
/// dirty only when its style, measure context or child list actually changed.
fn reconcile<M>(
    tree: &mut TaffyTree<TextMeasureContext>,
    existing: Option<NodeId>,
    elem: &Element<M>,
    pass: &mut Reconcile,
) -> NodeId {
    let before = pass.position_changes;
    let want = leaf_kind(elem);
    let reusable = existing.filter(|&n| {
        let have = node_kind(tree, n);
        have == want || (have == LeafKind::Leaf && want != LeafKind::Text)
    });
    let Some(node) = reusable else {
        if let Some(old) = existing {
            remove_subtree(tree, old, pass);
        }
        return build_fresh(tree, elem);
    };

    if let Ok(style) = tree.style(node)
        && *style != elem.layout
    {
        pass.position_changes += usize::from(style.position != elem.layout.position);
        let _ = tree.set_style(node, elem.layout.clone());
    }
    match &elem.content {
        ElementContent::Text {
            text, font, wrap, ..
        } => {
            let same = tree
                .get_node_context(node)
                .is_some_and(|c| c.text == *text && c.font == *font && c.wrap == *wrap);
            if !same {
                let _ =
                    tree.set_node_context(node, Some(TextMeasureContext::new(text, font, *wrap)));
            }
        }
        ElementContent::Container => {
            let old_count = tree.child_count(node);
            let new_count = elem.children.len();
            let mut changed = old_count != new_count;
            // Shared stack layout for this container: `[base, mid)` snapshots
            // the old children (removing a replaced child detaches it and would
            // shift live indices), `[mid, ..)` accumulates the new child ids.
            // Every recursive call restores the stack to its own base.
            let base = pass.ids.len();
            pass.ids
                .extend((0..old_count).filter_map(|i| tree.child_at_index(node, i).ok()));
            let mid = pass.ids.len();
            for (i, child) in elem.children.iter().enumerate() {
                let prev = pass.ids.get(base + i).copied().filter(|_| i < old_count);
                let id = reconcile(tree, prev, child, pass);
                changed |= prev != Some(id);
                pass.ids.push(id);
            }
            if changed {
                let _ = tree.set_children(node, &pass.ids[mid..]);
                for i in new_count..old_count {
                    let stale = pass.ids[base + i];
                    remove_subtree(tree, stale, pass);
                }
            }
            pass.ids.truncate(base);
        }
        _ => {
            // Non-text leaf reusing a node that previously held children.
            if tree.child_count(node) > 0 {
                let stale = tree.children(node).unwrap_or_default();
                let _ = tree.set_children(node, &[]);
                for s in stale {
                    remove_subtree(tree, s, pass);
                }
            }
        }
    }
    // Taffy can skip an empty or hidden containing block during layout,
    // leaving deleted absolute children in its rounding list. Replace just
    // that block, reattaching its live children with their caches intact.
    if pass.position_changes != before
        && tree.hoisted_children(node).is_ok_and(|ids| !ids.is_empty())
    {
        let children = tree.children(node).expect("retained container");
        tree.remove(node).expect("retained container");
        return tree
            .new_with_children(elem.layout.clone(), &children)
            .expect("new containing block");
    }
    node
}

fn build_fresh<M>(tree: &mut TaffyTree<TextMeasureContext>, elem: &Element<M>) -> NodeId {
    match &elem.content {
        ElementContent::Text {
            text, font, wrap, ..
        } => tree
            .new_leaf_with_context(
                elem.layout.clone(),
                TextMeasureContext::new(text, font, *wrap),
            )
            .expect("taffy text leaf"),
        ElementContent::Container => {
            let child_ids: Vec<NodeId> =
                elem.children.iter().map(|c| build_fresh(tree, c)).collect();
            tree.new_with_children(elem.layout.clone(), &child_ids)
                .expect("taffy container")
        }
        _ => tree.new_leaf(elem.layout.clone()).expect("taffy leaf"),
    }
}

fn remove_subtree(tree: &mut TaffyTree<TextMeasureContext>, node: NodeId, pass: &mut Reconcile) {
    let mut stack = vec![node];
    while let Some(n) = stack.pop() {
        if let Ok(children) = tree.children(n) {
            stack.extend(children);
        }
        pass.position_changes += usize::from(
            tree.style(n)
                .is_ok_and(|s| s.position == Position::Absolute),
        );
        let _ = tree.remove(n);
    }
}

fn measure_leaf(
    inputs: taffy::LayoutInput,
    ctx: Option<&mut TextMeasureContext>,
    style: &Style,
    text: &mut TextEngine,
) -> LayoutOutput {
    let Some(ctx) = ctx else {
        return taffy::compute_leaf_layout(inputs, style, |_, _| 0.0, |_, _| Size::ZERO);
    };
    taffy::compute_leaf_layout(
        inputs,
        style,
        |_, _| 0.0,
        |known, avail| {
            let m = if ctx.wrap {
                let max_w = known.width.or(match avail.width {
                    AvailableSpace::Definite(w) => Some(w),
                    AvailableSpace::MinContent => Some(0.0),
                    AvailableSpace::MaxContent => None,
                });
                let m = text.measure(&ctx.text, &ctx.font, max_w);
                Size {
                    width: m.width.ceil(),
                    height: m.height.ceil(),
                }
            } else {
                // A non-wrapping run is shaped unconstrained (exactly as paint
                // draws it), so its natural size never depends on the space.
                *ctx.natural.get_or_insert_with(|| {
                    let m = text.measure(&ctx.text, &ctx.font, None);
                    Size {
                        width: m.width.ceil(),
                        height: m.height.ceil(),
                    }
                })
            };
            Size {
                width: known.width.unwrap_or(m.width),
                height: known.height.unwrap_or(m.height),
            }
        },
    )
}
