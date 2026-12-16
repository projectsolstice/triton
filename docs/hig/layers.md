# Triton HIG — Layering & Promotion ("What Goes Where")

Triton is architected **desktop-first, with the shell on top**. Its UI crates depend strictly one way:

**`triton-design` → `triton-engine` → `triton-kit` → `triton` (and external desktop apps like `crucible`)**

(`triton-services` sits beside them and never draws.) Any desktop app built on `triton-kit` should inherit native desktop behavior out of the box, and Triton’s own shell surfaces reuse those same rock-solid fundamentals.

---

## 1. Where New Code Belongs

| Crate | Owns | Promote here when… |
| --- | --- | --- |
| **`triton-design`** | Pure tokens, scales, curves, contrast/geometry math (zero deps). | A color role, radius, density step, type style, material spec, or spring is shared across crates or theme generators. |
| **`triton-engine`** | Style-agnostic desktop-first mechanisms: rendering, layout, keyed widget state, anchored overlay portal, focus traversal & focus trap, scroll-edge & `SizeClass`, text editing/clipboard, cursors, XDG portals, virtual scroll, and animation. | 2+ `triton-kit` widgets fake a capability with workarounds, OR a surface is writing raw coordinate math, manual hover/dismiss timers, focus trapping, or custom animation bookkeeping. |
| **`triton-kit`** | Pure, Libadwaita-class desktop UI toolkit in Material 3 Futura (`ApplicationWindow`, `ToolbarView`, `HeaderBar`, `SplitView`, `NavigationView`, `Clamp`, `PreferencesGroup`, typed rows, `Tooltip`, `Checkbox`, `StatusPage`, `ToastOverlay`, `AlertDialog`, inputs, controls). | A styled desktop pattern appears in **2+ surfaces** (Rule of 2), OR it is a canonical HIG pattern from `patterns.md`, OR an existing kit control looks awkward in a common role and needs a proper variant/redesign. Keep shell-only chrome (`power_menu`, `toggle_tile`, bar `island`) cleanly separated from core desktop app widgets. |
| **`triton` (surfaces & built-in apps)** | Domain state, composition, and surface-specific personality (Bar, Dock, Quick Settings, Launcher, Lock, Settings, System Monitor). | It is specific to one surface’s domain or layout and composes existing `triton-kit` + `triton-design` pieces cleanly. |

---

## 2. The Workaround Smell Test (Stop-the-Line)

While building a feature or fixing a bug in `crates/triton/src` (or any desktop app), **pause** if you catch yourself doing any of these:

1. **Hand-rolling window chrome or app plumbing** (`HEADER_HEIGHT`, `justify_between()` titlebars, manual `max_w(720.0)`, per-app `F11`/`Ctrl+Q`/`Esc` handlers, or manual root overlay stacking) instead of using `ApplicationWindow`, `ToolbarView`, `HeaderBar`, and `Clamp`.
2. **Hand-rolling interactive boxes** (`box_().on_click(...)` + manual `.hover_bg()` / `.press_scale()`) for something that looks like a button, `ActionRow`, tab, `ComboRow`, or toggle.
3. **Writing raw overlay placement math** (`.absolute().inset_xy(...)` with manual viewport clamping) instead of using the engine’s anchored overlay portal.
4. **Managing widget-level state or timers** (expander open/close booleans, combo popover open state, hover tooltip delays, click-outside dismissal) in an app’s `Model` / `update()` instead of engine `WidgetStateStore`.
5. **Adding an allowlist exception** in `repo_rules.rs` for a literal color, radius, font, or shadow — or reaching for `Family::Mono` in UI chrome.
6. **Stacking awkward controls** (e.g. 6 segmented buttons, or 4+ loose toggleable chips) because the right component isn’t being used.

When any of these fire:
- **Small & clear:** build or extend the `triton-kit` / `triton-engine` primitive now, then use it cleanly in the surface.
- **Larger design call:** don’t quietly bury a hack — surface it as a **System Gap** (or open a GitHub issue) so it can be designed properly.

---

## 3. Rule of 2, Rewrite Policy & Migration Sweeps

- **No backwards-compat tax:** Prefer clean breaking rewrites over keeping legacy shell-first APIs alive. When a stronger desktop-first primitive replaces an older one (e.g. `SplitView` replacing `window_sidebar`, `PreferencesGroup` + typed rows replacing ad-hoc `list_group`, `StatusPage` replacing `empty_state`), delete the old API and migrate callers rather than layering compatibility wrappers.
- **First occurrence:** A domain-specific composition can live in its surface file.
- **Second occurrence:** Extract it to `triton-kit` (or `triton-engine` if it’s a mechanism) and migrate both callers.
- **When a new primitive lands:** Check `mise run design-report` for existing surfaces still using the old workaround, and migrate them (in the same PR or a linked follow-up issue) so old patterns don’t rot alongside new ones. Update `docs/hig/patterns.md` so future work discovers it immediately.
