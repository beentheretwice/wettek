# Transcription + Speaker Diarization Implementation Plan

> **REQUIRED SUB-SKILL:** Use the executing-plans skill to implement this plan task-by-task.

**Goal:** Add `wettek --transcribe <session>` producing a speaker-attributed, word-timed transcript (`transcript.md` + `transcript.json`) per recording session — mic track labeled "Me", system track diarized into "Speaker 1..N" — fully local (privacy-first).

**Architecture:** Rust orchestrates two external tools and merges their outputs. ASR: `faster-whisper` via `tools/transcribe.py` (built-in Silero VAD, word timestamps, `initial_prompt` vocab bias). Diarization: `sherpa-onnx-offline-speaker-diarization.exe` (pyannote-segmentation-3.0 ONNX + CAMPPlus embedding + clustering; no HF token, CPU). Merge: per-track segments shifted by per-track start offsets, diarization labels assigned to system segments by max temporal overlap, sorted into one timeline. Voice enrollment (names) and LLM summaries/owners are explicit follow-ups, NOT in this plan.

**Tech Stack:** Rust (existing wettek crate), Python 3.13 + faster-whisper 1.2.1 (model `small` already in HF cache), sherpa-onnx v2.0.3 static win-x64, ffmpeg (on PATH), Windows SAPI for test speech synthesis.

**Coding conventions (binding for every task):** the repo's `AGENTS.md` is the
canonical copy — read it first. Summary: functional core / imperative shell
(pure logic in `transcript.rs`/`diarize.rs`, thin I/O shells); no trait-object
DI or mocks — seams are channels, processes, pure functions; traits only when a
second real implementation exists; typed errors, threads never panic, files
always finalized; UI thread never blocks; red-green TDD for pure logic,
hermetic `cargo test`, external-tool tests are `#[ignore]`d e2e; GUI = thin
glue verified by compile + screenshot.

**Context for the executor (zero-knowledge assumed):**
- Repo: `C:\Users\LPBM7659\wettek` (git repo, single branch `master`). Work on branch `feat/transcription`.
- Shell is git-bash; PowerShell available via `powershell -Command`. Python is `python` (3.13.12). `ffmpeg`/`ffprobe` on PATH.
- Existing code map: `src/main.rs` (CLI dispatch + selftest), `src/session.rs` (`SessionMeta`, `TrackMeta`, `TrackKind`, `write_meta`, `scan_sessions`), `src/writer.rs` (`run_writer` encoder thread), `src/recorder.rs` (spawns threads, `finalize_session` writes meta), `src/app.rs` (egui UI, `session_row` renders each session).
- `cargo test` must stay hermetic: anything needing Python/models/sherpa is `#[ignore]`d and run explicitly.
- Commit after every task. Never commit `recordings/`, `tools/diarize/`, `tools/models/`, `__pycache__`.

---

## Phase 1 — Transcription foundation ("Me" vs "Them")

### Task 1: Branch + Python deps

**TDD scenario:** Trivial change — use judgment (env setup, no test).

**Files:**
- Modify: `.gitignore`
- Create: `requirements.txt`

**Step 1: Branch and deps**

```bash
cd /c/Users/LPBM7659/wettek
git checkout -b feat/transcription
python -m pip install --user faster-whisper==1.2.1
python -c "from faster_whisper import WhisperModel; print('faster-whisper OK')"
```
Expected: `faster-whisper OK` (first import may take ~10 s).

**Step 2: Files**

`requirements.txt`:
```
faster-whisper==1.2.1
```

Append to `.gitignore`:
```
tools/diarize/
tools/models/
__pycache__/
*.pyc
```

**Step 3: Commit**

```bash
git add .gitignore requirements.txt
git commit -m "chore: transcription deps (faster-whisper)"
```

---

### Task 2: `tools/transcribe.py` — ASR worker

**TDD scenario:** New feature — verified by direct run against synthesized speech (Python side has no test framework here; the Rust e2e in Task 5 covers it end-to-end).

**Files:**
- Create: `tools/transcribe.py`
- Create: `vocab.txt`

**Step 1: Write the script**

`tools/transcribe.py`:
```python
#!/usr/bin/env python3
"""wettek ASR worker: one audio file -> JSON with segments + word timestamps.

Usage:
  python tools/transcribe.py INPUT OUTPUT_JSON [--model small] [--language en] [--prompt-file vocab.txt]

faster-whisper decodes ogg/opus directly (PyAV). VAD (Silero) skips non-speech,
which is the main anti-hallucination lever. Progress lines go to stderr so the
Rust parent can display them.
"""
import argparse
import json
import sys


def main() -> int:
    p = argparse.ArgumentParser()
    p.add_argument("input")
    p.add_argument("output")
    p.add_argument("--model", default="small")
    p.add_argument("--language", default=None, help="ISO code; default = auto-detect")
    p.add_argument("--prompt-file", default=None, help="text file used as initial_prompt (names/jargon bias)")
    args = p.parse_args()

    prompt = None
    if args.prompt_file:
        try:
            with open(args.prompt_file, encoding="utf-8") as f:
                prompt = f.read().strip() or None
        except OSError:
            prompt = None

    from faster_whisper import WhisperModel

    model = WhisperModel(args.model, device="cpu", compute_type="int8")
    segments, info = model.transcribe(
        args.input,
        vad_filter=True,
        vad_parameters={"min_silence_duration_ms": 500},
        word_timestamps=True,
        beam_size=5,
        initial_prompt=prompt,
        language=args.language,
    )

    out = {
        "language": info.language,
        "language_probability": round(info.language_probability, 3),
        "segments": [],
    }
    for seg in segments:
        out["segments"].append(
            {
                "start": round(seg.start, 3),
                "end": round(seg.end, 3),
                "text": seg.text.strip(),
                "words": [
                    {
                        "start": round(w.start, 3),
                        "end": round(w.end, 3),
                        "word": w.word,
                        "prob": round(w.probability, 3),
                    }
                    for w in (seg.words or [])
                ],
            }
        )
        print(f"progress {seg.end:.1f}", file=sys.stderr, flush=True)

    with open(args.output, "w", encoding="utf-8") as f:
        json.dump(out, f, ensure_ascii=False, indent=1)
    print(f"done segments={len(out['segments'])} lang={info.language}", file=sys.stderr, flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
```

`vocab.txt` (repo root; user-editable bias list, safe to extend):
```
wettek, Odoo, Ultraprint, odooskillz
```

**Step 2: Synthesize test speech and run (verification)**

