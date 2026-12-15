# Native theme (native-theme-egui) adoption — Implementation Plan

> **REQUIRED SUB-SKILL:** Use the executing-plans skill to implement this plan task-by-task.

**Goal:** Replace ALL hand-rolled egui widget styling — fonts, text sizes, padding, margins, spacing, radii, widget states, menu/combo/input metrics — with `native-theme-egui` (Windows 11 native look, follows the OS light/dark setting), keeping only a lightweight pastel-yellow **Default** theme as a palette overlay on the native light preset. **Decision (owner, 2026-12-09): FULL NATIVE** — no phi widget overrides after install; phi governs window geometry only. Touch targets become Win11-native (~32px rows), accepting the loss of the 44dp mandate on widgets; corner radii come from the theme (the square-corners directive retires with the custom-styling era it belonged to).

**Architecture:** A thin shell module `src/native_ui.rs` builds a `native_theme_egui::ThemeAtlas` per `UiTheme` mode (`System` = OS-read theme, `Dark` = Windows11 preset resolved dark, `Default` = Windows11 preset resolved light + pastel palette overlay) and installs it on the egui context with `ThemeAtlas::install` — nothing re-applied afterwards. Our existing `theme::cur()` palette seam (76 call sites in `app.rs`) survives but its values are *sourced from the resolved native theme roles* instead of hand-picked hexes. Widget-specific roles (combo borders, checkbox fills, menu items) go through the crate's `NativeThemeUiExt::native_scope`.

**Tech Stack:** eframe 0.37 (downgrade from 0.38 — see Task 1), `native-theme = "0.8"` (features `windows`, `palettes`), `native-theme-egui = "0.8"`. Target egui line: 0.37 (the connector pins it exactly).

---

## Analysis (why this, what it changes)

