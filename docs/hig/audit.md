# Triton HIG — Design Audit & Verification

Triton splits verification into **boring mechanical laws** (automated, 0 LLM tokens, fixed cap) and **taste + architecture review** (human/agent judgment, on demand).

---

## 1. Automated Laws (Blocking in `mise run check`)

These run on every change with zero LLM tokens and never test visual taste:

- **Static & token laws** (`triton-design` tests, `clippy.toml`, `repo_rules.rs`):
  - WCAG contrast (`4.5:1` text, `3:1` non-text), monotonic tonal surface stepping, optical type tracking/leading, 4px grid, motion ceilings.
  - Crate layering (`design → engine → kit → triton`) and token boundaries (no literal colors, radii, raw `FontSpec::ui/display/mono`, raw `.blur_behind()`, `Easing::EASE_IN`, or `scale(0.0)` in surfaces).
- **Runtime physics laws** (`triton-engine::audit` + `design_audit.rs` — **4 universal checks only**):
  1. **Bounds & overflow:** finite, non-negative rects; no unclipped viewport overflow (Demo + Worst-Case).
  2. **Calm at rest:** settled surfaces reach `!is_animating()` (normal + `reduce_motion`).
  3. **No overlapping visible text** in the same clip context.
  4. **Pointer ergonomics:** interactive targets meet `SIZE.hit_min`.

### The 4-Gate Admission Rule (Preventing Test Sediment)
Before adding **any** new automated check (static or runtime), it must pass all four gates:
1. **Law, not taste:** Breaking it is *always* a bug on *every* surface (including expressive ones). If *"sometimes it’s fine"*, keep it in the HIG, never in CI.
2. **API / Clippy first:** If narrowing an API, deleting a footgun, or adding a `clippy.toml` entry prevents it, do that instead of writing a test.
3. **Widget-agnostic:** Never sniff internal `NodeKey` names, magic pixel guesses (`rect.w > 400`), or specific surface layouts.
4. **Low-exception cap:** If a check accumulates more than a handful of allowlist exceptions, generalize or delete it.

---

## 2. Pre-Flight Check (Before Building New UI)

Before writing a new surface, desktop app view, or widget, spend 30 seconds answering:
1. **Dial & Density:** **Balanced Futura Desktop** (`Default` vs. `Compact`) or **Expressive Shell**? (`foundations.md`, `design/boards/FuturaDesktop.dc.html`)
2. **Patterns:** Which `triton-kit` components match each user intent? (`patterns.md`)
3. **Layering:** Does this belong in `triton-kit` or `triton-engine` rather than a surface workaround? (`layers.md`)

---

## 3. Retroactive Design & Gap Audit (On Demand)

Use this workflow to audit existing surfaces, evolve the design system, and catch workarounds without reading the whole repo:

1. **Run the non-blocking smell report (0 tokens):**
   ```sh
   mise run design-report
   ```
   This surfaces hotspots across all crates: surfaces with high raw-engine interactive/overlay counts, `repo_rules.rs` allowlist entries, low-usage `triton-kit` exports, and dense interactive sibling clusters.
2. **Snap only the relevant surfaces:**
   ```sh
   mise run snap -- target/snap --surface <role> --variant dark --variant light
   ```
   Inspect the rendered PNGs (Demo + `--data worst` when testing text/layout resilience) alongside the surface code.
3. **Critique across 4 lenses:**
   - **Coherence & Hierarchy:** Right expression dial, Mica/Solid split, scroll-under `HeaderBar`, optical rails, `Jost` + `Google Sans Flex` `.tabular()` (zero monospace in UI chrome), 90/9/1 color restraint, and 1px top-rim tonal craft?
   - **Pattern Fit:** Right Libadwaita-class control for the intent? Any awkward compositions (e.g. hand-rolled rows or 6 segmented buttons)?
   - **Craft & Motion:** Frequency budget respected, pill-to-`10px` press / hover / `:focus-visible` crisp, unfocused settling calm, hover-revealed secondary actions?
   - **System Gaps:** What was missing in `triton-kit` or `triton-engine`? What workaround can be deleted by promoting a primitive?
4. **Output in 3 clean buckets:**
   - **Local polish** — `| Before | After | Why |` table for surface-level fixes.
   - **Kit gaps / redesigns** — `| Component | Problem / Callers | Proposed Kit Design |`
   - **Engine gaps** — `| Primitive | Workarounds it replaces | Proposed Engine API |`

---

## 4. Built-In Deterministic Verification (`triton_engine::verify` & `triton_kit::verify`)

Every app built on `triton-engine` or `triton-kit` (including `triton-demo`, `triton`, and external apps like `crucible`) gets **zero-boilerplate deterministic verification** out of the box without writing coordinate-based tests:

```rust
use triton_kit::verify::{KitVerifyConfig, verify_triton_app};

#[test]
fn app_satisfies_triton_contracts() {
    verify_triton_app(MyApp::new, KitVerifyConfig::default()).assert_passed();
}
```

From the live `BuiltFrame`, overlay portal, focus graph, and `HeadlessDesktop`, the engine automatically verifies:
- **Universal invariants**: bounds overflow, text overlap (on settled frames), minimum hit targets, shaped input-region reachability, orphaned presses, stale hover, stranded focus, and off-screen surfaces.
- **Interactive sweep & hover stability**: clicks and right-clicks up to `max_sweep_targets` discovered controls on fresh instances and catches target shifts exceeding `max_hover_jump_px` between hover/press and release.
- **Overlay & layered Escape**: verifies arrow-key dispatch without invariant breaks and that `Escape` dismisses escape-dismissible overlays before closing the host window.
- **Keyboard focus & scroll physics**: walks `Tab`/`Shift+Tab` (asserting focus progression when >= 2 focusable nodes exist) and flick-scrolls discovered scroll containers (asserting movement on overflowing containers and settled bounds).
- **Responsive viewports & HiDPI**: resizes across `Compact`, `Medium`, `Expanded`, and HiDPI profiles under Dark and Light themes.
- **Seeded chaos exploration + budget-capped shrinking**: explores multi-step interaction sequences (including mid-animation interrupts), delta-shrinks any failure while preserving the original rule signature, emits a `triton-verify:<seed>:<steps>` replay token, and optionally dumps an annotated diagnostic PNG.

For Triton Shell itself, run `mise run verify` (executes Desktop UX Contracts, all 5 `tear` simulation models, the full 52-surface `--sweep`, and `--visual-audit`).
