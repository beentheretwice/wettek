# Real-World WER / DER / EER + Live Streaming & Meeting Intelligence — Implementation Plan

> **REQUIRED SUB-SKILL:** Use the executing-plans skill to implement this plan task-by-task.

**Goal:** Measure WER (ASR), DER (diarization), and EER (voice verification) on real ground-truth English & French multi-speaker data (no human labeling), then upgrade Notes to live streaming EN/FR ASR + diarization with conference-meeting detection (native Teams, Teams/Meet in Chrome & Edge) and roster-aware speaker naming — delighting users on an i5-1145G7 / 32 GB / Iris Xe machine.

**Architecture:** Pure core + thin shell per AGENTS.md. ASR moves from Python subprocess to in-process Rust `parakeet-rs` on a bounded worker channel (shared `ort = "=2.0.0-rc.15"` `Environment` with diarization; faster-whisper stays as a selectable fallback). Diarization gains overlap-exclusion + constrained clustering + multilingual speaker embeddings, plus provisional live turn labels reconciled by an authoritative offline pass at stop. Meeting intelligence is a pure core state machine (`src/meeting.rs`) fed by thin Win32 UIA/WASAPI observers (native Teams + browser tabs) with an optional opt-in companion-extension WebRTC bridge for browser active-speaker precision. Ground truth comes from existing labeled corpora (VoxPopuli FR+EN, AMI EN) + published podcast transcripts — zero manual labeling.

**Tech Stack:** Rust 1.95, `ort 2.0.0-rc.15` (load-dynamic), `parakeet-rs` (MIT/Apache-2.0, `watch`/ONNX), `windows` crate `Win32::UI::Accessibility`, WASAPI `IAudioSessionManager2`, Playwright (`channel: "msedge"` / existing `ms-playwright` cache — no browser downloads), `yt-dlp` (already installed).

---

## Measured baseline (2026-12-10, `cargo test --test bench_local_models -- --ignored`)

| Clip | ASR RTF | Total RTF | WER | Speaker overlap | Peak RSS |
|---|---|---|---|---|---|
| EN SAPI 2-voice (31.8 s) | 0.81 | 0.45 | 0.00 | 82.4% | 700 MB |
| FR SAPI 2-voice (33.5 s) | 0.44 | 0.47 | 0.03 | **43.3%** | 712 MB |

Known metric limits in `src/bench.rs` today: `best_speaker_agreement` is greedy 1:1 overlap (not NIST DER); no EER metric yet. This plan adds proper DER + EER before comparing models.

## Owner decisions & constraints (2026-12-10)

- **No manual labeling**: use datasets/podcasts that already carry ground truth.
- **Tools**: native Teams + Teams/Google Meet in Chrome & Edge.
- **UX bar**: whatever delights on this machine (live named speakers, prompt-to-record, fast accurate summaries).
- **Speakers**: ≤8 live cap accepted; **unlimited offline diarization after stop**.
- **Licensing**: internal/non-commercial; Parakeet (CC-BY-4.0) and Nemotron (OpenMDW-1.1) allowed with bundled notices. Exclude VoxBlink2 / VoxPopuli-model / MMS / Canary v1 (CC-BY-NC).
- **House rules**: no executables downloaded (Playwright uses installed Edge / existing `ms-playwright` cache only); no inline comments / lint suppressions; `cargo test` hermetic (all network/model runs `#[ignore]`d e2e); feature maps updated in the same commit as any UI change; no unsolicited `.md` reports (findings reported in-session).

---

## Phase 0 — Recon & ground-truth acquisition (no product code changes)

### Task 1: Ground-truth dataset probe + local snapshot (research + runtime artifacts)
**TDD scenario:** Trivial setup — verify licensing, formats, and Playwright path.

**Files:**
- Create: `tools/fetch-bench-data.ps1` (optional: fetch public-domain/CC samples from official URLs into `.pi/artifacts/bench/corpora/`, with TOFU SHA-256 recorded in `%LOCALAPPDATA%\WettekNotes\cache\checksums.json` — never commit media).

