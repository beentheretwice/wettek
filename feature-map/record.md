# Feature: record

Silence watchdog (energy VAD on the track peaks, threshold 0.01): after
Settings -> "Auto-stop after silence" minutes of quiet, an action-required
InfoBar appears at the very top of the window (`TopBottomPanel` /
`egui::Panel::top`, above List and Detail views): subtle blue surface
(`Palette::bg_info`) + left accent bar (`Palette::border_info`), bold title
"Silence detected"/"Silence détectée", message "No sound detected —
stopping in {s} s" / "Aucun son détecté — arrêt dans {s} s", and action
buttons stacked below the text: primary `Keep recording`/`Continuer
l'enregistrement` (resets the timer) and secondary `Stop now`/`Arrêter
maintenant`. Voice cancels the warning; expiry stops the recording
(Automatic notes then chains transcribe + summarize) and shows a subtle
green-tinted "stopped automatically after silence" banner. Paused
recordings never auto-stop. Pause and Stop split the record-panel button
row 50/50 with no inline banner between them.

Transient status banners (saved settings, auto-stop, errors) render in the
same top slot with subtle status tints (`bg_success`/`bg_danger`), meet
WCAG AA via `ui_theme::ensure_contrast`, and auto-dismiss after 4 s (or on
clicking `×`).

The record card is collapsible ("Note taking"/"Prise de note" header row with
a painter-drawn triangle, whole row clickable, state persisted; collapsed by default on first run, persisted afterwards; while recording the controls always render).

The `Start`/`Démarrer` button (max 280dp) is always visible when idle,
even while the device pickers are collapsed, so recording starts in one
click. A painter-drawn circular-arrows refresh icon button sits immediately
after `Start` (tooltip "Refresh devices"/"Actualiser les périphériques")
and rescans mic/system device lists; it is hidden while recording. Expanding
`Prise de note` reveals `Microphone` and `Audio system` combo boxes above
the `Start` row.

## User Path
Launch `WettekNotes` → List view → expand "Note taking" → "Start" →
speak/play audio → "Pause (Space)" / "Resume" → "Stop". Or
`WettekNotes --selftest 8` headless.

## Keyboard Shortcuts
- Ctrl+R → start recording (Idle) / stop (Recording); ignored while typing
  in a text field or while Settings is open
- Space → pause/resume while recording; ignored while typing in a text
  field (`ctx.egui_wants_keyboard_input()`) or while Settings is open
- Escape in recording viewer → back to list; ignored while typing or while
  Settings is open

## Deterministic Selectors / Accessibility Labels
- UIA name: `Start`/`Démarrer` (process `notes`)
- UIA name: `Pause (Space)` / `Resume (Space)` (recording state)
- UIA name: `Stop`
- UIA name: `REC` / `PAUSED` chip; painted dot (no text)

When `asr_engine` is `nemotron`, recording spawns two non-blocking live
ASR workers (one shared ONNX session across both tracks; 48 kHz -> 16 kHz
resample + 560 ms chunks) writing `mic.partial.jsonl` / `system.partial.jsonl`
atomically while capturing, so the detail view shows live text as you speak.

## What Proves It Works
Session dir `recordings/<ts>/` with `mic.opus`, `system.opus`, `meta.json`;
meta durations > 0, `dropped_chunks` 0; ffprobe reports opus/48k/mono.
