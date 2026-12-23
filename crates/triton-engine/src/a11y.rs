//! Native AT-SPI accessibility bridge (Phase 5 · #120).
//!
//! Translates [`BuiltFrame`]'s semantic UI tree (`nodes`, `role`, `label`,
//! `checked`, `flags`, live keyboard focus) into an AT-SPI2-compatible
//! accessibility tree ([`A11yTree`]) and exposes it to Linux assistive
//! technologies (Orca, screen readers, desktop automation) over the AT-SPI
//! accessibility D-Bus (`org.a11y.Bus` / `org.a11y.atspi.*`).
//!
//! ## Zero-overhead idle guarantee
//! When no assistive technology is active (`org.a11y.Status.IsEnabled == false`
//! and `ScreenReaderEnabled == false`), [`A11yBridge::is_active()`] returns
//! `false` via a single relaxed atomic load: `LayoutTree::record_nodes` stays
//! `false`, no semantic nodes are allocated, no snapshots are diffed, and zero
//! D-Bus traffic occurs (preserving Triton's 0fps idle budget).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use crate::style::Rect;
use crate::ui::{BuiltFrame, NodeInfo, NodeKey, NodeKind};

/// Standard AT-SPI2 role identifiers (matching `AtspiRole` enum values).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum A11yRole {
    Unknown = 0,
    CheckBox = 7,
    ComboBox = 11,
    Dialog = 16,
    Frame = 23,
    Label = 29,
    List = 31,
    ListItem = 32,
    Menu = 33,
    MenuItem = 35,
    PageTab = 37,
    Panel = 39,
    PasswordText = 40,
    PushButton = 43,
    ScrollPane = 49,
    Slider = 52,
    SpinButton = 53,
    Text = 62,
    ToggleButton = 63,
    ToolTip = 65,
    Application = 75,
    Heading = 83,
    Switch = 128,
}

impl A11yRole {
    /// Human-readable AT-SPI role name (matches `GetRoleName`).
    pub const fn name(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::CheckBox => "check box",
            Self::ComboBox => "combo box",
            Self::Dialog => "dialog",
            Self::Frame => "frame",
            Self::Label => "label",
            Self::List => "list",
            Self::ListItem => "list item",
            Self::Menu => "menu",
            Self::MenuItem => "menu item",
            Self::PageTab => "page tab",
            Self::Panel => "panel",
            Self::PasswordText => "password text",
            Self::PushButton => "push button",
            Self::ScrollPane => "scroll pane",
            Self::Slider => "slider",
            Self::SpinButton => "spin button",
            Self::Text => "text",
            Self::ToggleButton => "toggle button",
            Self::ToolTip => "tool tip",
            Self::Application => "application",
            Self::Heading => "heading",
            Self::Switch => "switch",
        }
    }

    /// Map a Triton `NodeInfo` semantic role string / kind / flags to [`A11yRole`].
    pub fn from_node(node: &NodeInfo) -> Self {
        if let Some(role) = node.role {
            match role {
                "button" | "icon-button" => return Self::PushButton,
                "switch" => return Self::Switch,
                "checkbox" | "check-row" => return Self::CheckBox,
                "toggle" | "toggle-tile" => return Self::ToggleButton,
                "combobox" | "combo-row" => return Self::ComboBox,
                "spinbutton" | "spin-row" => return Self::SpinButton,
                "slider" => return Self::Slider,
                "dialog" | "alert-dialog" => return Self::Dialog,
                "menu" | "popover-menu" => return Self::Menu,
                "menuitem" | "menu-item" => return Self::MenuItem,
                "tab" => return Self::PageTab,
                "tooltip" => return Self::ToolTip,
                "heading" => return Self::Heading,
                "textbox" | "text-input" | "text-area" | "search" => return Self::Text,
                "password" => return Self::PasswordText,
                "list" => return Self::List,
                "listitem" | "row" => return Self::ListItem,
                _ => {}
            }
        }
        if node.checked.is_some() {
            return Self::ToggleButton;
        }
        match &node.kind {
            NodeKind::Text(_) => Self::Label,
            _ if node.flags.scrollable || node.flags.scrollable_x => Self::ScrollPane,
            _ if node.flags.focusable => Self::PushButton,
            _ => Self::Panel,
        }
    }
}

/// AT-SPI2 state flags packed into a 2-word `(low, high)` bitset matching
/// `org.a11y.atspi.Accessible.GetState` (`au`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct A11yStates {
    pub low: u32,
    pub high: u32,
}

