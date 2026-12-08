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
- Labels: `Base URL`, `Model`, `API key (empty = pi auth or KIMI/OPENAI env)`,
  `Max transcript chars`, checkbox `Automatic notes: transcribe + summarize new
  recordings` (stopping a recording queues transcription, which chains into
  summarize), fields `Your name` + `Name pronunciation` (identity: injected
  into the summarize system prompt so "Me" and name-mentions resolve to the
  user, and appended to the whisper bias so transcripts spell it right),
  multiline `Transcription vocabulary` (whisper bias terms;
  overrides vocab.txt files when non-empty), multiline `Extra summary
  instructions` (appended to the summarize system prompt)
- Menu: `Language`/`Langue` submenu items `Auto (system)`, `English`, `Français`

## What Proves It Works
Editing `Model` → Save → `%APPDATA%/wettek/settings.json` contains the new
value on next launch (`vocab_prompt` / `summary_extra` persist the same way);
with Automatic notes on, stopping a recording produces transcript + summary +
generated title with zero clicks (verified live: silent test session titled
"Empty Meeting Session Recording"); empty key resolves from `~/.pi/agent/auth.json`
(`kimi-coding`) — verified by a successful `summarize`. Toggling the language
flips every label immediately and survives relaunch; auto-detect follows the
OS UI language when `language` is `auto`.
