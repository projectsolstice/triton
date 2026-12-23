//! Managed `Material::Thick` modal dialogs over the engine portal with focus
//! trap, `Esc` dismissal, and enforced accent restraint.

use crate::surface::{DialogCard, dialog_card};
use crate::{Button, ButtonTone, Theme, button};
use triton_design::icon::Icon;
use triton_engine::ViewContext;
use triton_engine::ui::{ClickHandler, Element, NodeKey, OverlaySpec};

/// One action button in an [`AlertDialog`].
#[derive(Debug)]
pub struct AlertAction<M> {
    pub key: NodeKey,
    pub label: String,
    pub tone: ButtonTone,
    pub on_click: ClickHandler<M>,
}

impl<M> AlertAction<M> {
    pub fn cancel(
        key: impl Into<NodeKey>,
        label: impl Into<String>,
        on_click: impl Into<ClickHandler<M>>,
    ) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            tone: ButtonTone::Tonal,
            on_click: on_click.into(),
        }
    }

    pub fn primary(
        key: impl Into<NodeKey>,
        label: impl Into<String>,
        on_click: impl Into<ClickHandler<M>>,
    ) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            tone: ButtonTone::Filled,
            on_click: on_click.into(),
        }
    }

    pub fn destructive(
        key: impl Into<NodeKey>,
        label: impl Into<String>,
        on_click: impl Into<ClickHandler<M>>,
    ) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            tone: ButtonTone::Destructive,
            on_click: on_click.into(),
        }
    }
}

/// Libadwaita-class `AdwAlertDialog` rendered via the engine's `OverlayLayer::Modal`
/// portal (`Material::Thick` card, scrim, focus trap, `Esc` dismiss, and
/// enforced accent restraint).
#[derive(Debug)]
pub struct AlertDialog<M> {
    pub key: NodeKey,
    pub icon: Option<Icon>,
    pub title: String,
    pub body: Option<String>,
    pub content: Vec<Element<M>>,
    pub actions: Vec<AlertAction<M>>,
    pub width: Option<f32>,
    pub dismiss_on_outside_click: bool,
    pub on_dismiss: Option<ClickHandler<M>>,
}

impl<M> AlertDialog<M> {
    pub fn new(key: impl Into<NodeKey>, title: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            icon: None,
            title: title.into(),
            body: None,
            content: Vec::new(),
            actions: Vec::new(),
            width: None,
            dismiss_on_outside_click: true,
            on_dismiss: None,
        }
    }

    #[must_use]
    pub fn icon(mut self, glyph: Icon) -> Self {
        self.icon = Some(glyph);
        self
    }

    #[must_use]
    pub fn body(mut self, body: impl Into<String>) -> Self {
        self.body = Some(body.into());
        self
    }

    #[must_use]
    pub fn content(mut self, el: Element<M>) -> Self {
        self.content.push(el);
        self
    }

    #[must_use]
    pub fn action(mut self, action: AlertAction<M>) -> Self {
        self.actions.push(action);
        self
    }

    #[must_use]
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    #[must_use]
    pub fn dismiss_on_outside_click(mut self, yes: bool) -> Self {
        self.dismiss_on_outside_click = yes;
        self
    }

    #[must_use]
    pub fn on_dismiss(mut self, handler: impl Into<ClickHandler<M>>) -> Self {
        self.on_dismiss = Some(handler.into());
        self
    }
}