```bash
cd /c/Users/LPBM7659/wettek
powershell -Command "Add-Type -AssemblyName System.Speech; \$s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \$s.SelectVoice('Microsoft Zira Desktop'); \$s.SetOutputToWaveFile('C:\Users\LPBM7659\AppData\Local\Temp\zira.wav'); \$s.Speak('Hello team, this is the weekly sync. I will send the report tomorrow.'); \$s.Dispose()"
python tools/transcribe.py /c/Users/LPBM7659/AppData/Local/Temp/zira.wav /c/Users/LPBM7659/AppData/Local/Temp/zira.json --model small --prompt-file vocab.txt
python -c "import json; d=json.load(open(r'C:\Users\LPBM7659\AppData\Local\Temp\zira.json')); print(d['language'], len(d['segments'])); print(d['segments'][0]['text'])"
```
Expected: `done segments=1 lang=en` then `en 1 Hello team, this is the weekly sync. I will send the report tomorrow.` (minor wording drift OK; must contain "report tomorrow"). First run may download the `small` model — already cached on this machine (464 MB in `~/.cache/huggingface`).

**Step 3: Commit**

```bash
git add tools/transcribe.py vocab.txt
git commit -m "feat: faster-whisper ASR worker script"
```

---

### Task 3: `src/transcript.rs` — types, merge, markdown (pure logic, full TDD)

**TDD scenario:** New feature — full TDD cycle.

**Files:**
- Create: `src/transcript.rs`
- Modify: `src/main.rs` (add `mod transcript;` to the module list)

**Step 1: Write the failing tests**

Create `src/transcript.rs` with ONLY this content first:

```rust
//! Merged, speaker-attributed transcripts.
//!
//! Pure data + logic: parsing per-track ASR JSON, shifting by per-track start
//! offsets, assigning speaker labels, rendering markdown. No I/O beyond types,
//! so everything here is unit-testable without models or Python.
```

Run: `cargo test transcript 2>&1 | tail -3`
Expected: compiles, 0 tests run.

**Step 2: Add types + failing tests**

Append to `src/transcript.rs`:

```rust
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

#[derive(Debug, Clone, Deserialize)]
pub struct Word {
    pub start: f64,
    pub end: f64,
    pub word: String,
    #[serde(default)]
    pub prob: f32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Segment {
    pub start: f64,
    pub end: f64,
    pub text: String,
    #[serde(default)]
    pub words: Vec<Word>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TrackTranscript {
    #[serde(default)]
    pub language: String,
    #[serde(default)]
    pub segments: Vec<Segment>,
}

pub fn parse_track_json(json: &str) -> Result<TrackTranscript> {
    serde_json::from_str(json).map_err(|e| Error::Device(format!("bad transcript json: {e}")))
}

/// One line of the merged transcript.
#[derive(Debug, Clone, Serialize)]
pub struct Utterance {
    pub start: f64,
    pub end: f64,
    pub speaker: String,
    pub text: String,
    pub words: Vec<Word>,
}

/// A labeled time span from diarization (seconds).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpeakerSpan {
    pub start: f64,
    pub end: f64,
    pub speaker: u32,
}

/// Merge mic + system transcripts into one timeline.
///
/// `mic_offset`/`sys_offset` shift each track's local timestamps to session
/// time (capture threads start a few hundred ms apart). System segments get
/// `speaker_labels` when diarization ran (index-aligned with `system.segments`),
/// otherwise the generic "Them".
pub fn merge(
    mic: &TrackTranscript,
    mic_offset: f64,
    system: &TrackTranscript,
    sys_offset: f64,
    speaker_labels: Option<&[String]>,
) -> Vec<Utterance> {
    let mut out: Vec<Utterance> = Vec::new();
    for seg in &mic.segments {
        out.push(Utterance {
            start: seg.start + mic_offset,
            end: seg.end + mic_offset,
            speaker: "Me".to_string(),
            text: seg.text.clone(),
            words: seg.words.clone(),
        });
    }
    for (i, seg) in system.segments.iter().enumerate() {
        let speaker = speaker_labels
            .and_then(|l| l.get(i).cloned())
            .unwrap_or_else(|| "Them".to_string());
        out.push(Utterance {
            start: seg.start + sys_offset,
            end: seg.end + sys_offset,
            speaker,
            text: seg.text.clone(),
            words: seg.words.clone(),
        });
    }
    out.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// `**[mm:ss] Speaker:** text` per line, with a small header.
pub fn render_markdown(utterances: &[Utterance], title: &str) -> String {
    let mut md = format!("# {title}\n\n");
    for u in utterances {
        let s = u.start.max(0.0).round() as u64;
        let (h, m, sec) = (s / 3600, (s % 3600) / 60, s % 60);
        let stamp = if h > 0 { format!("{h}:{m:02}:{sec:02}") } else { format!("{m:02}:{sec:02}") };
        md.push_str(&format!("**[{stamp}] {}:** {}\n\n", u.speaker, u.text));
    }
    md
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIC_JSON: &str = r#"{
      "language": "en",
      "segments": [
        {"start": 1.0, "end": 3.0, "text": "Hello team.", "words": [
          {"start": 1.0, "end": 1.4, "word": " Hello", "prob": 0.9},
          {"start": 1.5, "end": 2.9, "word": " team.", "prob": 0.8}]},
        {"start": 10.0, "end": 12.0, "text": "Any questions?", "words": []}
      ]}"#;

    const SYS_JSON: &str = r#"{
      "language": "en",
      "segments": [
        {"start": 4.0, "end": 6.0, "text": "Hi, glad to be here.", "words": []},
        {"start": 7.0, "end": 9.0, "text": "The deploy is done.", "words": []}
      ]}"#;

    #[test]
    fn parse_track_json_ok() {
        let t = parse_track_json(MIC_JSON).unwrap();
        assert_eq!(t.segments.len(), 2);
        assert_eq!(t.segments[0].words.len(), 2);
        assert!((t.segments[0].words[1].prob - 0.8).abs() < 1e-6);
    }

    #[test]
    fn parse_track_json_rejects_garbage() {
        assert!(parse_track_json("not json").is_err());
    }

    #[test]
    fn merge_orders_by_shifted_time_and_labels() {
        let mic = parse_track_json(MIC_JSON).unwrap();
        let sys = parse_track_json(SYS_JSON).unwrap();
        // mic started 0.5 s after session start, system 0.2 s after.
        let merged = merge(&mic, 0.5, &sys, 0.2, None);
        let texts: Vec<&str> = merged.iter().map(|u| u.text.as_str()).collect();
        assert_eq!(
            texts,
            vec!["Hello team.", "Hi, glad to be here.", "The deploy is done.", "Any questions?"]
        );
        assert_eq!(merged[0].speaker, "Me");
        assert_eq!(merged[1].speaker, "Them");
        assert!((merged[0].start - 1.5).abs() < 1e-9);
        assert!((merged[1].start - 4.2).abs() < 1e-9);
    }

    #[test]
    fn merge_applies_diarization_labels() {
        let mic = parse_track_json(MIC_JSON).unwrap();
        let sys = parse_track_json(SYS_JSON).unwrap();
        let labels = vec!["Speaker 2".to_string(), "Speaker 1".to_string()];
        let merged = merge(&mic, 0.0, &sys, 0.0, Some(&labels));
        assert_eq!(merged[1].speaker, "Speaker 2"); // first system segment
        assert_eq!(merged[2].speaker, "Speaker 1");
    }

    #[test]
    fn markdown_renders_header_and_lines() {
        let mic = parse_track_json(MIC_JSON).unwrap();
        let sys = parse_track_json(SYS_JSON).unwrap();
        let merged = merge(&mic, 0.0, &sys, 0.0, None);
        let md = render_markdown(&merged, "Session 2026-12-04");
        assert!(md.starts_with("# Session 2026-12-04\n"));
        assert!(md.contains("**[00:01] Me:** Hello team."));
        assert!(md.contains("**[00:04] Them:** Hi, glad to be here."));
    }
}
```

