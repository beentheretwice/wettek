# wettek — DESIGN.md

Token contract (single source: `src/ui_theme.rs`; no raw `Color32`/
`CornerRadius`/`Margin` literals in views). Deviations are logged here.

## Themes

Runtime palette: `ui_theme::UiTheme::{Dark, White, Default}` (default pastel,
settings `theme`), applied live via `apply_theme(ctx, t)`; call sites read
colors through `theme::cur()` at render time. Every palette passes the AA
contrast loop in `ui_theme::tests`.

## Dark palette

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

## White palette (Win 11 light-gray)

bg_window #F3F3F3 · bg_card #FFFFFF · separator #E0E0E0 · label #000 ·
label_secondary #5F6368 · accent #0A84FF · accent_text #0A6ED1 ·
red #C42B1C · green #107C10 · amber #9D5D00 · bg_danger #FDE7E9 /
text_danger #A4262C · bg_success #E7F4E4 / text_success #107C10

## Default palette (pastel light yellow)

bg_window #FFFFC5 · bg_card #F7EFA8 · separator #E0D58A · label #2B2B2B ·
label_secondary #544E3C · accent #0A84FF · accent_text #0A6ED1 ·
red #B3261E · green #1E7A1E · amber #8A5A00 · bg_danger #E89A6B /
text_danger #6E140B · bg_success #D9C452 / text_success #2E5C10

## Rules

| Rule | Value |
|---|---|
| Accent usage | active/selected states + one primary nav action per surface |
| Status colors | never the accent hue |
| Elevation | one level: `BG_WINDOW` → `BG_CARD`; no nested cards/group-boxes |
| Type scale | 1.272 modular (dense tool): Caption 11 (`T_SUBHEAD`/`T_FOOTNOTE`) · Body 14 (`T_BODY`) · Section 18 (`T_HEADLINE`) · Title 23 (`T_LARGE_TITLE`/`T_TITLE`) · Display 29 (`T_DISPLAY`, timer hero) |
| Numerals | live numbers Monospace (`fmt_duration` always `.monospace()`) |
| Radii | 0 everywhere (square corners, owner directive 2026-12-08); `R_*` tokens kept at 0 |
| Spacing tokens | phi progression of 16dp base: `SPACE_XS` 6 · `SPACE_SM` 10 · `SPACE_MD` 16 (implemented steps of the 4/6/10/16/26/42/68 progression; gate: `phi-tokens.config.json` + check-phi-tokens at pre-commit) |
| Padding | `PAD_WINDOW` 16 · `PAD_CARD`/`PAD_SUMMARY` = `SPACE_SM` 10 · `PAD_ROW` = `SPACE_XS` 6 (density pass 2026-12-08) |
| Control heights | `BTN_H`/`BTN_H_LG` 44 — touch-friendly floor, enforced globally via `spacing.interact_size` (every button/checkbox/combo ≥44×44) |
| Global spacing | `item_spacing` 10/6 · `button_padding` 10/6 · `window_margin` 16 |
| Field widths | search/find fields = `available_width × 0.382`, clamped (140–220 / 130–210) |
| Fonts | Segoe UI + Segoe UI Bold, runtime-loaded from `C:\Windows\Fonts`, silent fallback to egui defaults |
| Theme lock | `ThemePreference::Dark` + visuals on the dark slot (never follow OS light) |
| Motion | widget fade 0.12 s · view transition 220 ms ease-out · REC pulse 1.6 s; all gated on `SPI_GETCLIENTAREAANIMATION` |
| Scrollbars | `VisibleWhenNeeded` on every `ScrollArea` |
| Layout | single-pane List ↔ Detail (documented adaptation of the 3-pane pattern); narrow mode (<600dp): vertical stacking per proportional-layout-system §2 |
| Window init | 528dp fixed width × `min(440×1.618, 85% work-area height)`; optically centered (x centered, y on 38.2% axis); work area via `SystemParametersInfoW`, logical pts via `GetDpiForSystem` |
| Window state | eframe `persistence` restores size+position; first-frame off-screen clamp re-centers (§6.3) |
| Density | `egui::Grid` for key/value rows; one overflow menu ("•••", 4 items ≤ 5) |
| Verification | any UI change runs desktop-ui-verify verify-cli + 10-point checklist; artifacts under `.pi/artifacts/` |

## Phi exceptions (stated per proportional-layout-system §4 UX-first override)

| Rule | Exception | Reason |
|---|---|---|
| Default width = 0.618 × work area | fixed 528dp (440 × 1.2, owner 2026-12-08) | narrow utility recorder; a ~1187dp window fails its form factor |
| Min size 640×400 | 380×460 | same; 640 min-width breaks the single-pane narrow layout |
| Media/cards at h = w/1.618 | cards are content-height | no media cards; rows/lists size to content |
| Focal points on 38.2/61.8 axes | full-width primary CTA | single-column narrow mode; one primary action per surface |
| Wayland placement fallback | N/A | Windows-only (`cfg(windows)`), per AGENTS.md |
