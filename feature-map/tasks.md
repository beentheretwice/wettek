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
Card appears while jobs exist; progress % advances per 5-minute audio chunk
(`tools/transcribe.py` decodes once via `decode_audio`, then transcribes
300 s slices with offset word timestamps so Silero VAD and beam search
report progress from the first chunk instead of sitting at 0% during
whole-file VAD). Clicking `cancel` immediately replaces the buttons with
"cancelling…"/"annulation…" (`Job.cancelling`), kills the full child
process tree (`proc::terminate_tree` via `taskkill /T /F`, bounded 3 s
wait so suspended or stuck CTranslate2/OpenMP children never hang the
worker), and clears the job row + `job.lock`. Queued jobs start as slots
free. Files land as `transcript.md` + `transcript.json` in the session dir.

Task text editing (2026-12-18): clicking a task's text (not its checkbox) opens the same single-line editor as other summary lines; the checkbox alone toggles done. Task order and done states survive text edits (synced by parsed position).
