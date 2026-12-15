# Adaptive two-pane layout + library date filter (2026-12-15)

## Sources
- Microsoft WinUI Two-pane view (`MinWideModeWidth` adaptive panes) + Windows 11 Sound Recorder two-column layout
- Apple HIG Split views (1/3 primary + 2/3 secondary) + Toolbars (search aligned with list)
- Material 3 Canonical layouts (List–detail at ≥840–1200dp; bounded single column otherwise)
- Button hierarchy: page primary aligned with form column; dialog buttons capped (280dp) and constrained

## Layout
- Pure `two_pane_widths(w)` in `src/app.rs`:
  - `w < 1024dp` → `None` (single column: Notes header + `•••`, record card, chips + date menu, full-width search, list; Detail replaces list with `< Retour`).
  - `w >= 1024dp` → `Some((left, right))` with `left = (w * 0.382).clamp(360, 440)`, 1dp separator + 12dp gutter, `right` flexible.
- Wide left pane: Notes header + `•••` → record card (fills left pane) → tasks card → filter chips + date dropdown → full-width search → virtualized session list with persistent selected-row highlight (accent left bar + tinted surface).
- Wide right pane: selected recording's `detail_view` (no `< Retour` button; switching rows cross-fades over 220ms) or an empty-state placeholder (painter-drawn waveform + localized title/hint) when nothing is selected.
- Recording state, tasks card, silence InfoBar, and all modals (`Order::Foreground`) work identically in both modes.

## Date filter
- `DateFilter` in `src/search.rs`: `All` (default), `Week1` (7d), `Weeks2` (14d), `Month1`, `Months3`, `Months6` (calendar months via `chrono::Months`, clamped at month ends).
- Parses `SessionMeta.started_at` (RFC 3339) with fallback to folder `YYYY-MM-DD_HH-MM-SS`; unparseable timestamps are never hidden.
- Single native dropdown button (`ComboBox`) in `library_toolbar`, persisted in `settings.library_filter` (`all|1w|2w|1m|3m|6m`). `Clear` / `NoMatch` reset both status chips and date filter.

## Verification
- Red-green unit tests for `DateFilter` boundaries + `two_pane_widths`.
- Full `cargo test` + `check-phi-tokens.js` + `check-comments`.
- Screenshot verification at 1920×1020 (wide list + detail + placeholder) and 633.6dp (narrow), plus open date-filter menu in EN and FR.
