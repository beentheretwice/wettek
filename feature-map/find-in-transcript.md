# Feature: find-in-transcript

## User Path
Detail view → "find in transcript" → type term(s); `prev`/`next` cycle matches
with auto-scroll; `clear` resets.

## Keyboard Shortcuts
None dedicated (field is focused by click/tab).

## Deterministic Selectors / Accessibility Labels
- ControlType `Edit` (no UIA name; hint "find in transcript")
- UIA name: `prev` / `next` / `clear`
- Match counter label: `n/N` (e.g. `2/5`); `no matches` when empty

## What Proves It Works
With a query present, only matching turns render and matched substrings render
in the accent color; clicking `next` advances the counter and scrolls the match
to view center.