impl A11yStates {
    // Standard AtspiStateType bit indices.
    pub const ACTIVE: u32 = 1;
    pub const CHECKED: u32 = 4;
    pub const ENABLED: u32 = 8;
    pub const FOCUSABLE: u32 = 11;
    pub const FOCUSED: u32 = 12;
    pub const SENSITIVE: u32 = 24;
    pub const SHOWING: u32 = 25;
    pub const VISIBLE: u32 = 29;
    pub const CHECKABLE: u32 = 38;

    pub fn set(&mut self, bit: u32) {
        if bit < 32 {
            self.low |= 1u32 << bit;
        } else if bit < 64 {
            self.high |= 1u32 << (bit - 32);
        }
    }

    pub fn contains(&self, bit: u32) -> bool {
        if bit < 32 {
            (self.low & (1u32 << bit)) != 0
        } else if bit < 64 {
            (self.high & (1u32 << (bit - 32))) != 0
        } else {
            false
        }
    }

    pub fn as_words(&self) -> [u32; 2] {
        [self.low, self.high]
    }
}

/// Stable identifier for one node in an [`A11yTree`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct A11yNodeId(pub u64);

impl A11yNodeId {
    pub const ROOT: Self = Self(0);

    pub fn object_path(self) -> String {
        if self == Self::ROOT {
            "/org/a11y/atspi/accessible/root".to_string()
        } else {
            format!("/org/a11y/atspi/accessible/n{:x}", self.0)
        }
    }
}

/// One accessible node in an [`A11yTree`].
#[derive(Debug, Clone, PartialEq)]
pub struct A11yNode {
    pub id: A11yNodeId,
    pub key: Option<NodeKey>,
    pub parent: Option<A11yNodeId>,
    pub children: Vec<A11yNodeId>,
    pub role: A11yRole,
    pub name: String,
    pub bounds: Rect,
    pub states: A11yStates,
    pub checked: Option<bool>,
}

/// Semantic accessibility tree snapshot built from a [`BuiltFrame`].
#[derive(Debug, Clone, PartialEq)]
pub struct A11yTree {
    pub app_name: String,
    pub focused: Option<A11yNodeId>,
    pub nodes: HashMap<A11yNodeId, A11yNode>,
}

impl Default for A11yTree {
    fn default() -> Self {
        Self::empty("Triton")
    }
}

impl A11yTree {
    /// Construct an empty accessibility tree containing only the root frame.
    pub fn empty(app_name: impl Into<String>) -> Self {
        let app_name = app_name.into();
        let mut root_states = A11yStates::default();
        root_states.set(A11yStates::ACTIVE);
        root_states.set(A11yStates::ENABLED);
        root_states.set(A11yStates::SENSITIVE);
        root_states.set(A11yStates::SHOWING);
        root_states.set(A11yStates::VISIBLE);

        let mut nodes = HashMap::new();
        nodes.insert(
            A11yNodeId::ROOT,
            A11yNode {
                id: A11yNodeId::ROOT,
                key: None,
                parent: None,
                children: Vec::new(),
                role: A11yRole::Frame,
                name: app_name.clone(),
                bounds: Rect::new(0.0, 0.0, 0.0, 0.0),
                states: root_states,
                checked: None,
            },
        );
        Self {
            app_name,
            focused: None,
            nodes,
        }
    }

