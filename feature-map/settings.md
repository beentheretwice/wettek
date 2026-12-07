# Feature: settings

## User Path
List view → "•••" menu → "Settings…" → modal window: base URL, model,
API key (masked), max transcript chars → "Save".

## Keyboard Shortcuts
Esc → close window (egui default)

## Deterministic Selectors / Accessibility Labels
- UIA name: `•••` (menu button), menu item `Settings…`
- Window title: `Settings`; UIA name: `Save`
- Labels: `Base URL`, `Model`, `API key (empty = use pi's kimi-coding key)`,
  `Max transcript chars`

## What Proves It Works
Editing `Model` → Save → `%APPDATA%/wettek/settings.json` contains the new
value on next launch; empty key resolves from `~/.pi/agent/auth.json`
(`kimi-coding`) — verified by a successful `summarize`.