**Step 1 — Probe primary sources** via `web-search` (skill `search.js`):
- **VoxPopuli** (FR + EN): European Commission / Hugging Face `facebook/voxpopuli` — verify license, segment format (16 kHz audio + per-turn `text`, `speaker_id`, `start_time`/`end_time`), and direct segment download URLs (avoid multi-GB full corpus downloads; grab 3–5 MB excerpt per language).
- **AMI Meeting Corpus** (EN): official `groups.inf.ed.ac.uk/ami/corpus/` — single 4-speaker 5–8 min meeting excerpt with word-level speaker transcripts (standard DER benchmark, CC-BY-4.0).
- **Multi-speaker podcasts** (FR + EN with published human transcripts): find 1 EN + 1 FR podcast episodes whose platforms publish full human transcripts (e.g. France Inter / France Culture, 20 Minutes / Le Monde / The Economist / NPR — verify transcript URL + audio URL). Download audio with the already-installed `yt-dlp` or Playwright (`channel: "msedge"`) into `.pi/artifacts/bench/podcasts/` for local evaluation only (never redistribute).
- **Edge/Teams probe**: confirm Playwright `chromium.launch({ channel: 'msedge', headless: false })` launches installed Edge without downloading anything, and dump the UIA tree of the currently running native `ms-teams.exe` (using a temporary script in `.pi/artifacts/`).

**Step 2 — Sanity check**:
Run: `git status --short`
Expected: only intended script/plan changes; `.pi/artifacts/` untouched by git.

**Step 3 — Commit** `tools/fetch-bench-data.ps1` if created:
```bash
git add tools/fetch-bench-data.ps1
git commit -m "chore: fetch ground-truth FR/EN bench corpora (VoxPopuli, AMI, transcripts)"
```

### Task 2: NIST-style DER + EER in `src/bench.rs` (pure core, full TDD)
**TDD scenario:** New feature — full TDD cycle (red → green).

**Files:**
- Modify: `src/bench.rs`
- Modify: `tests/bench_local_models.rs` (report DER alongside the existing overlap heuristic)

**Step 1 — Write the failing unit tests first** in `src/bench.rs`:
- `der(ref_turns, hyp_turns, collar_s)` → `struct Der { miss: f64, false_alarm: f64, confusion: f64, total_speech: f64 }` (frame-quantized at 0.1 s):
  - identical turns → DER `0.0`;
  - hypothesis merges two reference speakers into one cluster → `confusion > 0.0`, `miss == 0.0`;
  - hypothesis splits one speaker into two clusters (no ground-truth second speaker) → greedy/hungarian 1:1 assignment → `false_alarm > 0.0`;
  - collar (`collar_s = 0.25`) excludes boundary frames within ±0.25 s of reference turn edges;
  - label permutation invariance + total speech > 0 guard (no div-by-zero).
- `eer(scores: &[(f64, bool)]) -> f64` (score = cosine similarity, `is_same` = ground-truth same-speaker):
  - perfectly separated positives/negatives → `0.0`;
  - threshold swept across sorted unique scores; at the crossing point `|FAR - FRR|` minimized → `EER = (FAR + FRR) / 2`;
  - tie handling deterministic (no duplicate-threshold drift).
- Run: `cargo test bench` → **FAIL** (types/functions missing).

**Step 2 — Implement** `Der` computation + `eer()` in `src/bench.rs` (no I/O, no unwraps).
Run: `cargo test bench` → **PASS** (128 + new tests).

**Step 3 — Wire DER into `tests/bench_local_models.rs`** summary lines and run the e2e once to record baseline DER + EER (EER from EN+FR SAPI voices: same-voice segments = positives, cross-voice = negatives).
Run: `cargo test --test bench_local_models -- --ignored --nocapture`

**Step 4 — Commit**:
```bash
git add src/bench.rs tests/bench_local_models.rs
git commit -m "feat: NIST-style DER + EER metrics in bench core"
```

### Task 3: Real-corpus baseline report (e2e runner)
**Files:**
- Create: `tests/bench_corpora.rs` (`#[ignore]`d e2e)
- Modify: `src/bench.rs` (corpus turn/speaker reference parser, pure)

**Step 1:** Parse VoxPopuli FR/EN + AMI excerpt metadata into `GroundTruth { audio_path, text, turns, speakers }` (pure parser unit-tested on a small inline RON/JSON fixture).
**Step 2:** Run current pipeline on FR VoxPopuli, EN VoxPopuli, and the 4-speaker AMI excerpt; print `dataset | lang | WER | DER | EER | RTF | RSS_MB`.
**Step 3:** Commit `tests/bench_corpora.rs` (`test: real-corpus WER/DER/EER baseline (VoxPopuli FR/EN + AMI)`).

