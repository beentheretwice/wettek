# Feature: summarize

## User Path
Detail view (transcript exists) → `summarize` → status `summarizing…` →
summary card renders (Overview / Key Takeaways / Action Items / Decisions).
Or `WettekNotes --summarize <session-dir>`. The endpoint speaks OpenAI
chat/completions or the Anthropic Messages API per Settings → API format
(`endpoint_url` tolerates bases ending in /v1). Summarizing also generates a session
title (model outputs a `TITLE:` line, parsed by `split_title_summary`) that
is persisted into `meta.json` and shown in list + detail; when Settings has
"Your name" set, the system prompt carries an identity block (name +
optional respelling) so action items and decisions are attributed to the
user by name and mis-transcribed variants of the name resolve to them; the
summary follows the conversation's language unless Settings → `Summary
language` forces one (applies to the generated title too); with Settings →
"Automatic notes" enabled, stopping a recording queues transcription and
transcription completion triggers summarize automatically (full
record → transcript → summary + title chain, visible in the Tasks card).

Long transcripts (>6K chars) summarize via map-reduce: the numbered
transcript is split on turn boundaries into ~4.5K-char chunks (8-line
overlap, global `[n]` kept), each chunk maps to terse `[n]`-cited notes,
and one strict-JSON reduce call (title, overview, key_takeaways,
action_items, decisions) is assembled deterministically into `TITLE:` +
the four `##` sections (global bullet dedupe, plain `none` for empty
sections, one JSON retry then free-text fallback). Endpoints on loopback
(127.0.0.1 / localhost / ::1) accept a dummy key, so a local
llama-server needs no API key.

## Keyboard Shortcuts
None.

## Deterministic Selectors / Accessibility Labels
- UIA name: `summarize` / `re-summarize` (detail header)
- Status label: `summarizing…`
- Summary card headings rendered from `summary.md` (`## Overview` etc.)

Summaries' "## Action Items" bullets become tickable tasks (tasks.json,
done-state survives re-summaries by text match); rows show a done/total
badge and the `todo`/`à faire` filter chip keeps sessions with open tasks.

Citations (NotebookLM-style): the prompt numbers merged transcript turns
([n] [mm:ss] Speaker: text) and requires trailing [n]/[n,m] markers per
claim; strip_summary removes markers from the stored summary (inline and
trailing, keeping out-of-range bracketed numbers like years as text),
validates refs against the turn count, and persists citations.json — bad
model output degrades to "no button", never to a broken dialog.

## What Proves It Works
`summarize` on a session lacking `summary.md` writes the file via the
configured LLM (default Kimi for Coding) and the card appears without restart;
untitled sessions gain a `title` in `meta.json` (list shows it with a
relative-date prefix in the meta line); with auto-summarize on, a finished
transcription job starts summarizing without user action; errors surface in
the banner (≤120 chars, full text on hover).
