# Triton HIG — Patterns & Component Selection

Choose components by **user intent**, not by habit. Every row maps to `triton-kit` — prioritizing the **desktop-first Libadwaita-class layer** (items marked *(Phase 2)* are being built in `#113`, `#105–#108` right on top of Phase 1 engine primitives; do not invent surface-local workarounds for them).

---

## 1. Window Skeleton & Navigation

| User intent | Canonical `triton-kit` primitive | Guidance |
| --- | --- | --- |
| **Any standalone desktop app window** | `ApplicationWindow` *(Phase 2 · #113)* | Batteries-included root: `F11` fullscreen, `Tab`/`Shift+Tab` + `:focus-visible`, `Esc` overlay/nav dismiss, `Ctrl+Q`/`Ctrl+W`/`Alt+Left`, CSD drag/maximize/tiling awareness, live Triton theme + `reduce_motion`, and managed overlay host (`ToastOverlay`, `AlertDialog`, `Popover`, `Tooltip`). |
| **Window top/bottom chrome over scrollable content** | `ToolbarView` + `HeaderBar` *(Phase 2 · #105)* | True 3-slot optical centering (`start`, dead-center `title` or `ViewSwitcher`, `end`). Flat at `scroll = 0`; transitions to frosted scroll-under blur + hairline on scroll. Floating `Glass` HUD mode for full-bleed canvases (VM display, media). |
| **Launch and restore a desktop window** | `DesktopApp` or `TritonApp` | The first mapped toplevel receives the launcher token. Main windows remember floating size and maximization. Return `None` from `window_state_key` to opt out, or assign a stable key to each persistent secondary window. |
| **Single-instance apps and notification actions** | `triton_engine::services::DesktopServices` | Register the desktop ID before creating windows. Exit on `Ok(None)`. Retain the primary handle and route `DesktopEvent::Activate` tokens to `ActivateSurface`. Export a matching D-Bus service for cold launches. Reuse notification IDs for updates. |
| **Background work and host power** | `DesktopServices::request_background` and `inhibit_suspend` | Ask from a user action with the exported window parent. Wait for the result. Release suspend inhibition with `None` when the work ends. Background permission alone does not keep a process alive. |
| **Desktop appearance** | `ApplicationHost` or `MultiWindowHost` | Use the supplied theme. Custom event loops can call `LiveThemeWatcher::subscribe`, then `poll` on delivery and `for_desktop(ctx.desktop_preferences())` during view construction. A Triton palette takes priority over the Settings portal. Flatpak apps read host files only where already visible. |
| **Native window controls and dialogs** | `HeaderBar` and `on_portal_parent` | Let Wayland negotiate decorations. Right-click a draggable header to request the compositor menu where supported. Client controls follow the exported button layout and compositor capabilities. Pass each window’s exported handle to its file dialogs. |
| **Comfortable form/reading width** | `Clamp` *(Phase 2 · #105)* | Centered column (`720px` default, configurable) — never hardcode `max_w(720.0)` per page. |
| **Sidebar + content master-detail** | `SplitView` *(Phase 2 · #106)* | Docked `Material::Mica` sidebar (`primary_container` active pill `NavItem`s, quiet uppercase section headers) beside a solid `surface` content canvas. Auto-collapses to a drill-in stack on `SizeClass::Compact`. Supports trailing inspector pane. *(Replaces `window_sidebar`.)* |
| **Multi-level drill-in pages** | `NavigationView` *(Phase 2 · #106)* | Push/pop stack with automatic `HeaderBar` back button, `Esc` / `Alt+Left` / mouse-back pop, and interruptible spring slide/fade transitions. |
| **2–4 top-level peer views in a window** | `ViewSwitcher` / `ViewStack` *(Phase 2 · #105)* | Connected pill-capped switcher centered in `HeaderBar`; adapts cleanly on `SizeClass::Compact`. |

---

## 2. Preferences, Forms & Input

| User intent | Canonical `triton-kit` primitive | Placement & guidance |
| --- | --- | --- |
| **Grouped settings or form section** | `PreferencesPage` + `PreferencesGroup` *(Phase 2 · #107)* | Titled connected squircle card group (`16px` outer / `4px` inner, `2px` gap, 1px top rim, no wireframe border) inside `Clamp`. *(Replaces ad-hoc `list_group` + `section_header` boilerplate in desktop apps.)* |
| **Clickable row / subpage trigger / info row** | `ActionRow` *(Phase 2 · #107)* | Title, optional subtitle, optional leading icon, trailing widget or chevron; hover-revealed secondary actions. |
| **Instant On / Off** (Wi-Fi, Night Light, Mica backdrop) | `SwitchRow` *(Phase 2 · #107)* / `switch` | Whole-row click target with M3E checkmark switch (`40×22px`). Immediate effect — no Save button. |
| **6+ categorical or dynamic choices** (Audio device, Resolution, Timezone) | `ComboRow` *(Phase 2 · #107)* | Inline value trigger opening an engine-anchored `Material::Glass` popover with checkmark selection and keyboard arrow/`Esc` nav. Never cram 6+ options into `segmented`. |
| **Bounded numeric stepper** (Scale %, Timeout, Port, Cores) | `SpinRow` *(Phase 2 · #107)* | Decrement/increment pill stepper with `Google Sans Flex` `.tabular()` readout (zero monospace). |
| **Inline text or secret editing in a form** | `EntryRow` / `PasswordRow` *(Phase 2 · #107)*, `text_input`, `text_area`, `search_field`, `password_field` | Full selection, clipboard paste/copy, undo/redo, and `:focus-visible` ring. Use `SearchMode::Search` only when filtering results. |
| **2–5 contextual details nested under one row** | `ExpanderRow` *(Phase 2 · #107)* | Animated chevron + inline disclosure of indented `surface_container_low` child rows backed by engine widget-local state (`#101`). |
| **2–5 short, static, mutually exclusive options** (`Light / Dark / Auto`, `Frost / Raised / Flat`) | `segmented` / `segmented_animated` | Trailing (2–3 very short labels) or `.below()` (3–5). Keep cells comfortably wide; stop at 5. |
| **Multi-select or deferred-save boolean** | `Checkbox` / `CheckRow` *(Phase 2 · #108)* | Use when choices wait for Save/Apply or allow multiple selection (use `SwitchRow` for instant toggles). |
| **2 independent filter toggles** (e.g. Tree + All users) | `chip` (`ChipKind::Filter`) | Avoid long rows of loose chips for mutually exclusive choice — use `segmented` or `ComboRow`. |
| **Continuous or stepped numeric slider** (Volume, Brightness) | `slider` or `wavy_slider` | Pair with a `Google Sans Flex` `.tabular()` readout when precision matters. |

---

## 3. Actions & Emphasis

| Intent | `triton-kit` | Rule |
| --- | --- | --- |
| Primary commit (Connect, Apply, Save) | `button` (`ButtonTone::Filled`) | At most **one** `Filled` button per dialog, form, or toolbar. |
| Secondary action (Cancel, Join, Add) | `button` (`ButtonTone::Tonal`) | Pair beside `Filled` or use standalone for non-hero actions. |
| Low-emphasis inline / hover-revealed action (Resync, Inspect, Forget) | `button` (`ButtonTone::Text`) | Right-aligned inside rows, detail panels, or dialogs. |
| Irreversible / destructive (Delete, Reset, Format, Power Off) | `button` (`ButtonTone::Destructive`) | Uses `error_container` / `on_error_container` — never `Filled`. Confirm only genuinely irreversible actions. |
| Icon-only toolbar or row action | `icon_button` | `ButtonTone::Veil` on `Glass`/`Thick`; `ButtonTone::Text` on solid surfaces. Pair with `Tooltip`. |
| Context / overflow menu | `with_context_menu`, `with_popover_menu` + `menu` | Anchors a concentric `Material::Glass` menu to a trigger (`with_popover_menu`) or right-click pointer position (`with_context_menu`, backed by engine `WidgetStateStore` with zero app-level state) via `OverlaySpec::popover` / `OverlaySpec::context_menu`, with automatic viewport flip/clamp, `Up`/`Down`/`Home`/`End`/`Enter`/`Space`/`Esc` nav, and shortcut hints in `Google Sans Flex` (no monospace). Distinct from `ComboRow` (inline value selection inside preferences). |
| Quick-toggle hardware tile (Quick Settings shell panel) | `toggle_tile` | Shell-only; pair icon + label + optional live sublabel in balanced grids. |

---

## 4. Data, Feedback, Overlays & Empty States

| Situation | Canonical `triton-kit` primitive | Guidance |
| --- | --- | --- |
| **Dense tabular telemetry / processes** | `table_header` + `table_row` (`Density::Compact`), `area_chart`, `chart_card`, `virtual_list` / `virtual_grid` | `Jost` hero numerals + `Google Sans Flex` `.tabular()` columns (zero monospace). Use `virtual_list` for large collections. |
| **Code, logs, or serial console** | `console_view` | The **only** place `JetBrains Mono` belongs. |
| **Control explanation & shortcut hint** | `Tooltip` *(Phase 2 · #108)* | Engine-anchored `Material::Glass` pill: delayed first hover, `0ms` instant handoff across adjacent controls, `Google Sans Flex` shortcut badge. |
| **Non-blocking status or undo feedback** | `ToastOverlay` *(Phase 2 · #108)* | Managed `Material::Glass` pill queue with hover-pause, auto-dismiss, and optional inline action. Never steals focus. |
| **Blocking confirmation or alert** | `AlertDialog` / `Dialog` *(Phase 2 · #108)* | Managed `Material::Thick` modal over `scrim` with focus trap, `Esc` dismiss, `Jost` title, and `ButtonTone::Destructive` for destructive actions. |
| **Standard application About sheet** | `AboutDialog` / `with_about_dialog` *(Phase 5 · #117)* | Libadwaita `AdwAboutDialog`-class modal with app icon, `Jost` title, click-to-copy version pill, links, license, credits, and expandable/copyable debug info. |
| **Empty, welcome, or error state** | `StatusPage` *(Phase 2 · #108)* | Centered icon container, `Jost` heading, concise description, optional `Filled`/`Tonal` actions. *(Supersedes `empty_state` for full pages.)* |
| **Progress & loading** | `loading_state` / `wavy_ring` / `wavy_progress` | Static sculptural wave at rest (0fps); freezes cleanly under `reduce_motion`. |
| **Shell hardware feedback & panels** | OSD `island` + `wavy_progress`, `panel` (`Material::Glass`, `ListFill::Veil`), `toast_card` | Expressive Shell surfaces only; keep desktop apps on `ToastOverlay` and `ApplicationWindow`. |

---

## 5. Remaining Gaps (Post–Phase 5)

Phases 1–5 are complete (desktop engine fundamentals, Libadwaita-class `triton-kit` layer, shell migration, Crucible proving-ground ergonomics, multi-window `MultiWindowApp` + single-instance + window state persistence + `AboutDialog`, Wayland `SurfaceKind::Popup` + `BuiltFrame::overflowing_popups` promotion descriptors, kinetic touchpad scroll + overscroll + target-scoped 2-finger swipe-back + resizable `SplitView` panes, and multi-window AT-SPI accessibility bridge). Remaining tracked gaps:

- **Automatic in-runtime popup promotion:** `SurfaceKind::Popup` and `BuiltFrame::overflowing_popups` (`PopupPromotion::to_popup_spec`) are live; apps/surfaces opt in via `surfaces()` until automatic runtime child-popup hosting is wired.
- **Shell-specific gaps:** `app_icon_button` (Dock), `reorder_list`/`reorder_grid` chrome, `Element::track_pointer()` (Dock magnification).