---

## Phase 1 — ASR challenger: Parakeet TDT 0.6B v3 (native Rust)

### Task 4: `parakeet-rs` spike on the golden corpora (non-destructive A/B)
**TDD scenario:** New runner — e2e first.

**Files:**
- Modify: `Cargo.toml` (`parakeet-rs` with default-features = false, `ort` load-dynamic — verify exact features on docs.rs before adding; reuse shared ONNX Runtime DLL)
- Create: `tests/bench_parakeet.rs` (`#[ignore]`d e2e)

**Step 1:** Verify `parakeet-rs` crate features (`--version`, `ort` version pin compatibility with `=2.0.0-rc.15`) from crates.io/docs.rs before editing Cargo.toml. Never let its build script fetch an executable.
**Step 2:** Download `csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8` weights into `tools/models/parakeet-v3-int8/` via TOFU checksum cache (setup flow extended only after adoption).
**Step 3:** Run Parakeet v3 on VoxPopuli FR/EN + AMI + SAPI clips → print WER / RTF / peak RSS side-by-side with the faster-whisper `small` baseline.
**Decision gate:**
- Adopt if FR+EN mean WER drops ≥ 15% relative (or parity WER with ≥ 30% RTF cut) AND 2-track live RTF < 1.0 AND peak RSS ≤ +1.5 GB AND zero crashes over 3 runs.
- If adopted → Task 5; if not → record findings, keep faster-whisper, evaluate `large-v3-turbo` int8 (`beam_size=1` + faster DTW alternatives).

### Task 5: Native Rust ASR engine behind `asr_engine` setting (TDD)
**Files:**
- Create: `src/asr.rs` (shell: worker thread + bounded channel, owns `parakeet_rs` handle + shared `ort` `Environment`)
- Modify: `src/settings.rs` (`asr_engine: "parakeet" | "whisper"`, default `"parakeet"` once green; `whisper_model` kept for fallback)
- Modify: `src/transcribe.rs`, `src/recorder.rs`, `src/setup.rs`, `src/i18n.rs`, `feature-map/settings.md`, `feature-map/session-detail.md`, `README.md`

**Step 1 — Pure-core unit tests**: engine config parse, VAD-chunk segmentation for streaming (Silero VAD / utterance boundaries, max 30 s chunk cap so TDT stays within its ~4–5 min limit), JSONL event contract unchanged for `app.rs` (`Segment`, `Word`, `Done`, `Failed`).
**Step 2 — Implement `asr.rs`**: worker thread, 1–2 ORT intra-op threads while recording, 4 threads offline; shares `ort` `Environment` with diarization; vocab/name bias via Parakeet hotwords (or fallback prompt only where supported — verify Parakeet v3 hotword support in `parakeet-rs`).
**Step 3 — Streaming**: VAD-gated live chunks emit provisional segments to `transcript.partial.jsonl` while recording; final pass on stop replaces atomically (keep waterline UX).
**Step 4 — Setup + i18n + feature maps**: first-run downloads Parakeet INT8 (~670 MB) with progress/retries; graceful fallback to faster-whisper `small` if download fails.
**Step 5 — Verify + commit**: `cargo test` green; e2e green; live record 60 s EN+FR without dropped chunks.

---

## Phase 2 — Diarization upgrade & live speaker labels

### Task 6: Overlap exclusion + cannot-link constrained AHC (pure core, full TDD)
**Files:**
- Modify: `src/diarize/segment.rs`, `src/diarize/cluster.rs`, `src/diarize/mod.rs`

**Step 1 — Failing tests first**:
- Overlapped frames (>1 powerset bit active) are excluded from cluster embedding aggregation; if a chunk is >50% overlap, its centroid update is skipped.
- Two regions from the same 10 s window with disjoint powerset local-speaker bits carry a **cannot-link** constraint → never merged by AHC even if cosine < threshold.
- High-confidence `voices.json` anchor pairs carry a **must-link** (or threshold relaxation bounded by `min_margin`).
**Step 2:** Implement minimal code → green → run `tests/bench_corpora.rs` → measure DER delta.
**Step 3:** Commit (`feat: overlap-exclusion + cannot-link constrained diarization clustering`).

