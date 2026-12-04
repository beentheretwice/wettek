# wettek

Minimalist two-track meeting recorder for Windows, in Rust. Records **microphone
+ system audio simultaneously** (the same two-track approach as
[Vibe](https://github.com/thewh1teagle/vibe)): your voice goes to `mic.opus`,
everything the meeting plays (other participants, shared videos) goes to
`system.opus`.

## Run

```
cargo run --release            # GUI
wettek.exe --selftest 8        # headless end-to-end check (records 8 s, incl. a pause cycle)
wettek.exe --list-devices      # show capture/render devices
wettek.exe --dir D:\rec        # custom recordings root (default: .\recordings)
```

## Output format

Each session is a folder `recordings/YYYY-MM-DD_HH-MM-SS/` with:

| file         | content                                                        |
|--------------|----------------------------------------------------------------|
| `mic.opus`   | mic track, 48 kHz mono Opus, 32 kbps VBR (speech-optimized)    |
| `system.opus`| system loopback track, 48 kHz mono Opus, 48 kbps VBR           |
| `meta.json`  | devices, durations, sizes, pause time (written atomically)     |

**Why Opus in Ogg:** it is the most disk-efficient codec that stays
high-quality for speech and is directly readable by every transcription tool
(whisper.cpp, faster-whisper, Vibe, ffmpeg) — no conversion step needed.
~14–22 MB per hour per track, versus ~350 MB/hour for PCM WAV. Keeping the two
tracks in separate files gives you free speaker separation for diarization;
mix later with `ffmpeg -i mic.opus -i system.opus -filter_complex amix out.wav`
if you need one file.

Transcribe directly, e.g.:
`whisper-cli -m ggml-large-v3.bin -f recordings/<session>/mic.opus`

## GUI

- Device pickers (defaults preselected), one big **Start recording** button.
- While recording: elapsed clock, REC/PAUSED chip, live level meter and
  bytes-written per track, **Pause/Resume** (or Space) and **Stop**.
- Previous sessions listed with duration and per-track sizes; `open` reveals
  the folder. Sessions missing `meta.json` (e.g. app killed) still appear,
  flagged *incomplete* — their audio is valid up to the last flushed Ogg page.

## Architecture / engineering notes

- `src/audio.rs` — one WASAPI capture thread per track (system audio = loopback
  capture on a render device). Native device mix format → f32 → mono downmix →
  rubato sinc resample to 48 kHz (skipped when the device already runs 48 kHz).
- `src/writer.rs` — one encoder thread per track: 20 ms Opus frames → Ogg pages
  (~2 KB page target, so a crash loses < 1 s). Ends by writing the end-of-stream
  page, then real metadata.
- `src/recorder.rs` — session state machine (Idle → Recording → Stopping).
  Threads report through an event channel; `meta.json` is written only after
  every track finalized.
- `src/app.rs` — egui (glow backend). The UI thread never touches WASAPI, the
  encoder, or the disk: bounded audio channels between threads (~10 s buffer,
  overruns counted, never blocking the audio path), async stop ("Finalizing…"
  state), repaint at 20 Hz only while recording, idle = zero repaints.
- Error handling: typed errors (`thiserror`) everywhere; capture/writer threads
  never panic — failures become events, a single dead track leaves the other
  recording, and closing the window mid-recording still finalizes both files.

Tests: `cargo test` covers sample-format conversion, downmix, resampling ratio,
metadata round-trip, and a full encode→decode Ogg Opus pipeline check.

## Transcription & speakers (local, private)

```
wettek --transcribe recordings/<session>              # transcript.md + transcript.json
wettek --transcribe <session> --model large-v3-turbo  # better accuracy, slower
wettek --transcribe <session> --no-diarize            # skip speaker labels (Me/Them only)
```

- ASR: faster-whisper (CPU, VAD-filtered, word-level timestamps). `vocab.txt`
  biases names/jargon (OWI carrier terms included — edit it!).
- Speakers: mic track = **Me**; system track is diarized into **Speaker 1..N**
  fully in-process: pyannote segmentation + CAMPPlus embeddings via ONNX
  Runtime (library, `load-dynamic`), pure-Rust kaldi fbank, and our own
  agglomerative clustering. No executables, no cloud, no HF tokens.
  One-time setup: `powershell tools/get-models.ps1` (models + onnxruntime.dll).
- Outputs land inside the session folder; the GUI's `transcribe`/`transcript`
  buttons do the same from the session list.
