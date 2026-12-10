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

Expanded panel rows: `Refresh devices` button (rescans mic/system device
lists), `Microphone` combo, `Audio system` combo, `Start`. The refresh
button lives inside the collapsible panel (above the device grid), not on
its own row.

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

## What Proves It Works
Session dir `recordings/<ts>/` with `mic.opus`, `system.opus`, `meta.json`;
meta durations > 0, `dropped_chunks` 0; ffprobe reports opus/48k/mono.
