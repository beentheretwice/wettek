# wettek backlog

Queued by the owner. Each item gets its own plan (`docs/plans/`) via the
writing-plans skill before implementation. Conventions in `AGENTS.md` apply.

## B1 — Parallel transcriptions + Vibe import

- Run multiple transcription jobs concurrently (job queue, default 2 workers —
  ASR is CPU-bound; make it configurable).
- Import Vibe (thewh1teagle/vibe) data: recordings, transcripts, summaries.
  - Known locations on this machine: `%APPDATA%/github.com.thewh1teagle.vibe`
    (config), `OneDrive - orange.com/Documents/Vibe`, HF model cache at
    `~/.cache/huggingface` (faster-whisper models — shared with wettek!).
  - First task of the plan: investigate Vibe's actual on-disk layout (db?
    json? audio format) — see the `vibe-ops` pi skill for pointers.
  - Import = register as wettek sessions (`meta.json` with `"app": "vibe-import"`)
    + convert existing transcripts/summaries to `transcript.md`/`.json`.
- Depends on B2 (task center) for the parallel-jobs UI.

## B2 — Long-running task center (progress / pause / stop)

- Unified job model for: transcription, diarization, import, future LLM passes.
- UI: jobs panel — per-job progress bar, pause/resume, cancel; non-modal.
- Progress source: ASR worker already emits `progress <secs>` stderr lines;
  percent = secs / track duration from meta.json.
- Semantics to design in the plan:
  - stop = kill child process tree, keep partial outputs, mark job cancelled;
  - pause = suspend/resume child process (Windows) or pause between tracks —
    pick the simplest honest semantics.

## B3 — Apple HIG design pass (all UI/UX)

Research seed (2026-12-04): Apple HIG (developer.apple.com/design) rests on
**Clarity, Deference, Depth** + design principles "be clear and direct",
aesthetic integrity, consistency, direct manipulation, feedback, metaphors,
user control.

Apply to wettek (egui/glow, Rust — adapt, don't cargo-cult):
- Clarity: legible type at every size (proper type scale, not ad-hoc sizes),
  precise icons or none, generous whitespace, high contrast.
- Deference: UI chrome recedes — content (recordings, transcripts, levels) is
  the star; minimal borders/fills; color used sparingly and semantically
  (red = recording only).
- Depth: clear hierarchy (record card > sessions > metadata), subtle motion
  (150–250 ms ease-out) for state changes, nothing gratuitous.
- Feedback & control: every action acknowledges immediately; destructive
  actions confirmable/undoable; full keyboard operation.
- Deliverables: a short `docs/design.md` (type scale, spacing scale, palette,
  component rules) + restyle of `src/app.rs` to match. GUI stays thin glue
  per conventions.

## Done queue

- (2026-12-04) B1 import half: Vibe import (CLI `--import-vibe` + GUI header
  button, idempotent, native-rate encode) — merged 469bbf2. Parallel
  transcription jobs still open under B2.
- (2026-12-04) B3 first pass: HIG design tokens (`src/ui_theme.rs`) + in-app
  transcript/summary viewer (view button). Motion/accessibility polish open.

- (2026-12-04) Phase 2 speaker diarization — in-process ONNX (ort load-dynamic),
  pure-Rust fbank, own clustering; merged to master (c49c9fa).

- (2026-12-04) Phase 1 transcription foundation — see
  `docs/plans/2026-12-04-transcription-diarization.md`.
