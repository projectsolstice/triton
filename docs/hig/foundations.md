# Triton HIG — Foundations

Triton’s design language (**Material 3 Futura**) is **desktop-first, with the shell built on top**. It blends three influences with a clear division of labor:

- **Libadwaita (structure & desktop defaults)** — calm, functional desktop window architecture (`ApplicationWindow`, `ToolbarView`, `HeaderBar`, `SplitView`, `NavigationView`, `Clamp`, `PreferencesGroup`), adaptive breakpoints, and zero-boilerplate native behavior. Stay true to Libadwaita’s proven desktop ergonomics — **not macOS** (avoid cold neutral grey chrome or rigid 8px square buttons).
- **Google Material 3 Expressive (M3E)** — dynamic wallpaper-derived tonal color, 5-level surface containers, connected `16px / 4px` squircle row groups, pill-to-squircle press morphs, sculptural `Wave` geometry, and the Spatial/Effects motion split.
- **Triton Craft (Mica/Glass + Emil Kowalski’s design engineering)** — wallpaper-tinted Mica sidebars, frosted scroll-under `HeaderBar`s that settle calmly when unfocused, directional 1px top specular rims over wireframe borders, progressive disclosure on hover, frequency-based motion budgets, and defaults that ship right out of the box.

Reference visual board: `design/boards/FuturaDesktop.dc.html`.
Everything below lives as tokens in `crates/triton-design`. Never invent raw colors, radii, fonts, shadows, or springs in a surface.

---

## The Expression Dial

Coherence comes from shared tokens, materials, and physics — not from making a full-day desktop app look like a transient shell overlay. Pick the dial that fits the surface’s job:

| Dial | Surfaces | Character |
| --- | --- | --- |
| **Balanced Futura Desktop** *(locked Phase 0 default)* | Settings, System Monitor, Crucible, dialogs, forms, standalone `triton-kit` apps | Libadwaita window structure + Triton warmth: `Mica` sidebar beside a solid `surface` canvas, frosted scroll-under `HeaderBar`, `16px / 4px` connected squircle groups (`2px` gap), pill-to-`10px` press morphs, `primary_container` active nav pills, critically damped springs (`Spring::SPATIAL`), restrained `primary` accent, generous negative space. Supports **Default** and **Compact** density. |
| **Expressive Shell** *(untouched shell identity)* | Bar, Dock, Quick Settings, OSD, Media, Lock, Greeter, Power, OOBE | Translucent `Glass` / `Thick` / `Mica` floating chrome, editorial `Jost` display numerals, `Wave` identity/progress geometry, tactile overshoot (`Spring::SPATIAL_EXPRESSIVE*`) on momentum/touch moments. |

> **Shell Design Guardrail:** Rebuilding Triton desktop-first upgrades the shell’s underlying plumbing (keyed state, anchored overlays, focus traversal, tooltips), never its visual identity. Keep the shell’s expressive aesthetic intact.

---

## 1. Surface Hierarchy, Materials & Window Focus

- **Desktop window split:** Docked sidebars use `Material::Mica` (wallpaper-tinted, `xray = true`) separated by a subtle hairline from a grounded opaque `surface` content canvas. Content rows step monotonically in tonal elevation:
  `surface` (canvas) → `surface_container_low` (nested sub-rows, reading cards) → `surface_container` (grouped `PreferencesGroup` rows, metric cards) → `surface_container_high` (hover fill, raised controls, segmented tracks) → `surface_container_highest` (inactive switch/slider tracks).
- **Scroll-under `HeaderBar`:** Flat and transparent at `scroll = 0`; smoothly transitions to a frosted translucent header bar (`Material::Glass` / scrolled surface tint + subtle bottom hairline and soft shadow) once content scrolls underneath.
- **Unfocused window settling:** When a desktop window loses focus, its `Mica` sidebar settles calmly toward opaque `surface_container_low`, window shadow softens, title ink dims, and primary/active accents step down to neutral tonal fills (`surface_high` / `secondary_container`) so the active window always owns visual priority.
- **Floating overlays use translucent materials + depth:**
  - `Material::Glass` — anchored popovers, menus, tooltips, `ToastOverlay` pills, and non-blocking shell panels (`blur`, 1px top specular highlight, `ShadowToken::FLOATING`).
  - `Material::Thick` — modal `AlertDialog`s, power menu, high-focus overlays (higher opacity, deeper `ShadowToken::FLOATING_LARGE`, paired with `scrim`).
  - `Material::Mica` — wallpaper-tinted window sidebars and pinned shell chrome (`xray = true`, no drop shadow).
- **Never stack glass on glass or opaque cards on glass:** Use `ListFill::Veil` inside `Glass`/`Thick` panels, `ListFill::Container` on `surface`, and `ListFill::Raised` inside cards.
- **Corner geometry:** Floating windows use `20px` outer corners (`0px` when tiled or fullscreen). Grounded in-window containers use continuous squircle corners (`CORNER_SMOOTHING = 0.6`).

---

## 2. Color, Contrast & Ink Hierarchy

- **Dynamic semantic roles:** Pull every color from `Scheme` (wallpaper-derived or Dark/Light reference), `Material`, or `swatch`. Never hardcode RGB values in surfaces.
- **90 / 9 / 1 color discipline on desktop:** ~90% neutral tonal surfaces (`surface` and `surface_container*`), ~9% secondary/supporting chrome (`on_surface_variant`, `secondary_container`), ~1% high-chroma `primary` accent (the single primary action, active switch/toggle, or focused nav pill). Avoid loud pastel blobs competing with user content.
- **3-tier ink luminance hierarchy:**
  - **Primary ink** (`on_surface`, ~93%): headings, row titles, primary values, active labels.
  - **Secondary ink** (`on_surface_variant`, ~60%): subtitles, section labels, metadata, inactive icons.
  - **Tertiary / disabled ink** (~38%): disabled states, subtle placeholders, separator hairlines.