Add `mod transcript;` to `src/main.rs` (alphabetical, after `mod session;`... keep list sorted: app, audio, error, recorder, session, transcript, writer).

**Step 3: Run tests**

Run: `cargo test transcript 2>&1 | tail -8`
Expected: `test result: ok. 5 passed` (plus the pre-existing 9 still passing on full `cargo test`).

Note: `SpeakerSpan` is unused until Task 8 — add `#[allow(dead_code)]` on it for now and remove that in Task 8.

**Step 4: Commit**

```bash
git add src/transcript.rs src/main.rs
git commit -m "feat: transcript types, two-track merge, markdown render"
```

---

### Task 4: Per-track start offsets in meta.json

**Why:** capture threads start ~100–500 ms apart; merging tracks without offsets can swap the order of rapid exchanges. The writer records when its first audio chunk arrived relative to session start.

**TDD scenario:** Modifying tested code — run existing tests first (`cargo test` = 14 green), then extend the writer test.

**Files:**
- Modify: `src/session.rs` (`TrackMeta` gains `start_offset_ms`)
- Modify: `src/writer.rs` (`run_writer` takes session start `Instant`, measures first chunk)
- Modify: `src/recorder.rs` (passes the start `Instant` to writers)
- Modify: `src/recorder.rs` `finalize_session` (already copies meta — no change needed beyond compile)

**Step 1: Extend the failing test first**

In `src/writer.rs` test `writer_produces_decodable_ogg`, change the `run_writer` call and add an assertion:

```rust
        let t0 = std::time::Instant::now();
        std::thread::sleep(std::time::Duration::from_millis(120)); // fake init delay
        let handle = std::thread::spawn(move || {
            run_writer(TrackKind::Mic, path2, "test-mic".into(), rx, etx, dropped, t0);
        });
```
and after collecting `meta`:
```rust
        assert!(meta.start_offset_ms >= 100, "offset {} should reflect pre-first-chunk delay", meta.start_offset_ms);
```

Run: `cargo test writer 2>&1 | tail -5`
Expected: FAIL — `run_writer` arity mismatch / no field `start_offset_ms`.

**Step 2: Implement**

`src/session.rs` — add to `TrackMeta` (after `dropped_chunks`):
```rust
    /// When this track's first audio chunk arrived, ms after session start.
    /// Used to align tracks in the merged transcript. 0 for old sessions.
    #[serde(default)]
    pub start_offset_ms: u64,
```
Fix the existing `TrackMeta` literal in `session.rs` tests: add `start_offset_ms: 0,`.

`src/writer.rs`:
- `run_writer` signature: add `session_start: std::time::Instant` as last parameter; pass through to `write_loop`.
- `write_loop` signature: add `session_start: std::time::Instant`.
- In `write_loop`, before the `while let Ok(chunk) = rx.recv()` loop:
```rust
    let mut first_chunk_ms: Option<u64> = None;
```
  as first statement inside the loop body:
```rust
        if first_chunk_ms.is_none() {
            first_chunk_ms = Some(session_start.elapsed().as_millis() as u64);
        }
```
- `write_loop` returns `(f64, i32, u64)` (add `first_chunk_ms.unwrap_or(0)`); update the `Ok(...)` construction in `run_writer` to set `start_offset_ms` (both the success path and the error path, where it is `0`).

`src/recorder.rs`:
- In `start()`, before spawning: `let t0 = std::time::Instant::now();`
- Pass `t0` as the last argument in the `run_writer(...)` call inside the spawn closure (`Instant` is `Copy`).

**Step 3: Run tests**

Run: `cargo test 2>&1 | tail -4`
Expected: all green (14 tests), including the new offset assertion.

**Step 4: Commit**

```bash
git add src/session.rs src/writer.rs src/recorder.rs
git commit -m "feat: record per-track start offsets for transcript alignment"
```

---

### Task 5: `src/transcribe.rs` orchestrator + `--transcribe` CLI + e2e

**TDD scenario:** New feature — unit-test path resolution/arg building; full pipeline verified by an `#[ignore]`d e2e using SAPI + ffmpeg + the real model.

**Files:**
- Create: `src/transcribe.rs`
- Modify: `src/main.rs` (`mod transcribe;` + CLI dispatch)
- Create: `tests/e2e_transcribe.rs`

**Step 1: Write `src/transcribe.rs`**

