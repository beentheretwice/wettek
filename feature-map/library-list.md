# Feature: library-list

## User Path
Launch `WettekNotes` → List view → "Note list"/"Liste des notes" header, search field + filter chips on one row;
row actions: `view`, context menu (right-click) → "Open folder" / "Copy folder path".

## Keyboard Shortcuts
- Ctrl+F → focus search field

## Deterministic Selectors / Accessibility Labels
- ControlType `Edit` (no UIA name; hint "search titles or \"term + term\" (Ctrl+F)") — sole TextEdit in the list view
- UIA name: `transcribed` / `summarized` / `todo` / `clear` — filter chips
  (ON = accent fill + white text, OFF = card fill + secondary text)
- UIA name: `view` — opens detail; `transcribe`/`re-transcribe`
  (`transcrire`/`retranscrire`, re-runs overwrite transcript files); `delete`/
  `supprimer` opens a confirm dialog with vertical radios — `Summary only`,
  `Summary + transcript`, `Summary + transcript + recording` — and danger
  `Delete` + `Cancel`; success banners are green with the dismiss × on the
  left; row title label = session title, or the
  relative date for untitled sessions (`Today 15:03` / `Friday 15:31` /
  `04 Dec 15:31`, localized; `src/humantime.rs`); titled rows carry a
  relative-date prefix in the meta line; durations are humanized (`32 s`,
  `49 min`, `1 h 5 min`); size shows a single total with the per-track
  breakdown in its hover tooltip; task counts render as filled pills
  (accent = open items, green = all done)
- UIA name: `transcribe` — visible only when no transcript and no job

## What Proves It Works
Empty state shows "No recordings yet" + Start/Import actions; chip `transcribed`
hides rows whose `transcript.md` is missing; search "roaming" lists content-hit
chips with match counts.
