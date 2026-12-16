//! Keyboard focus graph, Tab/Shift+Tab traversal, modal focus trapping with
//! automatic focus restoration, `:focus-visible`, and declarative shortcuts.

use super::{ClickHandler, Key, LocalClickHandler, LocalEventCtx, Modifiers, NodeKey};
use crate::style::Rect;

/// A focusable node collected in visual/tree order during paint.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FocusNode {
    pub key: NodeKey,
    pub rect: Rect,
    pub scope: Option<NodeKey>,
    pub trap: Option<NodeKey>,
}

/// Declarative keyboard shortcut (e.g. `Ctrl+K`, `Ctrl+Shift+Z`, `Esc`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Shortcut {
    pub key: Key,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub logo: bool,
}

impl Shortcut {
    pub const fn plain(key: Key) -> Self {
        Self {
            key,
            ctrl: false,
            alt: false,
            shift: false,
            logo: false,
        }
    }

    pub const fn ctrl(key: Key) -> Self {
        Self {
            key,
            ctrl: true,
            alt: false,
            shift: false,
            logo: false,
        }
    }

    pub const fn ctrl_shift(key: Key) -> Self {
        Self {
            key,
            ctrl: true,
            alt: false,
            shift: true,
            logo: false,
        }
    }

    pub const fn alt(key: Key) -> Self {
        Self {
            key,
            ctrl: false,
            alt: true,
            shift: false,
            logo: false,
        }
    }

    /// Whether this shortcut matches a pressed `key` and active `modifiers`.
    pub fn matches(&self, key: Key, modifiers: Modifiers) -> bool {
        let key_eq = match (self.key, key) {
            (Key::Char(a), Key::Char(b)) => a.eq_ignore_ascii_case(&b),
            (a, b) => a == b,
        };
        key_eq
            && self.ctrl == modifiers.ctrl
            && self.alt == modifiers.alt
            && self.shift == modifiers.shift
            && self.logo == modifiers.logo
    }

    /// Human-readable label for menus and tooltips (e.g. `"Ctrl+K"`, `"Esc"`).
    pub fn display_label(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.ctrl {
            parts.push("Ctrl".into());
        }
        if self.alt {
            parts.push("Alt".into());
        }
        if self.shift {
            parts.push("Shift".into());
        }
        if self.logo {
            parts.push("Super".into());
        }
        let key_name = match self.key {
            Key::Char(c) => c.to_ascii_uppercase().to_string(),
            Key::Escape => "Esc".into(),
            Key::Enter => "Enter".into(),
            Key::BackSpace => "Backspace".into(),
            Key::Delete => "Del".into(),
            Key::Tab => "Tab".into(),
            Key::Up => "↑".into(),
            Key::Down => "↓".into(),
            Key::Left => "←".into(),
            Key::Right => "→".into(),
            Key::Home => "Home".into(),
            Key::End => "End".into(),
            Key::PageUp => "PgUp".into(),
            Key::PageDown => "PgDn".into(),
            Key::Space => "Space".into(),
            other => format!("{other:?}"),
        };
        parts.push(key_name);
        parts.join("+")
    }
}

/// Declarative shortcut binding attached to an [`super::Element`] and recorded
/// on [`super::BuiltFrame`].
pub struct ShortcutBinding<M> {
    pub shortcut: Shortcut,
    pub scope: Option<NodeKey>,
    pub trap: Option<NodeKey>,
    pub on_trigger: Option<ClickHandler<M>>,
    pub on_trigger_local: Option<LocalClickHandler>,
}

impl<M> std::fmt::Debug for ShortcutBinding<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShortcutBinding")
            .field("shortcut", &self.shortcut)
            .field("scope", &self.scope)
            .field("trap", &self.trap)
            .field("on_trigger", &self.on_trigger.is_some())
            .field("on_trigger_local", &self.on_trigger_local.is_some())
            .finish()
    }
}

impl<M> ShortcutBinding<M> {
    pub(crate) fn fire(&self, cx: &mut LocalEventCtx<'_>, msgs: &mut Vec<M>) {
        if let Some(local) = &self.on_trigger_local {
            local(cx);
            cx.dirty = true;
        }
        if let Some(handler) = &self.on_trigger {
            msgs.push(handler.call());
            cx.dirty = true;
        }
    }
}
