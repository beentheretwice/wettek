# Feature: record

Silence watchdog (energy VAD on the track peaks, threshold 0.01): after
Settings -> "Auto-stop after silence" minutes of quiet a countdown card
appears — "No sound detected — stopping in {s} s" / "Aucun son détecté —
arrêt dans {s} s" with `Keep recording`/`Continuer l'enregistrement` (resets
the timer) and `Stop now`/`Arrêter maintenant`; voice cancels the warning;
expiry stops the recording (Automatic notes then chains transcribe +
summarize) and shows a green "stopped automatically after silence" banner.
Paused recordings never auto-stop.

The record card is collapsible ("Note taking"/"Prise de note" header row with
a painter-drawn triangle, whole row clickable, state persisted; expanded by
default; while recording the controls always render).

The collapse header row carries a painter-drawn circular-arrows refresh
icon button (right-aligned; tooltip "Refresh devices"/"Actualiser les
périphériques") that rescans mic/system device lists. Expanded panel rows:
`Microphone` combo, `Audio system` combo, `Start`.

## User Path
Launch `WettekNotes` → List view → expand "Note taking" → "Start" →
speak/play audio → "Pause (Space)" / "Resume" → "Stop". Or
`WettekNotes --selftest 8` headless.

## Keyboard Shortcuts
- Ctrl+R → start recording (Idle) / stop (Recording)
- Space → pause/resume while recording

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