    /// Build an [`A11yTree`] from a laid-out [`BuiltFrame`] and live focus key.
    ///
    /// Includes all semantically meaningful nodes (explicit `role` or `label`,
    /// `checked` state, `focusable`, `scrollable`, or visible `Text` leaves)
    /// while skipping anonymous layout wrappers so screen readers see a clean,
    /// concise hierarchy.
    pub fn from_frame<M>(
        window_title: impl Into<String>,
        frame: &BuiltFrame<M>,
        focused_key: Option<NodeKey>,
    ) -> Self {
        let mut tree = Self::empty(window_title);
        if let Some(root) = tree.nodes.get_mut(&A11yNodeId::ROOT) {
            root.bounds = Rect::new(0.0, 0.0, frame.content_size.0, frame.content_size.1);
        }

        // Map NodeKey -> A11yNodeId for resolving parent relationships via `node.path`.
        let mut key_to_id: HashMap<NodeKey, A11yNodeId> = HashMap::new();
        let mut anon_seq: u64 = 1;

        for info in &frame.nodes {
            if info.opacity <= 0.01 {
                continue;
            }
            let text_content = match &info.kind {
                NodeKind::Text(s) if !s.trim().is_empty() => Some(s.as_str()),
                _ => None,
            };
            let is_semantic = info.role.is_some()
                || info.label.is_some()
                || info.checked.is_some()
                || info.flags.focusable
                || text_content.is_some();
            if !is_semantic {
                continue;
            }

            let id = match info.key {
                Some(k) => {
                    // Ensure non-zero ID so it never collides with ROOT (0).
                    let raw = k.0;
                    A11yNodeId(if raw == 0 { u64::MAX } else { raw })
                }
                None => {
                    let next = 0x8000_0000_0000_0000u64 | anon_seq;
                    anon_seq = anon_seq.wrapping_add(1);
                    A11yNodeId(next)
                }
            };
            if tree.nodes.contains_key(&id) {
                continue;
            }

            // Find nearest semantic ancestor in `info.path`.
            let parent_id = info
                .path
                .iter()
                .rev()
                .skip_while(|&&k| Some(k) == info.key)
                .find_map(|k| key_to_id.get(k).copied())
                .unwrap_or(A11yNodeId::ROOT);

            let role = A11yRole::from_node(info);
            let name = info
                .label
                .clone()
                .or_else(|| text_content.map(str::to_owned))
                .unwrap_or_default();

            let mut states = A11yStates::default();
            states.set(A11yStates::ENABLED);
            states.set(A11yStates::SENSITIVE);
            states.set(A11yStates::VISIBLE);
            states.set(A11yStates::SHOWING);
            if info.flags.focusable {
                states.set(A11yStates::FOCUSABLE);
            }
            if info.key.is_some() && info.key == focused_key {
                states.set(A11yStates::FOCUSED);
                tree.focused = Some(id);
            }
            if let Some(checked) = info.checked {
                states.set(A11yStates::CHECKABLE);
                if checked {
                    states.set(A11yStates::CHECKED);
                }
            }

            if let Some(k) = info.key {
                key_to_id.insert(k, id);
            }
            if let Some(parent) = tree.nodes.get_mut(&parent_id) {
                parent.children.push(id);
            }
            tree.nodes.insert(
                id,
                A11yNode {
                    id,
                    key: info.key,
                    parent: Some(parent_id),
                    children: Vec::new(),
                    role,
                    name,
                    bounds: info.rect,
                    states,
                    checked: info.checked,
                },
            );
        }

        // Attach descendant text labels to focusable/control parents that have
        // an empty name (e.g. a button wrapping a `text("Save")` child).
        let empty_named: Vec<(A11yNodeId, Vec<A11yNodeId>)> = tree
            .nodes
            .values()
            .filter(|n| n.id != A11yNodeId::ROOT && n.name.is_empty() && !n.children.is_empty())
            .map(|n| (n.id, n.children.clone()))
            .collect();
        for (id, children) in empty_named {
            let derived: String = children
                .iter()
                .filter_map(|cid| tree.nodes.get(cid))
                .filter(|c| !c.name.is_empty())
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            if !derived.is_empty()
                && let Some(node) = tree.nodes.get_mut(&id)
            {
                node.name = derived;
            }
        }

        tree
    }

    /// Compute the delta between `prev` and `self` so the AT-SPI bridge emits
    /// only genuine focus, state, or structure changes.
    pub fn diff(&self, prev: &Self) -> A11yTreeDiff {
        let focus_changed = (self.focused != prev.focused).then_some(self.focused);
        let mut checked_changed = Vec::new();
        let mut name_changed = Vec::new();
        for (id, node) in &self.nodes {
            if let Some(old) = prev.nodes.get(id) {
                if old.checked != node.checked
                    && let Some(val) = node.checked
                {
                    checked_changed.push((*id, val));
                }
                if old.name != node.name {
                    name_changed.push((*id, node.name.clone()));
                }
            }
        }
        let structure_changed = self.nodes.len() != prev.nodes.len()
            || self.nodes.keys().any(|k| !prev.nodes.contains_key(k));
        A11yTreeDiff {
            focus_changed,
            checked_changed,
            name_changed,
            structure_changed,
        }
    }
}

