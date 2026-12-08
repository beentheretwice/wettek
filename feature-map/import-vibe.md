# Feature: import-vibe

## User Path
List view → "•••" menu → "Import from Vibe" → scans `%USERPROFILE%/vibe`
(default) in the background; banner reports counts; list refreshes.
Or `WettekNotes --import-vibe [path]`.

## Keyboard Shortcuts
None.

## Deterministic Selectors / Accessibility Labels
- Menu item UIA name: `Import from Vibe` (disabled while running, label
  `importing…` appears next to the title)
- Imported rows: title from Vibe name; `meta.json` `app` = `vibe-import`

## What Proves It Works
Re-import is a no-op (idempotent by `createdAt`); imported session dir contains
`system.opus`, `transcript.md/.json` when Vibe had segments, `summary.md` when
present; CLI prints `N imported, M skipped, K failed`.