```rust
//! Transcription orchestration: runs the Python ASR worker per track, merges
//! results into transcript.md / transcript.json inside the session folder.
//!
//! Everything is local: faster-whisper (CPU, int8) + models in the HF cache.
//! Progress is reported through a callback so both the CLI and the GUI can
//! display it without this module knowing about either.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::Serialize;

use crate::error::{Error, Result};
use crate::session::{SessionMeta, TrackKind};
use crate::transcript::{self, Utterance};

#[derive(Debug, Clone)]
pub struct TranscribeOptions {
    pub model: String,          // "small" default; "large-v3-turbo" for quality
    pub language: Option<String>,
}

impl Default for TranscribeOptions {
    fn default() -> Self {
        Self { model: "small".into(), language: None }
    }
}

#[derive(Debug, Serialize)]
pub struct TranscriptFile {
    pub session: String,
    pub model: String,
    pub utterances: Vec<Utterance>,
}

/// Locate tools/transcribe.py next to the exe (installed layout) or in cwd
/// (development layout).
pub fn find_worker_script() -> Result<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("tools").join("transcribe.py"));
            // target/debug/wettek.exe -> repo root is two levels up
            candidates.push(dir.join("..").join("..").join("tools").join("transcribe.py"));
        }
    }
    candidates.push(PathBuf::from("tools").join("transcribe.py"));
    candidates
        .into_iter()
        .find(|p| p.is_file())
        .ok_or_else(|| Error::Device("tools/transcribe.py not found".into()))
}

fn run_asr(python: &str, script: &Path, input: &Path, output: &Path, opts: &TranscribeOptions, log: &mut dyn FnMut(String)) -> Result<()> {
    let mut cmd = Command::new(python);
    cmd.arg(script).arg(input).arg(output).arg("--model").arg(&opts.model);
    if let Some(lang) = &opts.language {
        cmd.arg("--language").arg(lang);
    }
    let vocab = PathBuf::from("vocab.txt");
    if vocab.is_file() {
        cmd.arg("--prompt-file").arg(&vocab);
    }
    cmd.stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| {
        Error::Device(format!("cannot start python ('{python}'): {e}. Install Python 3 + `pip install -r requirements.txt`"))
    })?;
    // Stream stderr progress lines.
    if let Some(err) = child.stderr.take() {
        use std::io::{BufRead, BufReader};
        for line in BufReader::new(err).lines() {
            if let Ok(l) = line {
                log(l);
            }
        }
    }
    let status = child.wait()?;
    if !status.success() {
        return Err(Error::Device(format!("ASR worker failed on {} (status {status})", input.display())));
    }
    Ok(())
}

/// Transcribe every track of a session, write transcript.json + transcript.md.
/// `diarized_labels`: system-track speaker labels (Phase 2); None = "Them".
pub fn transcribe_session(
    dir: &Path,
    opts: &TranscribeOptions,
    diarized_labels: Option<Vec<String>>,
    log: &mut dyn FnMut(String),
) -> Result<(PathBuf, PathBuf)> {
    let meta_raw = fs::read_to_string(dir.join("meta.json"))
        .map_err(|_| Error::Device(format!("{} has no meta.json (not a finished session?)", dir.display())))?;
    let meta: SessionMeta = serde_json::from_str(&meta_raw)
        .map_err(|e| Error::Device(format!("corrupt meta.json: {e}")))?;

    let script = find_worker_script()?;
    let python = std::env::var("WETTEK_PYTHON").unwrap_or_else(|_| "python".to_string());
    let work = dir.join(".work");
    fs::create_dir_all(&work)?;

    let mut parsed = std::collections::HashMap::new();
    for (kind, tmeta) in &meta.tracks {
        let audio = dir.join(&tmeta.file);
        if !audio.is_file() {
            log(format!("skipping {kind:?}: {} missing", tmeta.file));
            continue;
        }
        let out = work.join(format!("{}.json", kind.label()));
        log(format!("transcribing {} ({:.0}s, model {})…", kind.label(), tmeta.duration_s, opts.model));
        run_asr(&python, &script, &audio, &out, opts, log)?;
        let json = fs::read_to_string(&out)?;
        parsed.insert(*kind, transcript::parse_track_json(&json)?);
    }
    if parsed.is_empty() {
        return Err(Error::Device("no audio tracks to transcribe".into()));
    }

    let empty = transcript::TrackTranscript { language: String::new(), segments: Vec::new() };
    let offset = |k: TrackKind| -> f64 {
        meta.track(k).map(|t| t.start_offset_ms as f64 / 1000.0).unwrap_or(0.0)
    };
    let mic = parsed.get(&TrackKind::Mic).unwrap_or(&empty);
    let sys = parsed.get(&TrackKind::System).unwrap_or(&empty);
    let merged = transcript::merge(mic, offset(TrackKind::Mic), sys, offset(TrackKind::System), diarized_labels.as_deref());

    let title = format!("Session {}", dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
    let md_path = dir.join("transcript.md");
    fs::write(&md_path, transcript::render_markdown(&merged, &title))?;
    let json_path = dir.join("transcript.json");
    let tf = TranscriptFile { session: title, model: opts.model.clone(), utterances: merged };
    fs::write(&json_path, serde_json::to_string_pretty(&tf).map_err(|e| Error::Device(e.to_string()))?)?;
    log(format!("wrote {} and {}", md_path.display(), json_path.display()));
    Ok((md_path, json_path))
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_worker_script_from_repo_root() {
        // Tests run with cwd = crate root, where tools/transcribe.py exists.
        assert!(super::find_worker_script().is_ok());
    }
}
```

Add to `src/main.rs` module list: `mod transcribe;`.

**Step 2: Run unit test**

Run: `cargo test transcribe 2>&1 | tail -4`
Expected: `finds_worker_script_from_repo_root ... ok`.

**Step 3: CLI dispatch in `src/main.rs`**

Insert before the `--selftest` block in `main()`:

```rust
    if let Some(pos) = args.iter().position(|a| a == "--transcribe") {
        let Some(dir) = args.get(pos + 1) else {
            eprintln!("usage: wettek --transcribe <session-dir> [--model NAME] [--language CODE]");
            std::process::exit(2);
        };
        let opts = transcribe::TranscribeOptions {
            model: arg_value(&args, "--model").unwrap_or_else(|| "small".into()),
            language: arg_value(&args, "--language"),
        };
        let mut log = |l: String| eprintln!("[transcribe] {l}");
        return match transcribe::transcribe_session(std::path::Path::new(dir), &opts, None, &mut log) {
            Ok((md, _)) => {
                println!("transcript: {}", md.display());
                Ok(())
            }
            Err(e) => {
                eprintln!("transcription failed: {e}");
                std::process::exit(1);
            }
        };
    }
```

Verify: `cargo build 2>&1 | grep -E "^error" ; ./target/debug/wettek.exe --transcribe recordings/2026-12-04_15-21-12 --model small 2>&1 | tail -5`
Expected: progress lines then `transcript: recordings\2026-12-04_15-21-12\transcript.md`; open the .md and eyeball that lines alternate Me/Them plausibly.

**Step 4: e2e test with synthesized speech**

Create `tests/e2e_transcribe.rs`:

```rust
//! End-to-end: synthesize two voices (SAPI), build a fake two-track session,
//! run the real CLI. Needs Python + faster-whisper + ffmpeg. Ignored by default.
//! Run: cargo test --test e2e_transcribe -- --ignored --nocapture

use std::fs;
use std::path::Path;
use std::process::Command;

fn ps(cmd: &str) {
    let status = Command::new("powershell")
        .args(["-Command", cmd])
        .status()
        .expect("powershell");
    assert!(status.success(), "powershell failed: {cmd}");
}

fn synth(voice: &str, text: &str, out: &Path) {
    let cmd = format!(
        "Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
         $s.SelectVoice('{voice}'); $s.SetOutputToWaveFile('{}'); $s.Speak('{text}'); $s.Dispose()",
        out.display()
    );
    ps(&cmd);
}

fn to_opus(wav: &Path, opus: &Path) {
    let status = Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-i"])
        .arg(wav)
        .args(["-ac", "1", "-ar", "48000", "-c:a", "libopus", "-b:a", "32k"])
        .arg(opus)
        .status()
        .expect("ffmpeg");
    assert!(status.success());
}

#[test]
#[ignore]
fn transcribe_two_track_session() {
    let root = std::env::temp_dir().join(format!("wettek-e2e-{}", std::process::id()));
    let dir = root.join("2026-12-04_12-00-00");
    fs::create_dir_all(&dir).unwrap();

    let mic_wav = root.join("mic.wav");
    let sys_wav = root.join("sys.wav");
    synth("Microsoft Zira Desktop", "Hello team, this is the weekly sync. I will send the report tomorrow.", &mic_wav);
    synth("Microsoft David Desktop", "Thanks. The deployment is finished and the client approved it.", &sys_wav);
    to_opus(&mic_wav, &dir.join("mic.opus"));
    to_opus(&sys_wav, &dir.join("system.opus"));
    fs::write(
        dir.join("meta.json"),
        r#"{"app":"wettek-test","started_at":"2026-12-04T12:00:00+00:00","stopped_at":"2026-12-04T12:00:20+00:00","paused_s":0.0,
            "tracks":[["mic",{"file":"mic.opus","device":"sapi","duration_s":7.0,"bytes":1,"sample_rate":48000,"bitrate_bps":32000,"dropped_chunks":0,"start_offset_ms":0}],
                      ["system",{"file":"system.opus","device":"sapi","duration_s":7.0,"bytes":1,"sample_rate":48000,"bitrate_bps":32000,"dropped_chunks":0,"start_offset_ms":200}]]}"#,
    )
    .unwrap();

    let status = Command::new(env!("CARGO_BIN_EXE_wettek"))
        .arg("--transcribe")
        .arg(&dir)
        .arg("--model")
        .arg("small")
        .status()
        .expect("run wettek");
    assert!(status.success());

    let md = fs::read_to_string(dir.join("transcript.md")).unwrap();
    let lower = md.to_lowercase();
    assert!(lower.contains("**[") && lower.contains("] me:**"), "no Me line:\n{md}");
    assert!(lower.contains("] them:**"), "no Them line:\n{md}");
    assert!(lower.contains("report") , "mic content missing:\n{md}");
    assert!(lower.contains("deployment"), "system content missing:\n{md}");

    fs::remove_dir_all(&root).ok();
}
```

