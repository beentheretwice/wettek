# Feature: library-list

Row click opens the detail view via a manual layer-aware hit test: the
click fires only when the pointer sits inside the row rect AND egui's
layer stack puts the background panel on top at that point
(`click_on_top_layer`) — clicks over covering windows/popups never leak
to the list behind.

## User Path
Launch `WettekNotes` → List view → "Note list"/"Liste des notes" header, filter chips left + grouped date-range dropdown button right (`All dates`/`Toutes les dates`, `1 week`/`1 semaine`, `2 weeks`/`2 semaines`, `1 month`/`1 mois`, `3 months`/`3 mois`, `6 months`/`6 mois`), full-width search field below (placeholder "Search…"/"Rechercher…"); at window width >=1024dp the list lives in a 360-440dp left pane beside the detail pane with the open row highlighted (accent border + 18% accent tint);
row actions: `view`, context menu (right-click) → "Open folder" / "Copy folder path".

## Keyboard Shortcuts
- Ctrl+F → focus search field

The list is virtualized (ScrollArea::show_rows with a token-derived uniform
row stride) — thousands of recordings render in O(viewport) memory; the
transcript uses chunked infinite scroll (60-turn chunks auto-extend near the
bottom, find-navigation force-extends to its target).

## Deterministic Selectors / Accessibility Labels
- ControlType `Edit` (no UIA name; placeholder "Search…"/"Rechercher…") — sole TextEdit in the list view
- ComboBox `All dates`/`Toutes les dates` (tooltip `Filter by date`/`Filtrer par date`) — grouped date-range menu
- UIA name: `transcribed` / `summarized` / `todo` / `clear` — filter chips
  (ON = accent fill + white text, OFF = card fill + secondary text)
- Row click anywhere opens the detail (pointing-hand cursor + "Open this recording" tooltip; no per-row buttons); `transcribe`/`re-transcribe`
  (`transcrire`/`retranscrire`, re-runs overwrite transcript files); `delete`/
  `supprimer` opens a confirm dialog with vertical radios — `Summary only`,
  `Summary + transcript`, `Summary + transcript + recording` — and danger
  `Delete` + `Cancel`; success banners are green with the dismiss × on the
  left; row title label = session title, or the
  relative date for untitled sessions (`Today 15:03` / `Friday 15:31` /
  `04 Dec 15:31`, localized; `src/humantime.rs`); titled rows carry a
  relative-date prefix in the meta line; meetings recorded from a detected
  call also show their `meeting_app` badge (`Teams`, `Google Meet`, `Zoom`)
  in accent color before the duration; durations are humanized (`32 s`,
  `49 min`, `1 h 5 min`); size shows a single total with the per-track
  breakdown in its hover tooltip; task counts render as filled pills
  (accent = open items, green = all done)
- UIA name: `transcribe` — visible only when no transcript and no job

## Linked parts (rejoined meetings)
- When a detected call starts within 60 minutes () with the same  and normalized title as a finished recording, Notes offers  (primary) /  /  in the meeting prompt card. With auto-record on, Part N links automatically ( in the new part's  only) and shows a top banner; Part 1's folder is never modified.
- Linked chains render as one parent row with summed duration/bytes/tasks and a  painter-triangle pill. Clicking the pill expands indented  /  child rows inline (virtualized with the same ); clicking a child opens that exact part ( default), clicking the parent opens the latest part.
- Right-clicking a linked part offers  (), restoring separate rows without touching other parts.

## What Proves It Works
Empty state shows "No recordings yet" + Start/Import actions; chip `transcribed`
hides rows whose `transcript.md` is missing; search "roaming" lists content-hit
chips with match counts.
Wide empty state: shows the Notes pen logo (rounded card tile) + `Select a note`/`Sélectionnez une note` and note-first hint (no recorder waveform).
Tag filter: `Étiquettes`/`Tags` ComboBox next to the date filter lists `# tag (count)` sorted by frequency; `Clear`/`effacer` resets status chips + date + tag. Rows show up to 3 `# tag` pills + `+N`.
