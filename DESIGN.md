# wettek — DESIGN.md

Single source of truth for UI tokens (Rule 1 of egui-design-craft). Code must
never contain raw `Color32`/`CornerRadius`/`Margin` literals outside
`src/ui_theme.rs`. Palette/type/geometry all live there; this file documents
the semantics and the rules that aren't expressible in code.

## Palette (dark, Apple-system family)

| Token (ui_theme) | Hex | Role |
|---|---|---|
| `BG_WINDOW` | `#1C1C1E` | canvas — window/panel background |
| `BG_CARD` | `#2C2C2E` | surface — cards, controls resting fill |
| `SEPARATOR` | `#3A3A3C` | hairline / hover fill / borders-subtle |
| `LABEL` | `#FFFFFF` | text primary |
| `LABEL_SECONDARY` | `rgba(235,235,245,.60)` | text muted (AA-blended ≥4.5:1) |
| `ACCENT` | `#0A84FF` | fills/selection only (system blue) |
| `ACCENT_TEXT` | `#409CFF` | text-level accent — AA on cards (4.9:1) |
| `RED` | `#FF6B61` | recording / destructive text (AA 5.0:1) |
| `GREEN` | `#30D158` | status ok — levels, "copied" |
| `AMBER` | `#FFD60A` | status warn — paused, queued, incomplete |
| `BG_DANGER` / `TEXT_DANGER` | `#461E1E` / `#FFB4B4` | error banner pair (status.err) |

Contrast: every text token on both surfaces is unit-tested ≥ 4.5:1
(WCAG AA) in `ui_theme::tests::text_tokens_meet_aa_contrast`.

## Accent-usage rule

`ACCENT`/`ACCENT_TEXT` mark **active/selected states** (active filter chip,
in-progress selection) and **the one primary navigation action per row**
("view"). Status never uses the accent. Known deviation being remediated:
row-level accent links and the tasks progress bar currently overuse it
(audit W1) — demote to neutral except primary/active.

## Type scale

4 tiers per egui-design-craft: Title 22 (`T_LARGE_TITLE`/`T_TITLE`) ·
Section 15 (`T_HEADLINE`) · Body 14 (`T_BODY`) · Caption 12 (`T_SUBHEAD`/
`T_FOOTNOTE`). Constant names predate the collapse and are kept for
stability. Live numbers (clock, timestamps) render in Monospace
(tabular) — `fmt_duration` is always `.monospace()`.

## Geometry

4 px spacing grid (`item_spacing 8/8`, button padding 12/6).
Radii: `R_CARD` 10 (surfaces), `R_BUTTON` 8 (controls), `R_PILL` 20
(filter chips). Padding tokens: `PAD_WINDOW` 16, `PAD_CARD` 12,
`PAD_SUMMARY` 14, `PAD_ROW` 10 — numeric `Margin` literals are banned in
views (egui-design-craft Rule 1).

## Surfaces & elevation

One elevation level: canvas → card (`BG_WINDOW` → `BG_CARD`). No nested
cards, no group-boxes; sections separated by whitespace (`add_space`) or
one surface shift. Modal elevation only for Settings (`Window` overlay).

## Density & layout

Desktop density. Key/value rows (device pickers) use a fixed 92 px label
column today; planned: `egui::Grid` two-column alignment (audit I-column
item). Toolbar equivalent = the "•••" overflow menu (4 items, ≤5 rule ✓).

## Architecture

Single-pane utility with List ↔ Detail view switch (accepted adaptation of
the 3-pane pattern for this app size; documented per
egui-design-craft structural-HIG note). Content is the hero: the record
card and transcripts carry the visual weight; chrome recedes.

## Fonts

Segoe UI regular + **Segoe UI Bold** loaded at runtime from
`C:\Windows\Fonts` (deliberate: Apple's own rule — default to the platform
system face; ships optical sizing + legibility tuning). Silent fallback to
egui defaults if absent. Deviation from `include_bytes!` bundling,
justified: no font redistribution; system file is always present on the
target OS.

## Motion

`animation_time` 0.12 s widget fades. View transition: 220 ms slide+fade
(ease-out-cubic). REC dot pulse 1.6 s. VU-style meter decay. **All motion
gated on the OS "Show animations" setting** (`SPI_GETCLIENTAREAANIMATION`,
cached) — reduced-motion users get an instant, static UI.

## States

Loading: device scan ("looking for audio devices…"), indexing,
transcribing, summarizing, Finalizing. Empty: recordings-empty has
guidance + primary actions (Start / Import); no-match has "clear search
and filters". Error: banner (semantic danger pair, ≤120 chars displayed,
full text on hover) + per-track error rows. Disabled: Start (no devices),
Import (running), menu items with reasons. Focus: egui selection rect +
full keyboard: Space pause · Esc back/close · (shortcut expansion: audit W3).

## Verification DoD

Any UI change runs the visual critique loop
(desktop-ui-verify `verify-cli`: launch → doctor → drive → evidence →
cleanup) and is scored against the 10-point anti-slop checklist; artifact
paths are reported. `cargo test` includes the AA-contrast gate.
