# Feature: settings

## User Path
List view → "•••" menu → "Settings…" → modal window, scrollable, grouped in
four sections with a sticky Save button:
- **You**: `Your name`, `Name pronunciation` (identity block for summaries +
  whisper name bias)
- **Transcription**: `Transcription vocabulary` (multiline whisper bias;
  overrides vocab.txt files when non-empty)
- **Recording**: checkbox `Auto-stop after silence (minutes)` + minutes
  (1-30, default 5) driving the silence watchdog countdown
- **Summaries**: `API format` combo (`OpenAI-compatible` = chat/completions +
  Bearer; `Anthropic (Messages API)` = /v1/messages + x-api-key +
  anthropic-version, system as top-level field), `Base URL`, `Model`, `API key`
  (masked), `Max transcript chars`, `Summary language` (empty = follow the
  conversation; set = force, incl. the generated title), `Extra summary
  instructions` (multiline), checkbox `Automatic notes: transcribe +
  summarize new recordings`
- **App**: `Theme` combo (System / Default pastel / Dark; native-theme
  engine, applied live from the first frame), `Language` combo (Auto
  (system) / English / Français; saves immediately, same setting as the
  "•••" → Language submenu)

Modal body scrolls with `max_height = screen height − 220` (logical), sticky
Save below; Save persists settings.json and closes the dialog (Save =
commit-and-close per dialog best practice). Section headers
`You`/`Transcription`/`Recording`/`Summaries`/`App`. Inputs, combos,
checkboxes and radios render through the native theme's role styles
(`native_scope`).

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
- Menu: `Language`/`Langue` submenu items `Auto (system)`, `English`, `Français`

## What Proves It Works
Editing `Model` → Save → `%APPDATA%/WettekNotes/settings.json` contains the new
value on next launch (`vocab_prompt` / `summary_extra` persist the same way);
with Automatic notes on, stopping a recording produces transcript + summary +
generated title with zero clicks (verified live: silent test session titled
"Empty Meeting Session Recording"); empty key resolves from `~/.pi/agent/auth.json`
(`kimi-coding`) — verified by a successful `summarize`. Toggling the language
flips every label immediately and survives relaunch; auto-detect follows the
OS UI language when `language` is `auto`.
