# Task Center + Typography/Contrast/Scrollbars Plan

> Conventions: `AGENTS.md`. Backlog B2 + B3-polish. Owner requirements:
> scrollbars whenever content overflows; font family/size per Apple standards;
> contrast per Apple standards (WCAG AA ≥ 4.5:1 for text).

**Goal:** A jobs panel for long-running tasks (parallel transcriptions with
live progress %, pause, cancel, max 2 concurrent + queue), and a typography/
contrast pass: Segoe UI (system font, real Apple-analog on Windows) with the
HIG type scale, contrast ratios unit-tested, scrollbars `VisibleWhenNeeded`.

**Design decisions**
- Fonts: load `C:\Windows\Fonts\segoeui.ttf` (+ `segoeuib.ttf` registered as
  family "Bold") at startup; silent fallback to egui defaults. Type scale per
  HIG (macOS): LargeTitle 26 / Title 20 / Headline 15 / Body 14 / Subhead 13 /
  Footnote 12 (already tokenized; keep).
- Contrast: pure `relative_luminance`/`contrast_ratio` in ui_theme + unit test
  asserting every text token on its background ≥ 4.5 (AA). Fix tokens that fail.
- Scrollbars: `ScrollBarVisibility::VisibleWhenNeeded` on session list +
  detail view; window min size already set.
- Progress: typed channel `TranscribeProgress { TrackStart{kind,duration_s},
  AsrProgress{secs}, Stage(String) }` added to `TranscribeOptions` (optional);
  string log stays for the CLI.
- Cancel: `Arc<AtomicBool>` checked in the ASR stderr loop → kill child.
- Pause: suspend/resume the python child process threads (Toolhelp32,
  `src/proc.rs`, cfg(windows)) on flag edges + pause between tracks; cancel
  works while paused (resume-then-kill).
- Scheduler (GUI): max 2 running jobs, rest queued; jobs card on top of the
  list: per-job progress bar (secs/total from meta), pause/resume, cancel.

**Tasks**
1. ui_theme: font loading + contrast fns + AA tests; scrollbars in app.rs.
2. transcribe.rs: typed progress + cancel + pause (between tracks + child
   suspend via proc.rs). Unit: progress parse; cancel flag honored (hermetic:
   cancel before start -> Err).
3. app.rs: jobs model + scheduler + tasks card UI; wire channels.
4. Verify: cargo test; GUI screenshot with 2 running + 1 queued job, pause and
   cancel exercised via UIA; contrast test green; commit; merge.
