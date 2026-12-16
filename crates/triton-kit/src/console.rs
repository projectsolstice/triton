//! Monospace scrollable log / serial console view (`console_view`).

use triton_design::shape::CORNER_SMOOTHING;
use triton_design::typography::TypeStyle;
use triton_engine::WidgetContext;
use triton_engine::style::Edges;
use triton_engine::ui::{Element, NodeKey, box_, col, row, text};

use crate::surface::{ScrollArea, ScrollAreaOptions, ScrollExtent, scroll_area};
use crate::{Theme, metric, require_key, unkeyed};

/// Visual severity of a single [`ConsoleLine`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConsoleLevel {
    #[default]
    Normal,
    Muted,
    Warning,
    Error,
}

/// One line rendered inside [`console_view`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsoleLine {
    pub text: String,
    pub level: ConsoleLevel,
}

impl ConsoleLine {
    /// Construct a line with an explicit [`ConsoleLevel`].
    pub fn new(text: impl Into<String>, level: ConsoleLevel) -> Self {
        Self {
            text: text.into(),
            level,
        }
    }

    /// Construct a normal-severity console line.
    pub fn normal(text: impl Into<String>) -> Self {
        Self::new(text, ConsoleLevel::Normal)
    }

    /// Construct a muted/secondary console line (e.g. timestamps or status banners).
    pub fn muted(text: impl Into<String>) -> Self {
        Self::new(text, ConsoleLevel::Muted)
    }

    /// Construct a warning console line.
    pub fn warning(text: impl Into<String>) -> Self {
        Self::new(text, ConsoleLevel::Warning)
    }

    /// Construct an error console line.
    pub fn error(text: impl Into<String>) -> Self {
        Self::new(text, ConsoleLevel::Error)
    }
}

impl From<String> for ConsoleLine {
    fn from(text: String) -> Self {
        Self::normal(text)
    }
}

impl From<&str> for ConsoleLine {
    fn from(text: &str) -> Self {
        Self::normal(text)
    }
}

/// Specification for [`console_view`].
#[derive(Debug)]
pub struct ConsoleView<'a> {
    pub key: NodeKey,
    /// Lines to display in order (oldest to newest).
    pub lines: &'a [ConsoleLine],
    /// Vertical sizing policy for the scroll container (defaults to [`ScrollExtent::Fill`]).
    pub extent: ScrollExtent,
    /// Show 1-based line numbers in a muted monospace gutter.
    pub line_numbers: bool,
    /// Placeholder shown when `lines` is empty.
    pub empty_text: Option<&'a str>,
    /// Maximum trailing lines rendered per frame (defaults to `1000`).
    pub max_lines: usize,
}

impl Default for ConsoleView<'_> {
    fn default() -> Self {
        Self {
            key: unkeyed(),
            lines: &[],
            extent: ScrollExtent::Fill,
            line_numbers: false,
            empty_text: None,
            max_lines: 1000,
        }
    }
}

impl ConsoleView<'_> {
    /// Key of the inner scroll container (for inspecting scroll offsets).
    pub fn scroll_key(key: NodeKey) -> NodeKey {
        key.child("scroll")
    }

    /// Key of the trailing sentinel element at the bottom of the log.
    /// Pass to `AppCommand::ScrollIntoView` to keep the view pinned to live output.
    pub fn tail_key(key: NodeKey) -> NodeKey {
        key.child("tail")
    }
}