### Task 7: Multilingual speaker embedding A/B (`zh_en` CAM++ vs `_en` vs WeSpeaker ResNet34-LM)
**Files:**
- Modify: `tools/get-models.ps1`, `tools/fetch-bench-data.ps1`, `src/diarize/mod.rs` (embedding dimension / model path configurable internally)
- Create: `tests/bench_embeddings.rs` (`#[ignore]`d e2e)

**Step 1:** Add `3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx` (same 192-d Kaldi-fbank-80 contract) to the bench fetch script (TOFU checksums).
**Step 2:** Compute EER on VoxPopuli FR+EN same-speaker vs different-speaker pairs (cross-language too: FR→EN same MEP), plus DER on FR/EN/AMI clips. Compare `_en` CAM++ vs `zh_en` CAM++ vs `onnx-community/wespeaker-voxceleb-resnet34-LM` (CC-BY-4.0).
**Step 3:** Adopt the winner as the default `voices.json` / diarization embedder (migrate existing voiceprints only by re-embedding on next use or keeping per-model tag in `voices.json` — greenfield: store `model` tag and re-enroll cleanly if absent).
**Step 4:** Commit.

### Task 8: Live turn-driven diarization + Nemotron-3-Diarization spike (≤8 speakers)
**Files:**
- Create: `src/diarize/live.rs` (pure core: rolling window state, chunk-edge centroid reconciliation, single-speaker confidence gate — FASTDIAR / Sortformer AOSC pattern)
- Create: `tests/bench_live_diar.rs` (`#[ignore]`d e2e)

**Step 1:** TDD pure core: provisional speaker assignment per completed utterance (≥1.2 s clean speech); centroid updates gated on self-similarity ≥ 0.55 and non-overlap; chunk-edge fragments stitched by cosine + temporal continuity; final offline pass authoritative at stop.
**Step 2:** A/B against `Nemotron-3-Diarization` (via `parakeet-rs` `Sortformer::feed()`, 1–2 ORT threads, 10–30 s preset if 1.04 s starves the 4 cores alongside Parakeet). Keep whichever holds 2-track combined RTF < 1.0 and DER ≤ offline PARAKEET+CAM++ × 1.15.
**Step 3:** Surface provisional speaker labels in live chat bubbles (dimmed `Speaker N` until confirmed), reconcile on stop. Commit.

---

## Phase 3 — Conference detection & roster-aware naming

### Task 9: `meeting.rs` pure core — events, roster fusion, hybrid auto-stop (full TDD)
**Files:**
- Create: `src/meeting.rs`
- Modify: `src/silence.rs` (tighten timeout on `MeetingEnded`, never instant-stop)

**Step 1 — Failing tests first** (the 10 scenarios from the research phase):
- Enrolled voiceprint beats heuristic active-window tie;
- Active windows break close voice ties (muted/absent roster member vetoed);
- Guest never forced into the last roster slot;
- Two clusters competing for one name both abstain unless margin clears;
- Listening-only roster members never force `num_speakers`;
- `MeetingEnded` + 12 s silence → `Warning` (shortened countdown), resumed audio cancels;
- Shared monotonic `t=0` at meeting start.
**Step 2:** Implement `meeting.rs` → green. Commit (`feat: meeting core — roster fusion + hybrid auto-stop policy`).

### Task 10: Native Teams + browser Teams/Meet observers (shell)
**Files:**
- Create: `src/observers/mod.rs`, `src/observers/teams_uia.rs`, `src/observers/browser_uia.rs`
- Modify: `src/app.rs` (prompt-to-record card when a meeting is detected: `"Meeting detected in Teams — Record?"` / `"Réunion détectée — Enregistrer ?"`, never silent recording), `src/settings.rs` (`detect_meetings: bool`, default `true`), `src/i18n.rs`
- Create: `feature-map/meeting-detect.md`

