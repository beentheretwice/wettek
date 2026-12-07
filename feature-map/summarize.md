# Feature: summarize

## User Path
Detail view (transcript exists) → `summarize` → status `summarizing…` →
summary card renders (Overview / Key Takeaways / Action Items / Decisions).
Or `wettek --summarize <session-dir>`.

## Keyboard Shortcuts
None.

## Deterministic Selectors / Accessibility Labels
- UIA name: `summarize` / `re-summarize` (detail header)
- Status label: `summarizing…`
- Summary card headings rendered from `summary.md` (`## Overview` etc.)

## What Proves It Works
`summarize` on a session lacking `summary.md` writes the file via the
configured LLM (default Kimi for Coding) and the card appears without restart;
errors surface in the banner (≤120 chars, full text on hover).
