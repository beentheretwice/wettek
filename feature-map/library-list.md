# Feature: library-list

## User Path
Launch `wettek` → List view → search field + chips above "Previous recordings";
row actions: `view`, context menu (right-click) → "Open folder" / "Copy folder path".

## Keyboard Shortcuts
- Ctrl+F → focus search field

## Deterministic Selectors / Accessibility Labels
- ControlType `Edit` (no UIA name; hint "search titles or \"term + term\" (Ctrl+F)") — sole TextEdit in the list view
- UIA name: `transcribed` / `summarized` / `imported` / `clear` — filter chips
- UIA name: `view` — opens detail; row title label = session title/date
- UIA name: `transcribe` — visible only when no transcript and no job

## What Proves It Works
Empty state shows "No recordings yet" + Start/Import actions; chip `transcribed`
hides rows whose `transcript.md` is missing; search "roaming" lists content-hit
chips with match counts.