**Crate facts (verified 2026-12-09 against docs.rs + crates sparse index + upstream git):**
- `native-theme-egui 0.8.1` — connector, targets **egui 0.37.0 exactly** (every published version pins one egui line; no 0.38-targeted release exists yet). Upstream repo `github.com/tiborgats/native-theme` is active (0.8.1 released 2026-12-02); `main` still pins egui 0.37.0. The author tracks egui releases deliberately (changelog: "an application on egui 0.36 stays on `native-theme-egui = "=0.7.1""`), so an egui-0.38 connector line is expected but not started. **egui 0.38.0 is the newest published egui/eframe** — we are not behind; the connector is one minor behind us. A single process can hold exactly one egui version, so adoption = we step to 0.37 (spike in Task 1 has an abort threshold if the delta is ugly; alternative is waiting for the connector's 0.38 line).
- `native-theme 0.8.1` (base) — semantic theme model: color roles, typography, radii, spacing, focus ring, caret, widget states; `Theme::from_system_or_default()` reads the live OS theme on **Windows** (plus KDE/GNOME/macOS behind feature flags); 7 presets including `Preset::Windows11`; `Theme::preset(p).with_palette(...)` overlays a `Palette` (feature `palettes`) — this is the Default-theme mechanism.
- `ThemeAtlas::install(ctx)` applies colors/strokes/radii/spacing/text sizes in one call. Widget-kind-specific values require `native_scope` (egui's global `Style` can't hold per-widget-kind visuals).
- Companion `native-theme-egui-widgets` (switch, segmented control, slider, spinner, link, dropdown, radio, progress, expander) — **out of scope** here; evaluate later.

**Current inventory (measured):**
- `src/ui_theme.rs` = 334 lines: 48 hardcoded `Color32::from_rgb`, a hand-built widget-visuals/style function (~150 lines: window fill, overrides, radii, spacing, text styles, per-state widget visuals), `Palette` struct + `UiTheme` enum + contrast tests.
- `src/app.rs`: 76 `theme::cur()` reads (already a clean seam — zero raw `Color32` outside the palette), so **no call-site migration needed**; only the palette *source* changes.
- Gates that must stay green: `check-phi-tokens.js` (T_*/SPACE_* constants must remain used in `src/`), `check-comments`, contrast tests (AA 4.5:1 / 3.0:1).

**What gets deleted:** the hand-built style function (~150 lines), the per-theme hex tables for Dark/White (replaced by resolved native roles), the "White" theme (replaced by `System`).

**What stays:** window phi geometry (528dp width, phi-centered initial position, persistence — set in `main.rs` ViewportBuilder, untouched), speaker palette, pastel Default overlay, icon, contrast tests (now validating adapted palettes per mode). **What goes (Option A):** the phi type scale and spacing as widget styling, 44dp `interact_size`, square-corner `R_*` constants, all post-install style overrides, and the phi-gate's widget-token coverage (config updated to window geometry only).

**Risks:**
1. **egui version pin** — we are on eframe 0.38; the connector needs egui 0.37 → downgrade. Spike sizes the delta; abort threshold in Task 1.
2. **Fonts** — presets carry fonts; our Segoe override is applied after install if diacritics/French coverage regresses (verify visually).
3. **OS read failure** — `from_system_or_default()` falls back to the platform preset automatically (acceptable; log via setup-style diagnostics if trivial).
4. **`native_scope` ergonomics** — needs wrapping each role site; adopt for the six highest-value roles only (combos, checkboxes, menus, text inputs, radio, window chrome if offered).

---

## Phase 0 — Spike (decision gate)

### Task 1: Dependency spike — eframe 0.38 → 0.37 + connector compiles

**TDD scenario:** Trivial change — use judgment. This is a compile-only spike; no tests yet.

**Files:**
- Modify: `Cargo.toml` (eframe `0.38.0` → `0.37`, add `native-theme = { version = "0.8", features = ["windows", "palettes"] }` and `native-theme-egui = "0.8"`)

**Step 1: Edit Cargo.toml**

```toml
eframe = { version = "0.37", default-features = false, features = ["default_fonts", "glow", "clipboard", "accesskit", "persistence"] }
native-theme = { version = "0.8", features = ["windows", "palettes"] }
native-theme-egui = "0.8"
```

**Step 2: Compile**

Run: `cargo check 2>&1 | grep -E "^error" -A4 | head -60`
Expected: either clean, or a bounded list of 0.37-vs-0.38 API deltas.

**Step 3: Decision rule**

- ≤ ~40 lines of fixable call-site churn → proceed, fold the fixes into this task and commit.
- Larger breakage → **stop**, restore `Cargo.toml`, report findings (option: wait for the connector's 0.38 line). Do not half-migrate.

**Step 4: Commit (only if spike passed)**

```bash
git add Cargo.toml Cargo.lock src/
git commit -m "chore: pin eframe 0.37 for native-theme-egui, add native-theme deps"
```

---

## Phase 1 — Foundation

### Task 2: Theme modes → System / Default / Dark (settings + i18n)

**TDD scenario:** Modifying tested code — run `cargo test` first, keep green.

**Files:**
- Modify: `src/settings.rs` (doc comment for `theme`: `"system" | "default" | "dark"`)
- Modify: `src/ui_theme.rs` (`UiTheme` enum: `Dark`, `White` → removed, add `System`; `Default` stays; `from_name` maps legacy `"white"`→`System`, `"yellow"`→`Default`)
- Modify: `src/i18n.rs` (replace `ThemeWhite` with `ThemeSystem`; EN `"System"`, FR `"Système"`)
- Modify: `src/app.rs` (theme combo lists the three modes)

**Step 1: Run tests** — `cargo test` → expect 112 passed.

**Step 2: Make the edits** — enum:

```rust
pub enum UiTheme {
    System,
    Default,
    Dark,
}
```

`from_name`: `"dark"`→Dark, `"default"`|legacy `"yellow"`→Default, everything else (incl. legacy `"white"`)→System.

**Step 3: Run tests** — `cargo test` → 112 passed (enum change compiles; `cur()` still returns `Palette`).

**Step 4: Commit**

```bash
git commit -m "feat: theme modes System/Default/Drop White ahead of native theme"
```

### Task 3: `src/native_ui.rs` — atlas builder (pure, TDD)

**TDD scenario:** New feature — full TDD cycle. The conversion `ResolvedTheme → theme::Palette` is pure and unit-testable.

**Files:**
- Create: `src/native_ui.rs`
- Modify: `src/ui_theme.rs` (re-export or use from native_ui; add `mod native_ui;` in `main.rs`)

**Step 1: Write the failing test** (in `src/native_ui.rs` `#[cfg(test)]`): resolve `Preset::Windows11` dark + light via `Theme::preset(...).resolve(&ThemeContext::dark()/light())`, convert, assert:
- dark: `palette.label` luminance > `palette.bg_window` luminance (light text on dark bg);
- light: `palette.label` luminance < bg luminance; accent is saturated (chroma > 0.15);
- pastel Default overlay: with the Default overlay applied, `palette.bg_window` == `#FFFFC5`-ish tolerance ±2 per channel and `palette.label` == `#2B2B2B`.

```rust
fn convert(resolved: &ResolvedTheme, overlay: Option<&Pastel>) -> crate::ui_theme::Palette
```

**Step 2: Run test** — expect FAIL (module doesn't exist).

**Step 3: Implement** — `pub fn build_atlas(mode: UiTheme) -> ThemeAtlas`:

- `System` → `Theme::from_system_or_default()`
- `Dark` → `Theme::preset(Preset::Windows11)` resolved with `ThemeContext::dark()`
- `Default` → same resolved with `ThemeContext::light()`, palette overlaid via the crate's palette mechanism (exact `Palette` construction API — custom colors or `from_name` + overrides — confirmed against `native_theme::palettes` docs during implementation; wrap that detail in one helper `pastel_palette()`)

Role mapping (adapt as the resolved role names state): window background→`bg_window`, card/surface→`bg_card`, text primary→`label`, text secondary→`label_secondary`, hairline/border→`separator`, accent.fill→`accent`, danger/success roles→`red`/`green` + `bg_danger`/`text_danger`/`bg_success`/`text_success`. Keep `amber` and the speaker palette as constants (no native equivalent).

**Step 4: Run tests** — pass.

**Step 5: Commit**

```bash
git commit -m "feat: native_ui atlas builder with resolved-theme palette mapping"
```

---

## Phase 2 — Replace

### Task 4: Install path + phi override + live switch

**TDD scenario:** Modifying tested code — run tests first.

**Files:**
- Modify: `src/ui_theme.rs` (delete the hand-built style function AND the phi widget tokens: T_* sizes, SPACE_*, R_* radii, BTN_H, FIELD_PAD_Y, PAD_ROW — everything consumed only by style setup; keep `UiTheme`, `Palette`, `cur`/`set_current`, speaker palette, window-geometry constants if any live here, tests)
- Modify: `src/main.rs` (startup: `native_ui::apply_mode(ctx, theme)`)
- Modify: `src/app.rs` (theme combo change handler calls `native_ui::apply_mode` instead of `apply_theme`)

**Step 1: Implement `pub fn apply_mode(ctx: &egui::Context, mode: UiTheme)`** in `native_ui.rs`:

1. `ThemeAtlas::install(ctx, &build_atlas(mode))` (exact signature per crate docs)
2. **Nothing else — full native.** No `style_mut()` overrides: text sizes, spacing, padding, radii, interact size all come from the theme.
3. `set_current(mode)` so `theme::cur()` palette matches (palette used by our painter-drawn surfaces: bubbles, banner fills, speaker colors — these have no native widget equivalent).

**Step 2: Delete the old style builder** in `ui_theme.rs` (window fill / override_text_color / widget_visuals construction — now the atlas's job) plus the phi widget-token constants and every use site that fed `style_mut()` / `spacing` / `Rounding` setup. `apply_theme` entry point removed; all references route to `native_ui::apply_mode`. `collapse_header`, `menu_spacing`, `chip`, and other helpers that *laid out* UI with those tokens switch to plain `ui.spacing()` reads or sensible literals — they must not re-introduce a private token system.

**Step 3: `cargo test`** → 112 + new native_ui tests pass. `cargo check` → no dead code warnings.

**Step 4: Manual smoke** — launch debug build, screenshot each mode (System light / toggle Windows dark via Settings > Personalization / Default). Verify: square corners kept, phi spacing kept, widget states (hover/press) visible.

**Step 5: Commit**

```bash
git commit -m "feat: install native theme atlas, delete hand-rolled style builder, phi overrides post-install"
```

### Task 5: `native_scope` adoption on role widgets

**TDD scenario:** Trivial-to-moderate UI wiring — compile + visual verification, no new unit tests.

**Files:**
- Modify: `src/app.rs` (wrap: device combo boxes ×2, settings combos (theme, language, summary language, LLM format), search + settings text inputs, auto-notes/silence checkboxes, the ••• menu and language submenu)
- Modify: `src/install.rs`, `src/setup.rs` UI surfaces if they carry checkboxes/combos

**Step 1: Read the connector's `NativeThemeUiExt::native_scope` docs** (docs.rs) for the exact call form.

**Step 2: Wrap the highest-value sites** (combos and text inputs first — borders/caret are the most visibly non-native today). One commit.

**Step 3: Screenshot before/after on System light** — borders, caret, checkbox check marks, menu items must read native.

**Step 4: Commit**

```bash
git commit -m "feat: native_scope on combos, inputs, checkboxes, menus"
```

### Task 6: Docs sync — DESIGN.md, feature maps, AGENTS.md note

**Files:**
- Modify: `DESIGN.md` (theme section rewrite: three modes; native roles as palette source; pastel overlay table; phi-override exception row)
- Modify: `feature-map/settings.md` (theme options now System/Default/Dark)
- Modify: `README.md` only if visible behavior text mentions themes

**Step 1: Rewrite** — one screenful, key-value style per the Positive Markdown Contract. Include: `phi-tokens.config.json` now covers window-geometry constants only (edit the config so `check-phi-tokens.js` validates just those; the gate must stay green with the T_*/SPACE_*/R_* rules removed); DESIGN.md theme section states "all widget metrics native (Windows11 preset / OS-read); phi retained for window geometry only"; touch-target and square-corner directives marked retired 2026-12-09 (full-native decision).

**Step 2: Commit**

```bash
git commit -m "docs: DESIGN.md + feature maps for native theme modes"
```

---

## Phase 3 — Verify / ship

### Task 7: Full verification matrix + gates + release

**Step 1: Contrast tests** — the existing loop covers adapted palettes for all three modes (Task 3 made them resolved-driven). `cargo test` → all pass.

**Step 2: Visual matrix** (screenshots to `.pi/artifacts/`, never uploaded):
- System light (set Windows to light first), System dark, Default — list, detail, settings, record panel expanded, menus open.

**Step 3: Regression checks** — restart persistence (phi window size/pos), FR locale render, recording start/stop smoke, feature-map settings selectors still live (verify-cli / UIA dump).

**Step 4: Gates** — pre-commit chain runs on commit; ensure phi-tokens + comments clean.

**Step 5: Release + install**

```bash
cargo build --release
powershell -NoProfile -File tools/install.ps1
```

**Step 6: Commit any stragglers, then final commit on master; GitHub snapshot per AGENTS.md (orphan squash to `main`) when asked.**

---

## Definition of done

- `cargo test` green (incl. new native_ui palette-mapping tests).
- Three theme modes render natively; Default shows the pastel overlay; OS dark/light switch is followed in System mode (restart not required for the toggle; OS change picked up on app restart is acceptable).
- Hand-rolled style builder deleted; phi widget tokens deleted (window-geometry phi only); `ui_theme.rs` ≤ ~140 lines.
- DESIGN.md + feature maps + `phi-tokens.config.json` synced; phi gate green under its narrowed scope; no-comments gate green.
- Release installed and visually verified.