/// Monospace scrollable log/console widget backed by `JetBrains Mono` (`TYPE.mono`)
/// and [`scroll_area`].
pub fn console_view<M>(spec: ConsoleView<'_>, theme: &Theme, ctx: WidgetContext<'_>) -> Element<M> {
    require_key(spec.key, "console_view");

    let start = spec.lines.len().saturating_sub(spec.max_lines);
    let visible = &spec.lines[start..];

    let mut rows: Vec<Element<M>> = Vec::with_capacity(visible.len().saturating_add(1));
    if visible.is_empty() {
        let placeholder = spec.empty_text.unwrap_or("No output yet.");
        rows.push(text(
            placeholder,
            TypeStyle::MONO,
            theme.scheme.on_surface_variant,
        ));
    } else {
        let gutter_digits = spec.lines.len().to_string().len().max(3);
        for (idx, line) in visible.iter().enumerate() {
            let color = match line.level {
                ConsoleLevel::Normal => theme.scheme.on_surface,
                ConsoleLevel::Muted => theme.scheme.on_surface_variant,
                ConsoleLevel::Warning => theme.scheme.tertiary,
                ConsoleLevel::Error => theme.scheme.error,
            };
            let display = if line.text.is_empty() {
                " "
            } else {
                line.text.as_str()
            };
            let content = text(display, TypeStyle::MONO, color).flex_1().min_w(0.0);

            if spec.line_numbers {
                let line_no = start + idx + 1;
                let num_text = format!("{line_no:>gutter_digits$}");
                rows.push(
                    row()
                        .w_full()
                        .gap(metric::console::GUTTER_GAP)
                        .child(text(
                            num_text,
                            TypeStyle::MONO,
                            theme
                                .scheme
                                .on_surface_variant
                                .with_alpha(metric::console::GUTTER_ALPHA),
                        ))
                        .child(content),
                );
            } else {
                rows.push(box_().w_full().child(content));
            }
        }
    }

    // Minimal tail sentinel so callers can pin to the bottom via ScrollIntoView.
    rows.push(
        box_()
            .id(ConsoleView::tail_key(spec.key))
            .w_full()
            .h(metric::console::SENTINEL),
    );

    let body = scroll_area(
        ScrollArea {
            key: ConsoleView::scroll_key(spec.key),
            extent: spec.extent,
            options: ScrollAreaOptions {
                padding: Edges::all(metric::console::PAD),
                ..ScrollAreaOptions::default()
            },
        },
        theme,
        ctx,
        rows,
    );

    let mut outer = col()
        .id(spec.key)
        .semantic_role("log")
        .semantic_label("Console output")
        .w_full()
        .bg(theme.scheme.surface_container_lowest)
        .border(
            metric::console::BORDER,
            theme
                .scheme
                .outline_variant
                .with_alpha(metric::console::BORDER_ALPHA),
        )
        .rounded(metric::console::RADIUS)
        .smoothing(CORNER_SMOOTHING)
        .child(body);
    if matches!(spec.extent, ScrollExtent::Fill) {
        outer = outer.flex_1().min_h(0.0);
    }
    outer
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use triton_engine::anim::Animator;
    use triton_engine::ui::{InteractionState, LayoutTree};
    use triton_engine::{TextEngine, WidgetContext};

    #[test]
    fn renders_lines_with_log_role_and_caps_max_lines() {
        let theme = Theme::dark();
        let lines = vec![
            ConsoleLine::muted("[0.000] Booting Linux..."),
            ConsoleLine::normal("systemd[1]: Reached target multi-user.target"),
            ConsoleLine::warning("virtiofs: mount pending"),
            ConsoleLine::error("kernel panic: test"),
        ];
        let mut anim = Animator::new();
        let interaction = InteractionState::default();
        let el: Element<()> = console_view(
            ConsoleView {
                key: NodeKey::named("serial-console"),
                lines: &lines,
                extent: ScrollExtent::Fixed(240.0),
                line_numbers: true,
                empty_text: None,
                max_lines: 2,
            },
            &theme,
            WidgetContext {
                interaction: &interaction,
                anim: &mut anim,
            },
        );

        let mut layout = LayoutTree::new();
        let mut text_engine = TextEngine::embedded_only();
        let images = triton_engine::ImageStore::new();
        let mut ctx = triton_engine::ViewContext {
            now: Instant::now(),
            logical_size: (600, 300),
            scale: 1.0,
            window_focused: true,
            window_tiled: false,
            window_fullscreen: false,
            window_maximized: false,
            interaction: &interaction,
            state: &mut triton_engine::WidgetStateStore::new(),
            scope: None,
            text: &mut text_engine,
            anim: &mut anim,
            images: &images,
        };
        let frame = layout.layout_and_paint(
            el,
            (Some(600.0), Some(300.0)),
            &mut ctx,
            &mut triton_engine::draw::DrawList::default(),
        );
        let json = frame.tree_json();
        assert!(json.contains("\"role\": \"log\""));
        assert!(json.contains("\"label\": \"Console output\""));
        assert!(json.contains("virtiofs: mount pending"));
        assert!(json.contains("kernel panic: test"));
        assert!(
            !json.contains("Booting Linux"),
            "max_lines=2 keeps trailing 2 lines"
        );
        assert!(
            frame
                .node_by_key(ConsoleView::tail_key(NodeKey::named("serial-console")))
                .is_some(),
            "tail sentinel is present for ScrollIntoView pinning"
        );
    }

    #[test]
    fn fill_extent_expands_outer_container_to_parent_drawer_height() {
        let theme = Theme::dark();
        let lines = vec![ConsoleLine::normal("boot ok")];
        let mut anim = Animator::new();
        let interaction = InteractionState::default();
        let console_key = NodeKey::named("drawer-console");
        let root: Element<()> = col().w(600.0).h(220.0).child(console_view(
            ConsoleView {
                key: console_key,
                lines: &lines,
                extent: ScrollExtent::Fill,
                ..ConsoleView::default()
            },
            &theme,
            WidgetContext {
                interaction: &interaction,
                anim: &mut anim,
            },
        ));
        let mut layout = LayoutTree::new();
        let mut text_engine = TextEngine::embedded_only();
        let images = triton_engine::ImageStore::new();
        let mut ctx = triton_engine::ViewContext {
            now: Instant::now(),
            logical_size: (600, 220),
            scale: 1.0,
            window_focused: true,
            window_tiled: false,
            window_fullscreen: false,
            window_maximized: false,
            interaction: &interaction,
            state: &mut triton_engine::WidgetStateStore::new(),
            scope: None,
            text: &mut text_engine,
            anim: &mut anim,
            images: &images,
        };
        let frame = layout.layout_and_paint(
            root,
            (Some(600.0), Some(220.0)),
            &mut ctx,
            &mut triton_engine::draw::DrawList::default(),
        );
        let node = frame.node_by_key(console_key).unwrap();
        assert!((node.rect.h - 220.0).abs() < 1.0);
    }

    #[test]
    fn kit_controls_emit_semantic_role_label_and_checked() {
        let theme = Theme::dark();
        let mut anim = Animator::new();
        let interaction = InteractionState::default();
        let root: Element<()> = col()
            .child(crate::button(
                &theme,
                WidgetContext {
                    interaction: &interaction,
                    anim: &mut anim,
                },
                crate::Button {
                    key: NodeKey::named("start-btn"),
                    label: "Start VM".into(),
                    ..crate::Button::default()
                },
            ))
            .child(crate::switch(
                crate::Switch {
                    key: NodeKey::named("net-switch"),
                    checked: true,
                    disabled: false,
                },
                &theme,
                WidgetContext {
                    interaction: &interaction,
                    anim: &mut anim,
                },
                || (),
            ));

        let mut layout = LayoutTree::new();
        let mut text_engine = TextEngine::embedded_only();
        let images = triton_engine::ImageStore::new();
        let mut ctx = triton_engine::ViewContext {
            now: Instant::now(),
            logical_size: (400, 200),
            scale: 1.0,
            window_focused: true,
            window_tiled: false,
            window_fullscreen: false,
            window_maximized: false,
            interaction: &interaction,
            state: &mut triton_engine::WidgetStateStore::new(),
            scope: None,
            text: &mut text_engine,
            anim: &mut anim,
            images: &images,
        };
        let frame = layout.layout_and_paint(
            root,
            (Some(400.0), Some(200.0)),
            &mut ctx,
            &mut triton_engine::draw::DrawList::default(),
        );
        let json = frame.tree_json();
        assert!(json.contains("\"role\": \"button\""));
        assert!(json.contains("\"label\": \"Start VM\""));
        assert!(json.contains("\"role\": \"switch\""));
        assert!(json.contains("\"checked\": true"));
    }
}