/// Attach a managed [`AlertDialog`] to `host` via the engine's modal overlay
/// portal (`OverlaySpec::modal`: `Material::Thick`, scrim, focus trap, `Esc`
/// dismiss). Enforces at most one `ButtonTone::Filled` button per dialog.
pub fn with_alert_dialog<M: 'static>(
    host: Element<M>,
    open: bool,
    spec: AlertDialog<M>,
    theme: &Theme,
    ctx: &mut ViewContext<'_>,
) -> Element<M> {
    let dialog_key = spec.key;
    let host_key = host.key.unwrap_or_else(|| dialog_key.child("alert-host"));
    let state_key = host_key.child(dialog_key);
    if !open {
        ctx.state::<AlertDialogLocalState>(state_key).dismissed = false;
        return host;
    }
    crate::require_key(dialog_key, "alert_dialog");

    // Enforce HIG accent restraint: at most one Filled button per dialog.
    let mut seen_filled = false;
    let action_els: Vec<Element<M>> = spec
        .actions
        .into_iter()
        .map(|act| {
            let tone = if act.tone == ButtonTone::Filled {
                if seen_filled {
                    ButtonTone::Tonal
                } else {
                    seen_filled = true;
                    ButtonTone::Filled
                }
            } else {
                act.tone
            };
            button(
                theme,
                ctx.widgets(),
                Button {
                    key: act.key,
                    label: act.label,
                    tone,
                    on_click: Some(act.on_click),
                    ..Button::default()
                },
            )
        })
        .collect();

    let mut host = host;
    if host.key.is_none() {
        host = host.id(host_key);
    }
    let locally_dismissed =
        spec.on_dismiss.is_none() && ctx.state::<AlertDialogLocalState>(state_key).dismissed;
    if locally_dismissed {
        return host;
    }

    let card = dialog_card(
        theme,
        DialogCard {
            key: spec.key,
            icon: spec.icon,
            title: spec.title,
            body: spec.body,
            width: spec.width,
            content: spec.content,
            actions: action_els,
            ..DialogCard::default()
        },
    );

    let mut modal = OverlaySpec::modal(card)
        .dismiss_on_outside_click(spec.dismiss_on_outside_click)
        .dismiss_on_escape(true);
    if let Some(dismiss) = spec.on_dismiss {
        modal = modal.on_dismiss(dismiss);
    } else {
        modal = modal.on_dismiss_local(move |cx| {
            cx.state
                .get_or_default::<AlertDialogLocalState>(state_key)
                .dismissed = true;
            cx.mark_dirty();
        });
    }
    host.portal(modal)
}

#[derive(Debug, Default)]
struct AlertDialogLocalState {
    dismissed: bool,
}

/// Attach a custom modal card to `host` via the engine's modal overlay portal
/// (`OverlaySpec::modal` with focus trap and `Esc` dismiss).
pub fn with_dialog<M: 'static>(
    host: Element<M>,
    open: bool,
    content: Element<M>,
    on_dismiss: Option<ClickHandler<M>>,
) -> Element<M> {
    if !open {
        return host;
    }
    let mut modal = OverlaySpec::modal(content)
        .dismiss_on_outside_click(true)
        .dismiss_on_escape(true);
    if let Some(dismiss) = on_dismiss {
        modal = modal.on_dismiss(dismiss);
    }
    host.portal(modal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use triton_engine::ui::{InteractionState, LayoutTree, WidgetStateStore, box_};
    use triton_engine::{Animator, ImageStore, TextEngine};

    #[test]
    fn alert_dialog_reopens_after_local_dismiss_and_close() {
        let theme = Theme::dark();
        let mut text_engine = TextEngine::new();
        let mut anim = Animator::new();
        let mut state = WidgetStateStore::new();
        let interaction = InteractionState::default();
        let images = ImageStore::new();
        let mut layout = LayoutTree::new();
        let mut draw_list = triton_engine::draw::DrawList::default();
        let now = Instant::now();
        let host_key = NodeKey::named("test-host");
        let dialog_key = NodeKey::named("test-alert");

        let mut make_frame = |open: bool, state: &mut WidgetStateStore, layout: &mut LayoutTree| {
            let mut ctx = ViewContext {
                now,
                logical_size: (800, 600),
                scale: 1.0,
                window_focused: true,
                window_tiled: false,
                window_fullscreen: false,
                window_maximized: false,
                interaction: &interaction,
                state,
                scope: None,
                text: &mut text_engine,
                anim: &mut anim,
                images: &images,
            };
            let el = with_alert_dialog(
                box_().id(host_key).w_full().h_full(),
                open,
                AlertDialog::<()>::new(dialog_key, "Confirm action").body("Are you sure?"),
                &theme,
                &mut ctx,
            );
            layout.layout_and_paint(el, (Some(800.0), Some(600.0)), &mut ctx, &mut draw_list)
        };

        // 1. Open dialog: modal overlay is present.
        let frame = make_frame(true, &mut state, &mut layout);
        assert_eq!(frame.overlays.len(), 1);

        // 2. Simulate local dismiss (as triggered by Esc / outside click).
        let state_key = host_key.child(dialog_key);
        state
            .get_or_default::<AlertDialogLocalState>(state_key)
            .dismissed = true;
        let frame = make_frame(true, &mut state, &mut layout);
        assert_eq!(frame.overlays.len(), 0);

        // 3. Close dialog (`open = false`): clears local dismissed flag.
        let frame = make_frame(false, &mut state, &mut layout);
        assert_eq!(frame.overlays.len(), 0);
        assert!(
            !state
                .get_or_default::<AlertDialogLocalState>(state_key)
                .dismissed
        );

        // 4. Reopen dialog (`open = true`): modal overlay is present again.
        let frame = make_frame(true, &mut state, &mut layout);
        assert_eq!(frame.overlays.len(), 1);
    }
}
