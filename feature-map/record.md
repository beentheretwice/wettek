# Feature: record

The record card is collapsible ("Recording"/"Enregistrement" header,
`CollapsingHeader`, expanded by default, state persisted; while recording the
controls always render).

## User Path
Launch `notes` → List view → "Start recording" → speak/play audio →
"Pause (Space)" / "Resume" → "Stop". Or `WettekNotes --selftest 8` headless.

## Keyboard Shortcuts
- Ctrl+R → start recording (Idle) / stop (Recording)
- Space → pause/resume while recording

## Deterministic Selectors / Accessibility Labels
- UIA name: `Start recording` (process `notes`)
- UIA name: `Pause (Space)` / `Resume (Space)` (recording state)
- UIA name: `Stop`
- UIA name: `REC` / `PAUSED` chip; painted dot (no text)

## What Proves It Works
Session dir `recordings/<ts>/` with `mic.opus`, `system.opus`, `meta.json`;
meta durations > 0, `dropped_chunks` 0; ffprobe reports opus/48k/mono.
