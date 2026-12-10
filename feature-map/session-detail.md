# Feature: session-detail

## User Path
List view → row `view` → detail screen: header (`< Recordings`, actions),
title (relative date when untitled), subtitle (relative date · humanized
duration · devices), summary card (Action Items render as tickable checkboxes persisted to
tasks.json; done text dims; summarized lines carry [n] citation buttons on
the right — click opens a scrollable dialog of the cited transcript turns
with [time] Speaker: full sentence, validated against the turn count so
out-of-range or invented refs never render), during (re)transcription the detail streams live partial bubbles (amber
"live preview" caption, animated dots, 1 s polling of the worker's
partial JSONL); on retranscription the old transcript stays visible below a
"previous transcript — replaced when done" divider at 50% opacity, and a
regenerating summary dims likewise (research: keep stale content visible,
marked, replace atomically). Old summaries without citations show an
"Add citations & tasks" chip that re-summarizes in place. Transcript turns as chat
bubbles (user's "Me" turns right-aligned in accent bubbles labeled with the
settings name when set, others left in card bubbles, max 0.618 width,
caption "Name · mm:ss" above each)
(timestamp, colored speaker, text). Right-click transcript line → copy menu.

## Keyboard Shortcuts
- Esc → back to list

## Deterministic Selectors / Accessibility Labels
- Toolbar (single row, wraps only below min width): `< Back`/`< Retour`,
  `summarize`/`résumer` (or `re-summarize`), `copy`/`copier` (tooltip "Copy…"/"Copier…") opens a dialog with copy
  choices: summary, plain transcript, transcript with time+speaker, or
  cancel, `folder`/`dossier` (hover: open-recordings tooltip), `delete`/`supprimer`
(same confirm dialog as the list rows), `transcribe`/`re-transcribe`;
`summarize` shows whenever a summary or transcript exists (running jobs replace the buttons with a localized amber status: `summarizing…`/`résumé en cours…`, queued/percent/paused for transcription, and the detail reloads when transcription finishes); an existing but
empty transcript shows "transcript is empty — no speech detected" instead of
the no-transcript hint
- Context menu on transcript turns and the summary card (right-click;
  rows opt into `Sense::click` via `ui.interact` — hover-only responses
  never fire secondary clicks): `Copy line`/`Copier la ligne`,
  `Copy with time and speaker`/`Copier avec heure et locuteur`,
  `Copy summary`/`Copier le résumé`
- UIA name: `< Recordings` — back
- UIA name: `open folder` / `copy transcript` / `summarize` | `re-summarize`
- ControlType `Edit` (no UIA name; hint "find in transcript") — sole TextEdit in the detail view
- Context menu items: `Copy line`, `Copy with time and speaker`, `Copy summary`

During recording with the Nemotron engine, live chat bubbles update every ~900 ms from mic/system.partial.jsonl; when the Sortformer model is present, each track bubble shows the current active speaker (Speaker 1, Speaker 2) from mic/system.spans.partial.jsonl, replaced by the authoritative word-attributed offline pass at stop.

## What Proves It Works
Title + transcript lines render (merged turns); `copy transcript` shows a
green `copied` hint; context menu copies `[mm:ss] Speaker: text` to clipboard.
