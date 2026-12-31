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
a painter-drawn triangle, whole row clickable, state persisted; collapsed by
default on first run). Collapsing hides ALL controls (device pickers, Start,
and refresh), leaving only the header row; while recording the timer, level
meters, and 50/50 Pause/Stop row always render.

When expanded, the card shows `Microphone` and `Audio system` combos, then a
50/50 button row below them: `Start`/`Démarrer` (left, 50% width, native
height) and `Refresh devices`/`Actualiser les périphériques` (right, 50%
width, native framed button with centered painter-drawn circular-arrows icon
that brightens on hover; tooltip carries the full label). Refresh rescans
mic/system device lists and is hidden while recording.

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

When `asr_engine` is `nemotron` or `tinyasr`, recording spawns two
non-blocking live ASR workers (Nemotron: one shared ONNX session across both
tracks; TinyASR: one shared INT4 TinyASR model per track with Silero VAD and
end-of-turn; 48 kHz -> 16 kHz resample + fixed 8960-sample frames for
Sortformer) writing `mic.partial.jsonl` / `system.partial.jsonl` atomically
while capturing, so the detail view shows live text as you speak.

## What Proves It Works
Session dir `recordings/<ts>/` with `mic.opus`, `system.opus`, `meta.json`;
meta durations > 0, `dropped_chunks` 0; ffprobe reports opus/48k/mono.
