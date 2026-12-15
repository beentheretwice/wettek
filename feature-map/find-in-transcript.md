# Feature: find-in-transcript

## User Path
Detail view → "find in transcript" → type term(s); `prev`/`next` cycle matches
with auto-scroll; `clear` resets.

## Keyboard Shortcuts
`Ctrl+F` in the recording viewer focuses the find-in-transcript field and
selects all existing query text (ignored while Settings or another modal
is open).

## Deterministic Selectors / Accessibility Labels
- ControlType `Edit` (no UIA name; hint "find in transcript")
- UIA name: `prev` / `next` / `clear`
- Match counter label: `n/N` (e.g. `2/5`); `no matches` when empty

## What Proves It Works
With a query present, only matching turns render and matched substrings render
in the accent color; clicking `next` advances the counter and scrolls the match
to view center.