**Step 1:** Win32 UIA background MTA thread (`IUIAutomationCacheRequest`, read-only, never blocks UI):
- Native Teams (`ms-teams*.exe`): `hangup-button` / `"Leave"` for start/stop; `calling-roster-item-8:live:`/`:guest:` for roster; self-mute via `microphone-button`. Verify selectors against the installed `ms-teams` build on this machine first.
- Browser Teams & Google Meet (Edge / Chrome): window/tab title (`Meet - …`, `… | Microsoft Teams`) + WASAPI `eCommunications` audio-session state per browser PID; optional read of People/Roster UIA text when exposed.
**Step 2:** Prompt-to-record UX + live roster feed into `meeting.rs`; auto-stop tightening on meeting end. Feature map written in the same commit.
**Step 3:** Verify live against installed Teams + Edge; commit.

### Task 11 (optional, opt-in): Browser WebRTC active-speaker bridge
**Decision gate:** Only if native UIA active-speaker coverage on Meet/browser-Teams proves too weak in Task 10 live tests AND the owner wants per-speaker `audioLevel` from browser calls.
**Architecture:** Small browser extension (Chrome/Edge) reading `RTCPeerConnection.getStats()` `inbound-rtp.audioLevel` + DOM participant labels → `ws://127.0.0.1:<port>` → Rust observer (mirrors the existing Ultraprint Hub pattern). Default off (`meeting_bridge_enabled: false`).

---

## Phase 4 — First-run setup & dependency download (once all model changes are adopted)

### Task 12: Update first-start check & dependency download for the final stack (TDD)
**TDD scenario:** Modifying tested code — run existing setup tests first, add failing probe tests for the final model set, implement, verify from a simulated fresh install.

**Files:**
- Modify: `src/setup.rs` (probe + guided download plan), `src/install.rs` (required-asset layout), `tools/get-models.ps1`, `tools/get-diarization.ps1` (replaced/merged into one model bootstrap), `tools/install.ps1`, `src/i18n.rs` (`SetupMsg` labels), `feature-map/first-run-setup.md`, `feature-map/self-install.md`, `README.md`

**Step 1 — Failing tests first** in `src/setup.rs` (via `probe_with`):
- With only legacy models present and the new default engine selected → probe reports the new assets missing and builds the download plan for them.
- With all new assets + `onnxruntime.dll` present → probe reports ready with zero downloads.
- If faster-whisper remains as an optional fallback: Python + faster-whisper are probed/downloaded only when the fallback engine is selected (or kept checked when fallback is enabled); if fully replaced, Python is not required for the default path.

**Step 2 — Implement**:
- Probe checks the exact adopted files (Parakeet v3 INT8 ONNX bundle + multilingual CAM++ embedding + segmentation ONNX + `onnxruntime.dll`) under `tools/models/` (dev) and exe-adjacent `tools/models/` (installed junction).
- Download plan fetches only official sources with exact version pins + TOFU SHA-256 in `%LOCALAPPDATA%\WettekNotes\cache\checksums.json`, URL-filename artifact cache (`.part` + atomic rename), 3-attempt retries, structured `SetupMsg` progress/log in the existing first-run dialog.
- Update `tools/install.ps1` / `get-models.ps1` so script install and in-app setup produce the identical asset set.

**Step 3 — Verify**: `cargo test` green; move `tools/models` aside in a scratch install copy, launch the app, confirm the first-run setup dialog lists the new assets, downloads with progress, verifies checksums, and enables recording; run `cargo test --test bench_corpora -- --ignored` on the fresh install to confirm parity.
**Step 4 — Commit**: `feat: first-run setup probes and downloads the final ASR/diarization stack`.

---

## Definition of done

- `src/bench.rs` reports **WER, DER, EER, RTF, RSS**; real-corpus baseline + post-upgrade tables (TEDx FR duo, TEDx EN duo, AMI ES2004a EN 4-speaker meeting, 2-voice SAPI EN/FR) reported in-session with dates.
- Live 2-track EN/FR recording holds **combined RTF < 1.0** on i5-1145G7 with bounded RAM and zero WASAPI drops; offline diarization remains authoritative and unlimited-speaker.
- Meeting detection prompts to record on native Teams + browser Teams/Meet, names speakers from roster + voiceprints without forcing unknowns, and stops gracefully.
- All gates green (`cargo test` hermetic, e2e `#[ignore]`d runs verified, phi-tokens, no-comments), feature maps synced, release installed and verified live.
