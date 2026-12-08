# Feature: tasks

## User Path
List view → row `transcribe` (max 2 run concurrently, rest queued) → "Tasks"
card appears above the list with per-job progress, `pause`/`resume`, `cancel`.

## Keyboard Shortcuts
None.

Jobs are crash-resilient: each running job writes a per-session job.lock
(kind + live progress, throttled) that is cleared on completion, cancel or
failure; any lock found at startup means a previous instance died
(single-instance: the last GUI launch terminates older ones, CLI never
kills) and the job is restarted automatically with a green "restarted N
interrupted job(s)" banner.

## Deterministic Selectors / Accessibility Labels
- UIA name: `transcribe` (row action), `pause` / `resume` / `cancel` (job row)
- Progress bar (no UIA name; job row label = the session friendly title, relative-dated and truncated to 36 chars, falling back to the dir name)
- Percent label, e.g. `47%`

## What Proves It Works
Card appears while jobs exist; progress % advances from ASR `progress` lines;
`cancel` removes the job and kills the python child; queued jobs start as slots
free. Files land as `transcript.md` + `transcript.json` in the session dir.
