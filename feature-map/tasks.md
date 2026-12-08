# Feature: tasks

## User Path
List view → row `transcribe` (max 2 run concurrently, rest queued) → "Tasks"
card appears above the list with per-job progress, `pause`/`resume`, `cancel`.

## Keyboard Shortcuts
None.

## Deterministic Selectors / Accessibility Labels
- UIA name: `transcribe` (row action), `pause` / `resume` / `cancel` (job row)
- Progress bar (no UIA name; job row label = the session friendly title, relative-dated and truncated to 36 chars, falling back to the dir name)
- Percent label, e.g. `47%`

## What Proves It Works
Card appears while jobs exist; progress % advances from ASR `progress` lines;
`cancel` removes the job and kills the python child; queued jobs start as slots
free. Files land as `transcript.md` + `transcript.json` in the session dir.