/// Minimal semantic diff between two consecutive [`A11yTree`] snapshots.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct A11yTreeDiff {
    /// `Some(new_focused)` when keyboard focus moved.
    pub focus_changed: Option<Option<A11yNodeId>>,
    /// Nodes whose `checked` boolean toggled.
    pub checked_changed: Vec<(A11yNodeId, bool)>,
    /// Nodes whose accessible name changed.
    pub name_changed: Vec<(A11yNodeId, String)>,
    /// Whether nodes were added or removed.
    pub structure_changed: bool,
}

impl A11yTreeDiff {
    pub fn is_empty(&self) -> bool {
        self.focus_changed.is_none()
            && self.checked_changed.is_empty()
            && self.name_changed.is_empty()
            && !self.structure_changed
    }
}

/// Runtime AT-SPI accessibility bridge owned by the Wayland platform host.
///
/// When no assistive technology is running, [`Self::is_active()`] is `false`
/// and [`Self::publish()`] is a zero-cost no-op.
pub struct A11yBridge {
    active: Arc<AtomicBool>,
    tree: Arc<RwLock<A11yTree>>,
    last_published: Option<A11yTree>,
}

impl std::fmt::Debug for A11yBridge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("A11yBridge")
            .field("active", &self.is_active())
            .finish_non_exhaustive()
    }
}

impl A11yBridge {
    /// Create a bridge that lazily probes `org.a11y.Status` on a background
    /// thread (when the `portal` feature is enabled) without blocking startup.
    pub fn new(app_name: impl Into<String>) -> Self {
        let app_name = app_name.into();
        let active = Arc::new(AtomicBool::new(false));
        let tree = Arc::new(RwLock::new(A11yTree::empty(app_name.clone())));

        #[cfg(feature = "portal")]
        spawn_atspi_watcher(Arc::clone(&active), Arc::clone(&tree), app_name);

        Self {
            active,
            tree,
            last_published: None,
        }
    }

    /// Create an inactive, offline bridge (for unit tests / headless mode).
    pub fn inert(app_name: impl Into<String>) -> Self {
        Self {
            active: Arc::new(AtomicBool::new(false)),
            tree: Arc::new(RwLock::new(A11yTree::empty(app_name))),
            last_published: None,
        }
    }

    /// Whether an assistive technology is currently active and observing this app.
    #[inline]
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Relaxed)
    }

    /// Force-enable or disable the bridge (primarily for tests).
    pub fn set_active(&self, active: bool) {
        self.active.store(active, Ordering::Release);
    }

    /// Read a clone of the most recently published [`A11yTree`].
    pub fn snapshot(&self) -> A11yTree {
        self.tree
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|e| e.into_inner().clone())
    }

    /// Publish a frame's semantic tree if AT-SPI is active, returning the diff
    /// (or `None` when inactive or unchanged).
    pub fn publish<M>(
        &mut self,
        window_title: &str,
        frame: &BuiltFrame<M>,
        focused_key: Option<NodeKey>,
    ) -> Option<A11yTreeDiff> {
        if !self.is_active() {
            return None;
        }
        let next = A11yTree::from_frame(window_title, frame, focused_key);
        let diff = match &self.last_published {
            Some(prev) => next.diff(prev),
            None => A11yTreeDiff {
                focus_changed: Some(next.focused),
                structure_changed: true,
                ..A11yTreeDiff::default()
            },
        };
        if diff.is_empty() {
            return None;
        }
        if let Ok(mut guard) = self.tree.write() {
            *guard = next.clone();
        }
        self.last_published = Some(next);
        Some(diff)
    }
}

#[cfg(feature = "portal")]
fn spawn_atspi_watcher(active: Arc<AtomicBool>, tree: Arc<RwLock<A11yTree>>, app_name: String) {
    let _ = std::thread::Builder::new()
        .name("triton-atspi".into())
        .spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };
            rt.block_on(run_atspi_session(active, tree, app_name));
        });
}

