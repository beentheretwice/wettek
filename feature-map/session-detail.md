# Feature: session-detail

## User Path
List view → row `view` → detail screen: header (`< Recordings`, actions),
title (relative date when untitled), subtitle (relative date · humanized
duration · devices), summary card, transcript turns
(timestamp, colored speaker, text). Right-click transcript line → copy menu.

## Keyboard Shortcuts
- Esc → back to list

## Deterministic Selectors / Accessibility Labels
- UIA name: `< Recordings` — back
- UIA name: `open folder` / `copy transcript` / `summarize` | `re-summarize`
- ControlType `Edit` (no UIA name; hint "find in transcript") — sole TextEdit in the detail view
- Context menu items: `Copy line`, `Copy with time and speaker`, `Copy summary`

## What Proves It Works
Title + transcript lines render (merged turns); `copy transcript` shows a
green `copied` hint; context menu copies `[mm:ss] Speaker: text` to clipboard.