Run: `cargo test --test e2e_transcribe -- --ignored --nocapture 2>&1 | tail -6`
Expected: `test transcribe_two_track_session ... ok` (~1–2 min: model load + 2 tracks on CPU).

**Step 5: Commit**

```bash
git add src/transcribe.rs src/main.rs tests/e2e_transcribe.rs
git commit -m "feat: --transcribe CLI (faster-whisper, Me/Them merge)"
```

---

### Task 6: GUI transcribe button + status

**TDD scenario:** GUI glue — covered by compile + manual screenshot verification (logic core already tested).

**Files:**
- Modify: `src/app.rs`

**Step 1: Implement**

In `src/app.rs`:

Add fields to `WettekApp`:
```rust
    transcribe_status: std::collections::HashMap<PathBuf, String>,
    transcribe_done_rx: std::sync::mpsc::Receiver<(PathBuf, Result<std::path::PathBuf, String>)>,
    transcribe_done_tx: std::sync::mpsc::Sender<(PathBuf, Result<std::path::PathBuf, String>)>,
```
Initialize in `new()`:
```rust
        let (dtx, drx) = std::sync::mpsc::channel();
```
and set `transcribe_status: Default::default(), transcribe_done_rx: drx, transcribe_done_tx: dtx,`.

At the top of `handle_events`, drain completions:
```rust
        while let Ok((dir, result)) = self.transcribe_done_rx.try_recv() {
            match result {
                Ok(_) => { self.transcribe_status.insert(dir, "transcript ready".into()); }
                Err(e) => { self.banner = Some(format!("transcription failed: {e}")); self.transcribe_status.remove(&dir); }
            }
        }
```

Add a method:
```rust
    fn start_transcribe(&mut self, dir: PathBuf) {
        if self.transcribe_status.contains_key(&dir) {
            return;
        }
        self.transcribe_status.insert(dir.clone(), "transcribing…".into());
        let tx = self.transcribe_done_tx.clone();
        std::thread::spawn(move || {
            let opts = crate::transcribe::TranscribeOptions::default();
            let mut log = |_line: String| {}; // GUI shows a spinner, not a log
            let res = crate::transcribe::transcribe_session(&dir, &opts, None, &mut log)
                .map(|(md, _)| md)
                .map_err(|e| e.to_string());
            let _ = tx.send((dir, res));
        });
    }
```

In `session_row` (make it a method `fn session_row(&mut self, ui:…)` and update the call site in `session_list` to `self.session_row(ui, session);`), inside the right-to-left layout, BEFORE the `open` button:
```rust
                    let tpath = session.dir.join("transcript.md");
                    if tpath.is_file() {
                        if ui.small_button("transcript").clicked() {
                            open_path(&tpath);
                        }
                    } else if let Some(status) = self.transcribe_status.get(&session.dir) {
                        ui.label(RichText::new(status).small().color(AMBER));
                    } else if session.meta.is_some() {
                        if ui.small_button("transcribe").clicked() {
                            self.start_transcribe(session.dir.clone());
                        }
                    }
```
Also while any transcription is running, keep repainting: in the `State::Idle` repaint arm add:
```rust
                if !self.transcribe_status.is_empty() && self.transcribe_status.values().any(|s| s == "transcribing…") {
                    ctx.request_repaint_after(Duration::from_millis(500));
                }
```

**Step 2: Verify**

```bash
cargo build 2>&1 | grep -E "^error" -A4
cargo test 2>&1 | tail -3
```
Then launch `cargo run`, click `transcribe` on the user's 51-second session (`2026-12-04_15-21-12`), wait for "transcript ready", click `transcript`, confirm the markdown opens and reads sensibly. Screenshot for the record:
```bash
powershell -ExecutionPolicy Bypass -File "C:\Users\LPBM7659\.pi\agent\skills\screenshot\scripts\take_screenshot.ps1" -Mode temp
```

**Step 3: Commit**

```bash
git add src/app.rs
git commit -m "feat: transcribe button + status in session list"
```

**>>> PHASE 1 CHECKPOINT:** `cargo test` green, e2e green, GUI transcribe works on a real session. Review transcript quality on the real 51 s session before Phase 2.

---

## Phase 2 — Diarization ("Them" → "Speaker 1..N")

### Task 7: Download sherpa-onnx + models, smoke test

**TDD scenario:** Trivial/env — verified by a smoke run with expected speaker count.

**Files:**
- Create: `tools/get-diarization.ps1`

**Step 1: Write the download script**

```powershell
# tools/get-diarization.ps1 — fetch sherpa-onnx + diarization models (one-time, ~60 MB)
$ErrorActionPreference = "Stop"
$root = Join-Path $PSScriptRoot "diarize"
New-Item -ItemType Directory -Force $root | Out-Null

$pkg = Join-Path $root "sherpa-onnx-v2.0.3-win-x64-static-MD-Release"
if (-not (Test-Path (Join-Path $pkg "bin\sherpa-onnx-offline-speaker-diarization.exe"))) {
    $tgz = Join-Path $root "sherpa.tar.bz2"
    Invoke-WebRequest "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.3/sherpa-onnx-v2.0.3-win-x64-static-MD-Release.tar.bz2" -OutFile $tgz
    tar -xf $tgz -C $root
    Remove-Item $tgz
}

$seg = Join-Path $root "sherpa-onnx-pyannote-segmentation-3-0"
if (-not (Test-Path (Join-Path $seg "model.onnx"))) {
    $tgz = Join-Path $root "seg.tar.bz2"
    Invoke-WebRequest "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-segmentation-models/sherpa-onnx-pyannote-segmentation-3-0.tar.bz2" -OutFile $tgz
    tar -xf $tgz -C $root
    Remove-Item $tgz
}

$emb = Join-Path $root "3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx"
if (-not (Test-Path $emb)) {
    Invoke-WebRequest "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx" -OutFile $emb
}

Write-Output "diarization tools ready in $root"
```

