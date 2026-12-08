# Feature: settings

## User Path
List view → "•••" menu → "Settings…" → modal window: base URL, model,
API key (masked), max transcript chars, auto-summarize checkbox → "Save".
Language switching lives one level up: "•••" → "Language"/"Langue" →
Auto (system) / English / Français (persists as `language` in settings.json).

## Keyboard Shortcuts
Esc → close window (egui default)

## Deterministic Selectors / Accessibility Labels
- UIA name: `•••` (menu button), menu item `Settings…`
- Window title: `Settings`; UIA name: `Save`
- Labels: `Base URL`, `Model`, `API key (empty = use pi's kimi-coding key)`,
  `Max transcript chars`, checkbox `Auto-summarize after transcription`
- Menu: `Language`/`Langue` submenu items `Auto (system)`, `English`, `Français`

## What Proves It Works
Editing `Model` → Save → `%APPDATA%/wettek/settings.json` contains the new
value on next launch; empty key resolves from `~/.pi/agent/auth.json`
(`kimi-coding`) — verified by a successful `summarize`. Toggling the language
flips every label immediately and survives relaunch; auto-detect follows the
OS UI language when `language` is `auto`.
