# wettek — DESIGN.md

Token contract (single source: `src/ui_theme.rs`; no raw `Color32`/
`CornerRadius`/`Margin` literals in views). Deviations are logged here.

## Palette

| Token | Hex | Role |
|---|---|---|
| `BG_WINDOW` | `#1C1C1E` | canvas (window/panel) |
| `BG_CARD` | `#2C2C2E` | surface (cards, resting controls) |
| `SEPARATOR` | `#3A3A3C` | hover fill / hairline |
| `LABEL` | `#FFFFFF` | text primary |
| `LABEL_SECONDARY` | `rgba(235,235,245,.60)` | text muted |
| `ACCENT` | `#0A84FF` | fills/selection only |
| `ACCENT_TEXT` | `#409CFF` | text-level accent (AA on cards) |
| `RED` | `#FF6B61` | recording / destructive text |
| `GREEN` | `#30D158` | status ok (levels, copied, progress) |
| `AMBER` | `#FFD60A` | status warn (paused, queued, incomplete) |
| `BG_DANGER` / `TEXT_DANGER` | `#461E1E` / `#FFB4B4` | error banner pair |

Contrast: every text token on both surfaces unit-tested ≥ 4.5:1
(`ui_theme::tests::text_tokens_meet_aa_contrast`).

## Rules

| Rule | Value |
|---|---|
| Accent usage | active/selected states + one primary nav action per surface |
| Status colors | never the accent hue |
| Elevation | one level: `BG_WINDOW` → `BG_CARD`; no nested cards/group-boxes |
| Type scale | Title 22 (`T_LARGE_TITLE`/`T_TITLE`) · Section 15 (`T_HEADLINE`) · Body 14 (`T_BODY`) · Caption 12 (`T_SUBHEAD`/`T_FOOTNOTE`) |
| Numerals | live numbers Monospace (`fmt_duration` always `.monospace()`) |
| Radii | `R_CARD` 10 · `R_BUTTON` 8 · `R_PILL` 20 |
| Padding | `PAD_WINDOW` 16 · `PAD_CARD` 12 · `PAD_SUMMARY` 14 · `PAD_ROW` 10 |
| Spacing | 4 px grid; `item_spacing` 8/8; `button_padding` 12/6 |
| Fonts | Segoe UI + Segoe UI Bold, runtime-loaded from `C:\Windows\Fonts`, silent fallback to egui defaults |
| Theme lock | `ThemePreference::Dark` + visuals on the dark slot (never follow OS light) |
| Motion | widget fade 0.12 s · view transition 220 ms ease-out · REC pulse 1.6 s; all gated on `SPI_GETCLIENTAREAANIMATION` |
| Scrollbars | `VisibleWhenNeeded` on every `ScrollArea` |
| Layout | single-pane List ↔ Detail (documented adaptation of the 3-pane pattern) |
| Density | `egui::Grid` for key/value rows; one overflow menu ("•••", 4 items ≤ 5) |
| Verification | any UI change runs desktop-ui-verify verify-cli + 10-point checklist; artifacts under `.pi/artifacts/` |