#[cfg(feature = "portal")]
async fn run_atspi_session(active: Arc<AtomicBool>, tree: Arc<RwLock<A11yTree>>, app_name: String) {
    use futures_util::StreamExt as _;
    use zbus::fdo::PropertiesProxy;

    let Ok(session) = zbus::Connection::session().await else {
        return;
    };

    // Probe org.a11y.Status.{IsEnabled, ScreenReaderEnabled} on the session bus.
    let status_proxy = PropertiesProxy::builder(&session)
        .destination("org.a11y.Bus")
        .path("/org/a11y/bus")
        .build()
        .await
        .ok();

    let mut enabled = check_atspi_enabled(status_proxy.as_ref()).await;
    active.store(enabled, Ordering::Release);

    let mut a11y_conn: Option<zbus::Connection> = None;
    if enabled {
        a11y_conn = connect_and_embed_atspi(&session, Arc::clone(&tree), &app_name).await;
    }

    // Watch PropertiesChanged on org.a11y.Status so enabling Orca mid-session
    // activates the bridge immediately with 0% polling CPU.
    let Some(proxy) = status_proxy else {
        return;
    };
    let Ok(mut stream) = proxy.receive_properties_changed().await else {
        return;
    };
    while let Some(signal) = stream.next().await {
        let Ok(args) = signal.args() else {
            continue;
        };
        if args.interface_name().as_str() != "org.a11y.Status" {
            continue;
        }
        let next_enabled = check_atspi_enabled(Some(&proxy)).await;
        if next_enabled != enabled {
            enabled = next_enabled;
            active.store(enabled, Ordering::Release);
            if enabled && a11y_conn.is_none() {
                a11y_conn = connect_and_embed_atspi(&session, Arc::clone(&tree), &app_name).await;
            } else if !enabled {
                a11y_conn = None;
            }
        }
    }
}

#[cfg(feature = "portal")]
async fn check_atspi_enabled(proxy: Option<&zbus::fdo::PropertiesProxy<'_>>) -> bool {
    let Some(p) = proxy else {
        return false;
    };
    let Ok(iface) = zbus::names::InterfaceName::try_from("org.a11y.Status") else {
        return false;
    };
    let is_enabled = p
        .get(iface.clone(), "IsEnabled")
        .await
        .ok()
        .and_then(|v| bool::try_from(v).ok())
        .unwrap_or(false);
    let sr_enabled = p
        .get(iface, "ScreenReaderEnabled")
        .await
        .ok()
        .and_then(|v| bool::try_from(v).ok())
        .unwrap_or(false);
    is_enabled || sr_enabled
}

#[cfg(feature = "portal")]
async fn connect_and_embed_atspi(
    session: &zbus::Connection,
    tree: Arc<RwLock<A11yTree>>,
    app_name: &str,
) -> Option<zbus::Connection> {
    let addr: String = session
        .call_method(
            Some("org.a11y.Bus"),
            "/org/a11y/bus",
            Some("org.a11y.Bus"),
            "GetAddress",
            &(),
        )
        .await
        .ok()?
        .body()
        .deserialize()
        .ok()?;
    if addr.is_empty() {
        return None;
    }
    let conn = zbus::connection::Builder::address(addr.as_str())
        .serve_at(
            "/org/a11y/atspi/accessible/root",
            AtspiRootObject {
                app_name: app_name.to_owned(),
                tree,
            },
        )
        .build()
        .await
        .ok()?;

    // Register this application with the AT-SPI registry so Orca discovers it.
    if let Some(unique) = conn.unique_name() {
        let _ = conn
            .call_method(
                Some("org.a11y.atspi.Registry"),
                "/org/a11y/atspi/accessible/root",
                Some("org.a11y.atspi.Socket"),
                "Embed",
                &(unique.as_str(), "/org/a11y/atspi/accessible/root"),
            )
            .await;
    }
    Some(conn)
}

#[cfg(feature = "portal")]
struct AtspiRootObject {
    app_name: String,
    tree: Arc<RwLock<A11yTree>>,
}

#[cfg(feature = "portal")]
#[zbus::interface(name = "org.a11y.atspi.Accessible")]
impl AtspiRootObject {
    #[zbus(property)]
    fn name(&self) -> String {
        self.tree
            .read()
            .ok()
            .and_then(|t| t.nodes.get(&A11yNodeId::ROOT).map(|n| n.name.clone()))
            .unwrap_or_else(|| self.app_name.clone())
    }

    #[zbus(property)]
    fn description(&self) -> String {
        String::new()
    }

    #[zbus(property)]
    fn child_count(&self) -> i32 {
        self.tree
            .read()
            .ok()
            .and_then(|t| t.nodes.get(&A11yNodeId::ROOT).map(|n| n.children.len()))
            .and_then(|len| i32::try_from(len).ok())
            .unwrap_or(0)
    }

    fn get_role(&self) -> u32 {
        A11yRole::Frame as u32
    }

    fn get_role_name(&self) -> String {
        A11yRole::Frame.name().to_string()
    }

