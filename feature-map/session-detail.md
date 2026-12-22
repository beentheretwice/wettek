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
bubbles (user's "Me" turns flush-right and word-wrapped at 0.618 column width (Layout::top_down(Align::Max), bounded wrap width) in white-on-deep-accent bubbles (`user_bubble_bg`/`user_bubble_fg`/`user_bubble_hit`, AA >= 4.5) labeled with the
settings name when set, others left in card bubbles, max 0.618 width,
caption "Name · mm:ss" above each)
(timestamp, colored speaker, text; caption timestamp seeks full-session
playback, `Play this message`/`Écouter ce message` plays the single turn).
Right-click transcript line → copy menu.

## Linked parts viewer
- When a session belongs to a chain (), a  /  segmented toggle appears under the subtitle (defaults to ).
-  plays all parts on one gap-skipped timeline ( with per-part ), draws white part-boundary ticks on the scrubber, shifts Part N utterances/word timestamps by , and inserts a  divider before each new part.
-  runs  on a background thread (enabled once every part has a transcript) and writes  +  in the latest part's folder only.  citations resolve against the combined turns;  of individual parts is never overwritten.

## Recording player and synced transcript
- When a transcribed session has audio tracks, a pinned bottom transport bar
  (`player_bar`) appears below the transcript scroll area: full-width
  painter scrubber (hover/press thumb, click or drag to seek with an
  `is_scrubbing` guard so playback never fights the thumb), `Play`/`Lecture`
  / `Pause`, `-5 s` / `+15 s` skip buttons, monospace `elapsed / total`,
  and a right-aligned volume widget (native-height speaker-icon mute button (tooltip Mute/Unmute or Couper le son/Rétablir le son, painter waves/x) + spaced slider on wide windows,
  popover on narrow windows; persisted in `settings.player_volume`).
- Audio decodes on a background thread (`opus_pure::OggOpusReader` +
  `OpusDecoder` at 48 kHz, mixed with `start_offset_ms` alignment) and plays
  through a `cpal` WASAPI stream (`src/player.rs`), with allocation-free
  output callbacks, linear interpolation when the device rate differs, 12 ms raised-cosine fade-in/fade-out at clip edges (5 ms at session head/tail), and a 2.7 ms gain slew on play/pause/seek/clip-switch so message boundaries never click.
- While playing or paused mid-session, the active turn (binary search
  `active_index_at`) gets an accent border and tinted fill. When the active
  turn changes and Follow is on, the transcript smoothly scrolls that bubble
  toward the top quarter of the viewport (280 ms `ease_out_cubic`, skipped
  when Windows animations are disabled).
- Manual mouse-wheel scrolling pauses follow and reveals a `Follow
  playback`/`Suivre la lecture` chip in the find bar; clicking it resumes
  follow and jumps to the active turn.
- Clicking a bubble's timestamp seeks and plays the full session from that
  time; clicking `Play this message`/`Écouter ce message` plays only that
  utterance's range (plus a 150 ms tail) and stops at the end of the clip.

Delete (/) opens the foreground confirmation dialog (, above the viewer and player bar); confirming returns to the library and removes the selected artifacts.

## Keyboard Shortcuts
- Esc → back to list
- Space → play/pause recording (when not typing in a text field)
- Left / Right → seek -5 s / +15 s
- M → mute / unmute player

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

Each transcription run appends  in the session folder (engine, ASR mode, language target, worker stderr, timings; sanitized hotwords from  +  + Settings prompt + name,  comments stripped, max 32 phrases at alpha 1.0).

## What Proves It Works
Title + transcript lines render (merged turns); `copy transcript` shows a
green `copied` hint; context menu copies `[mm:ss] Speaker: text` to clipboard.
Tags: header shows `# tag` pills with `×` remove + `+ Étiquette`/`+ Tag` inline editor (comma-separated, Enter/Ajouter commits via `session::set_tags` into `meta.json` `tags`, max 12 tags × 32 chars, case-insensitive dedupe).

Delete dialog: native `egui::Modal` (`Surface::Dialog` frame + `Role::Dialog` style + dimmed backdrop), compact 16dp radios, right-aligned `Supprimer` (accessible white-on-red `danger_button_bg` ≥4.5:1 across all themes) + `Annuler`.

In-place editing (2026-12-18):
- Click any transcript bubble text -> multiline editor in the bubble (auto-grows to 12 rows / 40% viewport max); commit on blur or Ctrl+Enter; Esc discards.
- Click any summary line or Action-Items task text -> single-line editor; commit on blur or Enter; Esc discards.
- Hovering a modified item shows a circular-arrow revert chip at the item's end; click restores the generated text for that item only.
- Edits persist per item: transcript overlay in `meta.json` (`transcript_edits`, keyed by merged-turn start-ms); summary lines replaced in `summary.md` against the `summary.generated.md` snapshot. Citations of edited summary lines are dropped (restored on revert). Re-transcription clears transcript edits. Not available in the linked full-meeting view.