Run: `powershell -ExecutionPolicy Bypass -File tools/get-diarization.ps1`
Expected: `diarization tools ready in …\tools\diarize`.

**Step 2: Smoke test with two SAPI voices in ONE file**

```bash
powershell -Command "Add-Type -AssemblyName System.Speech; \$s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \$s.SetOutputToWaveFile('C:\Users\LPBM7659\AppData\Local\Temp\two.wav'); \$s.SelectVoice('Microsoft Zira Desktop'); \$s.Speak('First speaker talking now about the quarterly results and the roadmap.'); \$s.SelectVoice('Microsoft David Desktop'); \$s.Speak('Second speaker here, I disagree with the timeline and want more testing.'); \$s.SelectVoice('Microsoft Zira Desktop'); \$s.Speak('Fair point, let us schedule a follow up review next week.'); \$s.Dispose()"
# sherpa wants 16 kHz mono PCM wav:
ffmpeg -y -v error -i /c/Users/LPBM7659/AppData/Local/Temp/two.wav -ac 1 -ar 16000 -c:a pcm_s16le /c/Users/LPBM7659/AppData/Local/Temp/two16.wav
D=tools/diarize
"$D/sherpa-onnx-v2.0.3-win-x64-static-MD-Release/bin/sherpa-onnx-offline-speaker-diarization.exe" \
  --segmentation-model="$D/sherpa-onnx-pyannote-segmentation-3-0/model.onnx" \
  --embedding-model="$D/3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx" \
  /c/Users/LPBM7659/AppData/Local/Temp/two16.wav
```
Expected: log lines ending with segment lines of the form
`0.0 -- 5.4 speaker_00` / `5.5 -- 9.8 speaker_01` … and `2 speakers` in the summary. **Capture the exact output format** (line syntax, speaker naming, any summary lines) — Task 8's parser fixture must match reality; if the format differs from `START -- END speaker_NN`, adjust the parser + fixture accordingly and note it in the commit message.

**Step 3: Commit**

```bash
git add tools/get-diarization.ps1
git commit -m "chore: sherpa-onnx diarization bootstrap script"
```

---

### Task 8: `src/diarize.rs` — run + parse + label assignment (TDD)