    fn get_state(&self) -> Vec<u32> {
        self.tree
            .read()
            .ok()
            .and_then(|t| {
                t.nodes
                    .get(&A11yNodeId::ROOT)
                    .map(|n| n.states.as_words().to_vec())
            })
            .unwrap_or_else(|| vec![0, 0])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{InteractionState, LayoutTree, WidgetStateStore, col, row, text};
    use crate::{Animator, ImageStore, TextEngine, ViewContext};
    use std::time::Instant;
    use triton_design::color::Color;
    use triton_design::typography::TypeStyle;

    #[test]
    fn a11y_tree_extracts_roles_labels_focus_and_diffs_cleanly() {
        let mut text_engine = TextEngine::new();
        let mut anim = Animator::new();
        let mut state = WidgetStateStore::new();
        let mut interaction = InteractionState::default();
        let images = ImageStore::new();
        let mut layout = LayoutTree::new();
        let mut draw_list = crate::draw::DrawList::default();
        let now = Instant::now();

        let btn_key = NodeKey::named("save-btn");
        let switch_key = NodeKey::named("wifi-switch");
        interaction.focused = Some(btn_key);

        let build = |checked: bool,
                     interaction: &InteractionState,
                     state: &mut WidgetStateStore,
                     text_engine: &mut TextEngine,
                     anim: &mut Animator,
                     layout: &mut LayoutTree,
                     draw_list: &mut crate::draw::DrawList| {
            let mut ctx = ViewContext {
                now,
                logical_size: (640, 480),
                scale: 1.0,
                window_focused: true,
                window_tiled: false,
                window_fullscreen: false,
                window_maximized: false,
                interaction,
                state,
                scope: None,
                text: text_engine,
                anim,
                images: &images,
            };
            let el = col::<()>()
                .w(640.0)
                .h(480.0)
                .child(
                    row()
                        .id(btn_key)
                        .focusable()
                        .semantic_role("button")
                        .child(text("Save", TypeStyle::LABEL_L, Color::WHITE)),
                )
                .child(
                    row()
                        .id(switch_key)
                        .focusable()
                        .semantic_role("switch")
                        .semantic_label("Wi-Fi")
                        .semantic_checked(checked),
                );
            layout.layout_and_paint(el, (Some(640.0), Some(480.0)), &mut ctx, draw_list)
        };

        let frame1 = build(
            false,
            &interaction,
            &mut state,
            &mut text_engine,
            &mut anim,
            &mut layout,
            &mut draw_list,
        );

        let mut bridge = A11yBridge::inert("Settings");
        // Inactive bridge is a zero-cost no-op.
        assert!(
            bridge
                .publish("Settings", &frame1, interaction.focused)
                .is_none()
        );

        bridge.set_active(true);
        let diff1 = bridge
            .publish("Settings", &frame1, interaction.focused)
            .expect("first active publish emits diff");
        assert!(diff1.structure_changed);

        let snap = bridge.snapshot();
        let btn_node = snap
            .nodes
            .values()
            .find(|n| n.key == Some(btn_key))
            .expect("button node present");
        assert_eq!(btn_node.role, A11yRole::PushButton);
        assert_eq!(btn_node.name, "Save");
        assert!(btn_node.states.contains(A11yStates::FOCUSED));

        let sw_node = snap
            .nodes
            .values()
            .find(|n| n.key == Some(switch_key))
            .expect("switch node present");
        assert_eq!(sw_node.role, A11yRole::Switch);
        assert_eq!(sw_node.name, "Wi-Fi");
        assert!(sw_node.states.contains(A11yStates::CHECKABLE));
        assert!(!sw_node.states.contains(A11yStates::CHECKED));

        // Identical frame produces no diff.
        assert!(
            bridge
                .publish("Settings", &frame1, interaction.focused)
                .is_none()
        );

        // Toggling switch + moving focus emits targeted diff.
        interaction.focused = Some(switch_key);
        let frame2 = build(
            true,
            &interaction,
            &mut state,
            &mut text_engine,
            &mut anim,
            &mut layout,
            &mut draw_list,
        );
        let diff2 = bridge
            .publish("Settings", &frame2, interaction.focused)
            .expect("changed frame emits diff");
        assert!(diff2.focus_changed.is_some());
        assert_eq!(diff2.checked_changed.len(), 1);
        assert!(diff2.checked_changed[0].1);
    }
}
