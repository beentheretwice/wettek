# Feature: settings

## User Path
List view → "•••" menu → "Settings…" → modal window centered relative to the main Notes viewport (windowed or maximized; scroll resets to App on open; 547.2dp content width, 28dp left / 20dp right inner padding), scrollable, grouped in five
sections ordered most-general-first (App → You → Recording → Transcription
→ Summaries). Every section's fields sit inside an extra `ui.indent`
under their unindented section heading. Sticky Save button persists
settings.json and closes the dialog:
- **App**: `Theme` combo (System / Windows 11 Light / Default pastel /
  Dark; applied live, System follows OS light/dark live via ThemeWatcher),
  `Language` combo (the only language switch — the "•••" menu has no
  language submenu), `Launch at Windows startup (minimize to tray)`
  checkbox (writes/removes HKCU Run `"<exe>" --autostart`; when on, X hides
  to tray)
- **You**: `Your name` (identity for summaries + whisper bias); its
  dependent `Name pronunciation` appears indented only while a name is
  set (progressive disclosure)
- **Recording**: checkbox `Auto-stop after silence` + its dependent
  `Minutes of silence before stopping` (indented, only while the
  checkbox is on, range 1-30), checkbox `Detect conference meetings
  (Teams, Meet)`
- **Transcription**: `Transcription engine` combo (`Nemotron 3.5 (live
  streaming, EN/FR)` default — prewarmed at startup for instant Start + live
  560 ms cache-aware streaming while recording; `TinyASR (Telegram, ~35 MB
  per pack, 75 languages)` — native Rust INT4 Zipformer, prewarmed live
  streaming + offline full-context with Silero VAD, tinylid language
  detection and tinypar paragraphs from `tools/models/tinyasr/`, prewarming
  the EN or FR pack; falls back to Nemotron then `faster-whisper (Python)`
  if the selected engine's models are missing), `Transcription vocabulary`
  (multiline bias / hotwords; TinyASR uses it as context phrases)
- **Summaries (LLM)** (provider-neutral header): `API format` combo
  (`OpenAI-compatible` / `Anthropic (Messages API)`); choosing Anthropic
  switches the `Base URL` placeholder to `https://api.anthropic.com` and
  shows the endpoint hint `<base>/v1/messages`, followed by `Model`,
  `API key` (masked), `Max transcript chars`, `Summary language`,
  `Extra summary instructions`, checkbox `Automatic notes`
Inputs, combos, checkboxes and radios render through the native theme's
role styles (`native_scope`); dependent fields are indented under their
controlling field.

## Keyboard Shortcuts
Esc → close window (egui default)

## Deterministic Selectors / Accessibility Labels
- UIA name: `•••` (menu button), menu item `Settings…`
- Window title: `Settings`; UIA name: `Save` (sticky, full width)
- Section headers (Heading): `App`/`Application`, `You`/`Vous`,
  `Recording`/`Prise de note`, `Transcription`, `Summaries (LLM)`/`Résumés (LLM)`
- Field labels per section as listed in User Path; checkbox `Automatic notes:
  transcribe + summarize new recordings` (stopping a recording queues
  transcription, which chains into summarize)
- No language entries in the "•••" menu (removed 2026-12-09); the settings combo is the only switch

- Recording section: "Detect conference meetings (Teams, Meet)" / "Détecter les réunions (Teams, Meet)" checkbox (`settings.detect_meetings`, default true), with indented "Automatically record detected meetings" / "Enregistrer automatiquement les réunions détectées" (`settings.auto_record_meetings`, default false, visible only while meeting detection is on).

## What Proves It Works
Editing `Model` → Save → `%APPDATA%/WettekNotes/settings.json` contains the new
value on next launch (`vocab_prompt` / `summary_extra` persist the same way);
with Automatic notes on, stopping a recording produces transcript + summary +
generated title with zero clicks (verified live: silent test session titled
"Empty Meeting Session Recording"); empty key resolves from `~/.pi/agent/auth.json`
(`kimi-coding`) — verified by a successful `summarize`. Toggling the language
flips every label immediately and survives relaunch; auto-detect follows the
OS UI language when `language` is `auto`.
TinyASR (visible when engine = TinyASR): models live in `tools/models/tinyasr/`
(`en-es-it-pt.tzf`, `fr-de.tzf`, `silero_vad.onnx`, `tinylid.bin`,
`tinypar.tpar`); the first-run setup downloads them from Hugging Face
`TelegramMessenger/TinyASR` when TinyASR is selected, and the engine uses
`language_target` (auto falls back to tinylid offline; live uses the UI
language when auto). The live worker writes the same `*.partial.jsonl`
stream as Nemotron. Whisper performance (visible when engine = Whisper): model combo (`small` default, `base`/`medium`/`large-v3-turbo`/`distil-*.en`), CPU threads (`0` = auto physical cores), beam size (`1` = greedy, `5` = default), batch size (`1` = sequential chunks, `>1` = `BatchedInferencePipeline`), and `Auto-tune for this PC…`/`Optimiser pour ce PC…` button. Auto-tune runs `tools/tune_whisper.py` in the background on synthetic EN/FR SAPI speech (disabled while transcriptions run), picks the fastest config within 2% WER drift and 25% RAM budget, and fills the three fields for review before Save.
LLM profiles (Summaries): named connection profiles (`llm_profiles`, `active_llm_profile`; legacy `llm_*` migrates to default profile `kimi`). Dropdown lists saved profiles only; `Modifier` and `+ Ajouter` open a dedicated modal form (`llm-profile-editor-modal`: name, API format, base URL, model, API key, `Créer`/`Enregistrer` + `Annuler`); `Supprimer` removes the active profile (disabled when only 1 remains). A compact read-only summary card below the selector shows the active profile's name, format, endpoint, model, and key status. Active profile mirrors into `llm_api_format`/`llm_base_url`/`llm_model`/`llm_api_key` on switch and Save.
Settings chrome: `egui::Window` uses native `Surface::Window` + `Surface::WindowTitleBar` + inner `Role::Dialog` style (warm `#FFFFC5` + `#E0D58A` border in Default pastel, native Win11 light/dark otherwise); active LLM profile summary card uses `bg_card` + `separator` hairline + `CARD_RADIUS`.