**TDD scenario:** New feature — full TDD cycle on parsing + overlap assignment (fixture from Task 7's real output).

**Files:**
- Create: `src/diarize.rs`
- Create: `tests/fixtures/diarize_sample.txt` (paste REAL output from Task 7 Step 2)
- Modify: `src/main.rs` (`mod diarize;`)

**Step 1: Failing tests**

`src/diarize.rs`:
```rust
//! Speaker diarization via sherpa-onnx (pyannote segmentation + CAMPPlus
//! embeddings + clustering, all CPU/ONNX, no cloud, no HF token).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::error::{Error, Result};
use crate::transcript::{Segment, SpeakerSpan};

/// Parse sherpa-onnx-offline-speaker-diarization stdout.
/// Real format (captured in tests/fixtures/diarize_sample.txt):
///   `START -- END speaker_NN` per line, log lines interleaved.
pub fn parse_output(text: &str) -> Vec<SpeakerSpan> {
    let mut spans = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let Some((times, spk)) = line.rsplit_once(" speaker_") else { continue };
        let Some((start_s, end_s)) = times.rsplit_once(" -- ") else { continue };
        let (Ok(start), Ok(end), Ok(speaker)) = (
            start_s.trim().parse::<f64>(),
            end_s.trim().parse::<f64>(),
            spk.trim().parse::<u32>(),
        ) else { continue };
        spans.push(SpeakerSpan { start, end, speaker });
    }
    spans.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
    spans
}

/// Cluster ids -> stable display names, numbered by first appearance.
pub fn display_names(spans: &[SpeakerSpan]) -> std::collections::HashMap<u32, String> {
    let mut map = std::collections::HashMap::new();
    for s in spans {
        let n = map.len() + 1;
        map.entry(s.speaker).or_insert_with(|| format!("Speaker {n}"));
    }
    map
}

/// Label each segment with the speaker whose span overlaps it most.
pub fn assign_labels(segments: &[Segment], spans: &[SpeakerSpan]) -> Vec<String> {
    let names = display_names(spans);
    segments
        .iter()
        .map(|seg| {
            let mut best: Option<(u32, f64)> = None;
            for sp in spans {
                let overlap = seg.end.min(sp.end) - seg.start.max(sp.start);
                if overlap > 0.0 && best.map(|(_, b)| overlap > b).unwrap_or(true) {
                    best = Some((sp.speaker, overlap));
                }
            }
            match best {
                Some((id, _)) => names[&id].clone(),
                None => "Them".to_string(), // no diarization coverage (e.g. music)
            }
        })
        .collect()
}
```

Remove the `#[allow(dead_code)]` from `SpeakerSpan` in `src/transcript.rs`.

Tests (append `#[cfg(test)] mod tests` in `diarize.rs`):
```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_sherpa_output() {
        let text = include_str!("../tests/fixtures/diarize_sample.txt");
        let spans = parse_output(text);
        assert!(spans.len() >= 3, "expected >=3 spans, got {}", spans.len());
        assert!(spans.windows(2).all(|w| w[0].start <= w[1].start));
        assert!(spans.iter().all(|s| s.end > s.start));
    }

    fn seg(start: f64, end: f64) -> Segment {
        Segment { start, end, text: "x".into(), words: vec![] }
    }

    #[test]
    fn labels_by_max_overlap_and_stable_names() {
        let spans = vec![
            SpeakerSpan { start: 0.0, end: 5.0, speaker: 7 },
            SpeakerSpan { start: 5.0, end: 9.0, speaker: 3 },
            SpeakerSpan { start: 9.0, end: 12.0, speaker: 7 },
        ];
        let labels = assign_labels(&[seg(1.0, 4.0), seg(5.5, 8.0), seg(8.5, 11.0)], &spans);
        // first appearance order: cluster 7 -> "Speaker 1", cluster 3 -> "Speaker 2"
        assert_eq!(labels, vec!["Speaker 1", "Speaker 2", "Speaker 1"]);
    }

    #[test]
    fn uncovered_segment_falls_back_to_them() {
        let spans = vec![SpeakerSpan { start: 0.0, end: 2.0, speaker: 0 }];
        let labels = assign_labels(&[seg(10.0, 12.0)], &spans);
        assert_eq!(labels, vec!["Them"]);
    }
}
```

`tests/fixtures/diarize_sample.txt`: paste the actual stdout from Task 7 Step 2 (must contain ≥3 `START -- END speaker_NN` lines).

Run: `cargo test diarize 2>&1 | tail -5`
Expected: FAIL — fixture missing (create it), then PASS after pasting real output.

**Step 2: Runner function**

Append to `src/diarize.rs`:
```rust
/// Paths of the sherpa-onnx install (see tools/get-diarization.ps1).
pub struct DiarizeTools {
    pub exe: PathBuf,
    pub segmentation_model: PathBuf,
    pub embedding_model: PathBuf,
}

pub fn find_tools() -> Option<DiarizeTools> {
    let mut roots = vec![PathBuf::from("tools").join("diarize")];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            roots.push(dir.join("tools").join("diarize"));
            roots.push(dir.join("..").join("..").join("tools").join("diarize"));
        }
    }
    for root in roots {
        let pkg = root.join("sherpa-onnx-v2.0.3-win-x64-static-MD-Release");
        let tools = DiarizeTools {
            exe: pkg.join("bin").join("sherpa-onnx-offline-speaker-diarization.exe"),
            segmentation_model: root.join("sherpa-onnx-pyannote-segmentation-3-0").join("model.onnx"),
            embedding_model: root.join("3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx"),
        };
        if tools.exe.is_file() && tools.segmentation_model.is_file() && tools.embedding_model.is_file() {
            return Some(tools);
        }
    }
    None
}

/// Diarize one audio file (any ffmpeg-readable format) -> speaker spans.
pub fn diarize(tools: &DiarizeTools, audio: &Path, work: &Path, log: &mut dyn FnMut(String)) -> Result<Vec<SpeakerSpan>> {
    // sherpa wants 16 kHz mono PCM wav.
    let wav = work.join(format!("{}.diarize.wav", audio.file_stem().unwrap_or_default().to_string_lossy()));
    let st = Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-i"]).arg(audio)
        .args(["-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le"]).arg(&wav)
        .status()
        .map_err(|e| Error::Device(format!("ffmpeg not runnable: {e}")))?;
    if !st.success() {
        return Err(Error::Device(format!("ffmpeg failed converting {}", audio.display())));
    }
    log("diarizing system track…".into());
    let out = Command::new(&tools.exe)
        .arg(format!("--segmentation-model={}", tools.segmentation_model.display()))
        .arg(format!("--embedding-model={}", tools.embedding_model.display()))
        .arg(&wav)
        .stdout(Stdio::piped()).stderr(Stdio::null())
        .output()
        .map_err(|e| Error::Device(format!("diarization exe not runnable: {e}")))?;
    let _ = std::fs::remove_file(&wav);
    if !out.status.success() {
        return Err(Error::Device(format!("diarization failed (status {})", out.status)));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let spans = parse_output(&text);
    if spans.is_empty() {
        return Err(Error::Device(format!("diarization produced no spans; raw output:\n{text}")));
    }
    Ok(spans)
}
```

Add `mod diarize;` to `src/main.rs`.

**Step 3: Run tests**

Run: `cargo test 2>&1 | tail -4`
Expected: all green (17 unit tests + 5 transcript + 3 diarize = 20+).

**Step 4: Commit**

```bash
git add src/diarize.rs src/transcript.rs src/main.rs tests/fixtures/diarize_sample.txt
git commit -m "feat: sherpa-onnx diarization runner + overlap label assignment"
```

---

### Task 9: Wire diarization into `--transcribe` + GUI + e2e

**TDD scenario:** Integration — e2e extension of the Task 5 test.

**Files:**
- Modify: `src/main.rs` (CLI flag `--diarize`)
- Modify: `src/transcribe.rs` (accept labels — already parameterized; add convenience wrapper)
- Modify: `src/app.rs` (pass labels when tools present)
- Modify: `tests/e2e_transcribe.rs` (two-voice system track case)

**Step 1: Orchestration helper in `src/transcribe.rs`**

```rust
/// Full pipeline for one session: diarize system track (if tools available
/// and not disabled), transcribe both tracks, merge, write outputs.
pub fn transcribe_session_auto(
    dir: &Path,
    opts: &TranscribeOptions,
    diarize_enabled: bool,
    log: &mut dyn FnMut(String),
) -> Result<(PathBuf, PathBuf)> {
    let labels = if diarize_enabled {
        match crate::diarize::find_tools() {
            Some(tools) => {
                let work = dir.join(".work");
                std::fs::create_dir_all(&work)?;
                let sys_audio = dir.join(TrackKind::System.file_name());
                if sys_audio.is_file() {
                    let spans = crate::diarize::diarize(&tools, &sys_audio, &work, log)?;
                    // Label the ASR segments AFTER transcription -> do it inside:
                    // we return spans; caller path below re-runs merge with labels.
                    Some(spans)
                } else { None }
            }
            None => {
                log("diarization tools not installed (tools/get-diarization.ps1); using Them".into());
                None
            }
        }
    } else { None };

    // If we have spans, we must assign labels to system ASR segments, which
    // requires the ASR JSON first. transcribe_session owns ASR; give it a
    // post-parse hook via labels computed here only when spans exist:
    match labels {
        None => transcribe_session(dir, opts, None, log),
        Some(spans) => {
            // run ASR first without labels, then re-label and rewrite outputs
            let (md, json) = transcribe_session(dir, opts, None, log)?;
            let raw = std::fs::read_to_string(&json)?;
            let tf: serde_json::Value = serde_json::from_str(&raw)
                .map_err(|e| Error::Device(format!("re-read transcript json: {e}")))?;
            let _ = tf; // labels are applied properly below via re-merge
            // Re-parse system ASR output and re-merge with labels:
            let sys_json_path = dir.join(".work").join("system.json");
            let sys = transcript::parse_track_json(&std::fs::read_to_string(&sys_json_path)?)?;
            let names = crate::diarize::assign_labels(&sys.segments, &spans);
            let meta_raw = std::fs::read_to_string(dir.join("meta.json"))?;
            let meta: SessionMeta = serde_json::from_str(&meta_raw)
                .map_err(|e| Error::Device(format!("corrupt meta.json: {e}")))?;
            let mic_json_path = dir.join(".work").join("mic.json");
            let mic = if mic_json_path.is_file() {
                transcript::parse_track_json(&std::fs::read_to_string(&mic_json_path)?)?
            } else {
                transcript::TrackTranscript { language: String::new(), segments: Vec::new() }
            };
            let offset = |k: TrackKind| -> f64 {
                meta.track(k).map(|t| t.start_offset_ms as f64 / 1000.0).unwrap_or(0.0)
            };
            let merged = transcript::merge(&mic, offset(TrackKind::Mic), &sys, offset(TrackKind::System), Some(&names));
            let title = format!("Session {}", dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
            std::fs::write(&md, transcript::render_markdown(&merged, &title))?;
            let tf = TranscriptFile { session: title, model: opts.model.clone(), utterances: merged };
            std::fs::write(&json, serde_json::to_string_pretty(&tf).map_err(|e| Error::Device(e.to_string()))?)?;
            Ok((md, json))
        }
    }
}
```
(Yes this re-reads its own outputs — deliberately simple; the double merge is cheap and keeps `transcribe_session` untouched. Add `use crate::session::TrackKind;` is already imported.)

**Step 2: CLI + GUI**

`src/main.rs` — in the `--transcribe` block, replace the `transcribe_session(...)` call with:
```rust
        let diarize_enabled = !args.iter().any(|a| a == "--no-diarize");
        return match transcribe::transcribe_session_auto(std::path::Path::new(dir), &opts, diarize_enabled, &mut log) {
```

`src/app.rs` — in `start_transcribe`, call `transcribe_session_auto(&dir, &opts, true, &mut log)`.

**Step 3: e2e — two voices in the SYSTEM track**

Append to `tests/e2e_transcribe.rs`:
```rust
#[test]
#[ignore]
fn diarizes_two_speakers_in_system_track() {
    if super::tools_missing() { eprintln!("diarization tools missing, skipping"); return; }
    let root = std::env::temp_dir().join(format!("wettek-e2e-dia-{}", std::process::id()));
    let dir = root.join("2026-12-04_13-00-00");
    fs::create_dir_all(&dir).unwrap();

    // system track: Zira, then David, then Zira (one continuous file)
    let sys_wav = root.join("sys.wav");
    let script = "Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
        $s.SetOutputToWaveFile('OUT'); \
        $s.SelectVoice('Microsoft Zira Desktop'); $s.Speak('First speaker talking now about the quarterly results and the roadmap.'); \
        $s.SelectVoice('Microsoft David Desktop'); $s.Speak('Second speaker here, I disagree with the timeline and want more testing.'); \
        $s.SelectVoice('Microsoft Zira Desktop'); $s.Speak('Fair point, let us schedule a follow up review next week.'); $s.Dispose()";
    ps(&script.replace("OUT", &sys_wav.display().to_string()));
    to_opus(&sys_wav, &dir.join("system.opus"));
    // silent-ish mic track so meta has both
    to_opus(&sys_wav, &dir.join("mic.opus")); // content irrelevant for this test
    fs::write(dir.join("meta.json"), r#"{"app":"wettek-test","started_at":"2026-12-04T13:00:00+00:00","stopped_at":"2026-12-04T13:00:30+00:00","paused_s":0.0,
        "tracks":[["system",{"file":"system.opus","device":"sapi","duration_s":20.0,"bytes":1,"sample_rate":48000,"bitrate_bps":48000,"dropped_chunks":0,"start_offset_ms":0}]]}"#).unwrap();

    let status = Command::new(env!("CARGO_BIN_EXE_wettek"))
        .arg("--transcribe").arg(&dir).arg("--model").arg("small")
        .status().expect("run wettek");
    assert!(status.success());

    let md = fs::read_to_string(dir.join("transcript.md")).unwrap();
    assert!(md.contains("Speaker 1"), "no Speaker 1:\n{md}");
    assert!(md.contains("Speaker 2"), "no Speaker 2:\n{md}");
    fs::remove_dir_all(&root).ok();
}
```
Add helper at top of the file:
```rust
fn tools_missing() -> bool {
    !Path::new("tools/diarize/sherpa-onnx-v2.0.3-win-x64-static-MD-Release/bin/sherpa-onnx-offline-speaker-diarization.exe").is_file()
}
```
(also change `fn ps`/`fn synth`/`fn to_opus` visibility: prefix with `pub(crate)` or duplicate — simplest: keep them private and put both tests in the same file, no `super::` needed; drop the `super::` prefix accordingly.)

Run: `cargo test --test e2e_transcribe -- --ignored --nocapture 2>&1 | tail -8`
Expected: both e2e tests pass; the diarization one shows `Speaker 1` and `Speaker 2` lines (SAPI Zira vs David are acoustically distinct; if clustering merges them, raise `--clustering-threshold`? No — lower it, e.g. `--clustering.threshold=0.5`, in `diarize()`; re-run. Record any threshold change in the commit message).

**Step 4: Real-world check**

Run on the user's real session: `./target/debug/wettek.exe --transcribe recordings/2026-12-04_15-21-12` → open `transcript.md`, verify Me/Them/Speaker labels look sane.

**Step 5: Commit**

```bash
git add src/transcribe.rs src/main.rs src/app.rs tests/e2e_transcribe.rs
git commit -m "feat: speaker diarization in transcribe pipeline (Speaker 1..N)"
```

---

### Task 10: Docs + final validation + merge

**TDD scenario:** Trivial — docs and full-suite verification.

**Files:**
- Modify: `README.md`

**Step 1: README section** — append after the format section:

```markdown
## Transcription & speakers (local, private)

```
wettek --transcribe recordings/<session>            # adds transcript.md + transcript.json
wettek --transcribe <session> --model large-v3-turbo # better accuracy, slower
```

- ASR: faster-whisper (CPU, VAD-filtered, word-level timestamps). `vocab.txt`
  at the repo root biases names/jargon (edit it!).
- Speakers: your mic track is labeled **Me**; the system track is diarized
  into **Speaker 1..N** (sherpa-onnx, pyannote segmentation + CAMPPlus
  embeddings, all on-device). One-time setup: `powershell tools/get-diarization.ps1`.
- Outputs land inside the session folder; the GUI's `transcribe`/`transcript`
  buttons do the same from the session list.
```

**Step 2: Full validation**

```bash
cargo test 2>&1 | tail -3
cargo test --test e2e_transcribe -- --ignored 2>&1 | tail -4
cargo build --release 2>&1 | grep -E "^error"; echo RELEASE_OK
```
Expected: unit green, 2 e2e green, release builds.

**Step 3: Merge**

```bash
git checkout master
git merge --no-ff feat/transcription -m "feat: local transcription + speaker diarization"
```

**>>> PHASE 2 CHECKPOINT / follow-ups (separate plans):**
- L2 voice enrollment (`wettek voices add "Ahmed" sample.opus` → auto-name clusters; local embedding DB in `%APPDATA%/wettek/voices.json`).
- L3 LLM pass: summary + action items with owner attribution from the labeled transcript (OpenAI-compatible endpoint config in `wettek.toml`).
- Optional: bundle `tools/` next to the release exe in a zip for distribution.

---

## Risks / notes for the executor

- **faster-whisper first run** may download models (network). `small` is cached on this machine; `large-v3-turbo` (~1.6 GB) is not — don't use it in tests.
- **SAPI voice availability** is machine-specific; the e2e skips gracefully if diarization tools are absent but NOT if voices are missing — if `SelectVoice` throws, list voices (`GetInstalledVoices()`) and substitute.
- **sherpa output format drift**: parser is fixture-driven; if a future sherpa version changes the line format, update the fixture + `parse_output` together.
- **French/English meetings**: language auto-detect is per track; pass `--language fr` if detection misfires on short tracks. The CAMPPlus EN embedding model still separates FR speakers acceptably (embeddings are language-robust); swapping models = one line in `get-diarization.ps1`.
- `.work/` inside sessions holds intermediate ASR JSON — keep it (re-merge without re-transcribing) but it's regenerable.
