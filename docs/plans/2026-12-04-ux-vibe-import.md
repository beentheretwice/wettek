# Apple-HIG UX Pass + Vibe Import Implementation Plan

> **REQUIRED SUB-SKILL:** Use the executing-plans skill to implement this plan task-by-task.
> Conventions: `AGENTS.md` (binding). Backlog items B3 + B1.

**Goal:** Make wettek feel like a designed Mac/iOS utility (Clarity, Deference,
Depth) with transcripts viewed *inside* the app instead of "open folder in
Explorer", and import Vibe sessions (audio + diarized transcripts + summaries)
as first-class wettek sessions.

**Architecture:** Pure UI re-layering over existing state (no recorder changes):
a `ui_theme` token module + a two-view app state (List | SessionDetail). Vibe
import is a pure parser (TDD, fixture from real data) + a converter that reuses
existing pieces (hound → rubato → our Opus writer path) and writes standard
session folders, so imported sessions flow through everything we already built.

**Vibe data (investigated 2026-12-04, this machine):**
- Root: `C:\Users\LPBM7659\vibe\<Name>-<yyyymmdd-hhmmss>\`
- `audio.wav`: 16 kHz mono PCM16, single MIXED track (both sides)
- `transcript.vibe.json`: `{version, name, sourcePath, createdAt (RFC3339),
  language, modelPath, audioFile, segments: [{start, stop, text, speaker,
  words: [{start, stop, text}]}], summary?: string}` — times in **ms**,
  `speaker` = int id (already diarized), `summary` = markdown string.
- Some sessions have `segments: []` (never transcribed) — import audio only.

**Apple HIG design tokens (adapted to egui, dark):**
- Colors: window bg `#1C1C1E`, card `#2C2C2E`, separator `#3A3A3C`,
  label `#FFFFFF`, secondary label `rgba(235,235,245,.60)`, accent `#0A84FF`,
  red `#FF453A` (recording/destructive only), green `#30D158`, amber `#FFD60A`.
- Type scale: 28 large-title / 20 title / 15 headline+body / 13 subhead / 12 footnote.
- Spacing on a 4 pt grid (4/8/12/16/24); corner radius 10; no borders where a
  fill suffices (Deference); accent color only for primary actions.
- Speaker palette for transcripts: blue/green/orange/purple/pink/teal, stable
  per speaker name (hash).

---

## Phase 1 — HIG UI + in-app transcript viewer

### Task 1: `src/ui_theme.rs` tokens + restyle existing views

**TDD scenario:** Trivial/glue — compile + screenshot verification (conventions: GUI glue).

**Files:**
- Create: `src/ui_theme.rs` (color/type/spacing consts + `apply(ctx)` setting
  egui Visuals: window fill, panel fill, rounding 10, spacing 8/12, no default
  strokes on buttons, selection = accent)
- Modify: `src/main.rs` (`mod ui_theme;`, call `apply` in app creator via `cc.egui_ctx`)
- Modify: `src/app.rs` (replace ad-hoc colors/sizes with tokens; header becomes
  large-title style; record card uses card color; REC chip uses token red;
  primary button = filled accent when idle-recording action, red text reserved)

Verify: `cargo build`, launch, full-screen screenshot, compare against token list.

### Task 2: Session detail view (in-app transcript + summary)

**TDD scenario:** GUI glue + one pure helper (speaker color hash) with a unit test.

**Files:**
- Modify: `src/app.rs`:
  - `enum View { List, Detail(PathBuf) }` field `view`.
  - Session row primary click (or "view" button) → `Detail(dir)`; in Detail:
    back button ("‹ Recordings"), title (meta.title or pretty date), duration
    line, **summary.md rendered if present** (light renderer: `##`/`###` →
    heading sizes, `**bold**` inline, else body text), then transcript lines
    from `transcript.json` (speaker name colored via palette hash, timestamp
    dim, text body). "open folder" demoted to a small secondary button.
    Transcript view scrolls; 20 Hz repaint not needed (static content).
  - `fn speaker_color(name: &str) -> Color32` — stable hash → palette (unit test:
    same name → same color; different names → usually different).
- `SessionMeta` gains `#[serde(default)] pub title: Option<String>`
  (src/session.rs; show `title` in rows/detail when present).

Verify: build; UIA-invoke "view" on the transcribed session; screenshot shows
in-app transcript with colored speakers; back returns to list.

### Task 3: Checkpoint commit

`cargo test` green; screenshots archived; commit "feat: HIG design tokens +
in-app transcript/summary viewer".

---

## Phase 2 — Vibe import

### Task 4: `src/vibe.rs` parser + converter (TDD)

**Files:**
- Create: `src/vibe.rs`:
  - `#[derive(Deserialize)] pub struct VibeTranscript { name, created_at
    (rename createdAt), segments: Vec<VibeSegment>, summary: Option<String> }`,
    `VibeSegment { start: u64, stop: u64, text, speaker: Option<i64>, words }`
    (ms). `pub fn parse_vibe_json(&str) -> Result<VibeTranscript>` — pure, TDD
    with fixture `tests/fixtures/vibe_sample.json` (copy the real 14-47 file +
    a trimmed 3-segment version of Onboarding incl. summary).
  - `pub fn to_utterances(&VibeTranscript) -> Vec<Utterance>` — ms→s,
    speaker int → "Speaker {n+1}" (None → "Them"), words mapped (ms→s) — pure, TDD.
  - `pub fn import_session(vibe_dir: &Path, out_root: &Path, log) -> Result<PathBuf>`:
    create session dir from createdAt (`%Y-%m-%d_%H-%M-%S`, `-vibe` suffix on
    collision); decode audio.wav (hound, 16k mono i16) → resample 48k (existing
    rubato wrapper) → encode `system.opus` via a small writer reuse
    (refactor: expose `writer::encode_file(samples_48k, path, kind) -> (dur, bytes)`
    from write_loop's core, TDD'd by existing writer test still passing);
    write meta.json (`app: "vibe-import"`, title = vibe name, track duration);
    if segments non-empty: write transcript.json (TranscriptFile) +
    transcript.md (render_markdown, title = vibe name) + summary.md.
  - `pub fn scan_vibe_root(root: &Path) -> Vec<PathBuf>` — dirs containing
    transcript.vibe.json — pure-ish (fs), smoke-tested on fixture tree.
- Modify: `src/main.rs`: `wettek --import-vibe [path]` (default `~/vibe`),
  prints per-session results.

Verify: `cargo test` (parser/converter units); run CLI on the real `~/vibe`
into `recordings/`; imported sessions appear with titles + transcripts.

### Task 5: GUI import + polish

**Files:**
- Modify: `src/app.rs`: "import vibe" button in header (runs import on a
  background thread with the same status pattern as transcribe; rescan after);
  session rows + detail show `meta.title` when present.

Verify: UIA-invoke import; screenshot: Onboarding session listed with its name.

### Task 6: Final validation + merge

`cargo test`, both e2e, release build; README section; backlog update; merge.

---

## Risks / notes
- Vibe `audio.wav` is a MIXED track: import as the system track; diarization on
  re-transcribe will label all sides as Speaker N (no "Me" anchor) — correct.
- Imported transcripts keep Vibe's own speaker ids (mapped to "Speaker N").
- `encode_file` refactor must not change writer behavior — existing writer
  integration test is the guard.
- egui has no native markdown: the summary renderer stays intentionally minimal
  (headings, bold, paragraphs); full markdown is out of scope.
