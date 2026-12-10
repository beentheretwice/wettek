# Feature: settings

## User Path
List view → "•••" menu → "Settings…" → modal window, scrollable, grouped in
five sections ordered by day-to-day relevance, sticky Save button
(persists settings.json and closes the dialog):
- **You**: `Your name` (identity for summaries + whisper bias); its
  dependent `Name pronunciation` appears indented only while a name is
  set (progressive disclosure)
- **Recording**: checkbox `Auto-stop after silence` + its dependent
  `Minutes of silence before stopping` (indented, only while the
  checkbox is on, range 1-30)
- **Transcription**: `Transcription engine` combo (`Nemotron 3.5 (live
  streaming, EN/FR)` default — prewarmed at startup for instant Start + live
  560 ms cache-aware streaming while recording; falls back to
  `faster-whisper (Python)` if models are missing), `Transcription
  vocabulary` (multiline bias / hotwords)
- **Summaries (LLM)** (provider-neutral header): `API format` combo
  (`OpenAI-compatible` / `Anthropic (Messages API)`); choosing Anthropic
  switches the `Base URL` placeholder to `https://api.anthropic.com` and
  shows the endpoint hint `<base>/v1/messages`, followed by `Model`,
  `API key` (masked), `Max transcript chars`, `Summary language`,
  `Extra summary instructions`, checkbox `Automatic notes`
- **App**: `Theme` combo (System / Default pastel / Dark; applied live,
  System follows OS light/dark live via ThemeWatcher), `Language` combo
  (the only language switch — the "•••" menu has no language submenu)

Inputs, combos, checkboxes and radios render through the native theme's
role styles (`native_scope`); dependent fields are indented under their
controlling field.

## Keyboard Shortcuts
Esc → close window (egui default)

## Deterministic Selectors / Accessibility Labels
- UIA name: `•••` (menu button), menu item `Settings…`
- Window title: `Settings`; UIA name: `Save` (sticky, full width)
- Section headers (T_HEADLINE): `You`/`Vous`, `Transcription`,
  `Summaries (OpenAI-compatible LLM)`/`Résumés…`, `App`/`Application`
- Field labels per section as listed in User Path; checkbox `Automatic notes:
  transcribe + summarize new recordings` (stopping a recording queues
  transcription, which chains into summarize)
- No language entries in the "•••" menu (removed 2026-12-09); the settings combo is the only switch

- Recording section: "Detect conference meetings (Teams, Meet)" / "Détecter les réunions (Teams, Meet)" checkbox (`settings.detect_meetings`, default true).

## What Proves It Works
Editing `Model` → Save → `%APPDATA%/WettekNotes/settings.json` contains the new
value on next launch (`vocab_prompt` / `summary_extra` persist the same way);
with Automatic notes on, stopping a recording produces transcript + summary +
generated title with zero clicks (verified live: silent test session titled
"Empty Meeting Session Recording"); empty key resolves from `~/.pi/agent/auth.json`
(`kimi-coding`) — verified by a successful `summarize`. Toggling the language
flips every label immediately and survives relaunch; auto-detect follows the
OS UI language when `language` is `auto`.