- **Accent restraint:** At most **one** `ButtonTone::Filled` (`primary`) button per dialog, form, or toolbar. Destructive actions always use `ButtonTone::Destructive` (`error_container` / `on_error_container`), never `Filled`.
- **Contrast laws (Dark & Light):** Text pairs meet WCAG AA (`>= 4.5:1`); non-text UI controls, tracks, icons, and outlines meet WCAG `>= 3:1`.

---

## 3. Layout, Density & Surface Craft

- **4px base grid:** All `SPACE` tokens sit on multiples of `4px`.
- **Two desktop density tiers** (shared across `triton-kit` via `Density`):
  - **Default** (Settings, Preferences, forms, browsers): `44px` `HeaderBar`, `48px` minimum row height, `34px` sidebar nav items, `30–32px` controls, `16px` inter-group gap.
  - **Compact** (data-heavy apps — System Monitor, Files, Crucible): `38px` `HeaderBar`, `38px` minimum row height (`36px` dense table rows), `30px` sidebar nav items, `26–28px` controls, `12px` inter-group gap.
- **Reading comfort (`Clamp`):** Cap dense reading and form columns (`720px` default in `Clamp`) so rows never stretch awkwardly across ultrawide displays.
- **Optical rails:** Inside a content column, page headings, `PreferencesGroup` headers, and row text align on one shared inset (`card.x + pad_x`). Sibling groups share outer `x` and `width`. Indentation is always intentional subordination (e.g., `ExpanderRow` nested children).
- **Connected squircle groups (no wireframe borders):**
  - `PreferencesGroup` rows use `16px` outer / `4px` inner radii with a `2px` intra-group gap — visibly tighter than inter-group negative space (`12–18px`).
  - Separate cards and rows with tonal stepping + a **1px directional top specular rim** (`inset 0 1px 0`) and subtle contact shadow (`SHADOW_CARD`) rather than harsh 1px wireframe boxes.
- **Concentricity:** When a container tightly wraps an inner control, derive radii via `concentric(inner, inset)` / `nested(outer, inset)` (`outer = inner + pad`) so curves share a center.
- **Pill-to-squircle tactility:** Standard pill buttons (`radius: full`) and icon buttons morph smoothly to `10px` squircles on active press (`PRESS_SCALE = 0.97`). Connected segmented groups cap outer ends (`13–16px`) with `4px` inner corners and `2px` gap.
- **Progressive disclosure on hover:** Secondary row and collection-card actions (Inspect, Resync, Copy, End) stay quiet at rest and reveal cleanly on hover or keyboard focus.
- **`Wave` restraint:** Reserve `Wave` geometry for expressive identity and progress (launcher button, avatars, album art, color swatches, wavy progress/sliders) — not standard desktop form rows.

---

## 4. Typography

- **Two UI families + strict monospace boundary:**
  - **`Jost` (`Family::Display`)** — page titles, display headings, modal titles, and hero telemetry numerals (e.g. System Monitor `14.2%`, `9.4 GB`). Negative tracking, tight leading (`<= 1.25×`).
  - **`Google Sans Flex` (`Family::Ui`)** — **all** UI copy, labels, buttons, menus, tooltips, keycaps, shortcut hints, `SpinRow` values, and table columns. Neutral tracking, comfortable leading (`1.30–1.50×`).
  - **`JetBrains Mono` (`Family::Mono`)** — **strictly reserved for code, logs, and terminal/serial consoles (`console_view`)**. Never use monospace in UI chrome, keycaps, steppers, or metric columns.
- **Tabular numerals everywhere numbers move or align:** Always add `.tabular()` on live clocks, timers, percentages, `SpinRow` readouts, sidebar badges, and table columns so digits never jitter or misalign.
- **Weight + Size + Leading as a set:** Use `TypeStyle` tokens (`Regular 400` through `Emphatic 650`; minimum `11px`).

---

## 5. Motion & Interaction Physics

- **Calm at rest:** Settled surfaces consume **0 fps** (`!is_animating()`).
- **Frequency budget (Emil):**
  - **100+/day keyboard surfaces** (Launcher, Switcher, Clipboard): `Motion::INSTANT` (`0ms`).
  - **Direct controls:** instant pointer-down feedback (`PRESS_SCALE = 0.97` + pill-to-`10px` radius morph).
  - **Pointer-summoned panels/popovers:** `Motion::ENTER` (`160ms` strong ease-out), faster `Motion::EXIT` (`110ms`). UI tweens stay `<= 300ms`. Never use `Easing::EASE_IN` or `scale(0.0)` (start from `>= 0.95` with opacity).
- **Spatial vs. Effects springs (M3E + Apple):**
  - `Spring::SPATIAL*` for position, size, shape, and `NavigationView` push/pop transitions. Critically damped (`1.0`) by default; `Spring::SPATIAL_EXPRESSIVE*` (`0.82–0.85`) only on tactile/momentum interactions (switches, gliding pills, drawers, flicks).
  - `Spring::EFFECTS*` for color and opacity — always critically damped (`1.0`), never overshoots.
- **Fluidity:** Animate from the live presentation value (interruptible), enter and exit along the same path, anchor popovers/tooltips to their trigger via the engine overlay portal, and soften scroll/header transitions smoothly.
- **Reduced motion:** Every spring/tween collapses to `Motion::REDUCED` (`<= 120ms` fade) or stays `INSTANT`, with zero idle frames.
