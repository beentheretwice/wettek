# Notes

Minimalist two-track meeting recorder for Windows, in Rust. Records
**microphone + system audio simultaneously** (the same two-track approach as
[Vibe](https://github.com/thewh1teagle/vibe)): your voice goes to `mic.opus`,
everything the meeting plays goes to `system.opus`.

## Prerequisites

- Windows, Rust toolchain (`cargo`)
- Python 3 + `pip install -r requirements.txt` (transcription only)
- One-time: `powershell tools/get-models.ps1` (diarization models + ONNX
  Runtime library — no executables)
- `ffmpeg` on PATH (import/transcribe helpers)

## Quickstart

```
cargo run --release            # GUI
WettekNotes --selftest 8            # headless end-to-end check (records 8 s incl. a pause cycle)
WettekNotes --list-devices          # show capture/render devices
WettekNotes --dir D:\rec            # custom recordings root (default: %APPDATA%\WettekNotes\recordings)
WettekNotes --autostart             # launch hidden in the system tray (per-user startup entry)
WettekNotes --transcribe recordings/<session>    # transcript.md + transcript.json (Me / Speaker 1..N)
WettekNotes --summarize recordings/<session>     # summary.md via Kimi for Coding (see Settings)
```

Install for the current user — from the app: **••• → Install to Start Menu**
(same entry uninstalls when installed; user data in `%APPDATA%\WettekNotes` is
always kept). Or from a shell after `cargo build --release`:

```
powershell -File tools\install.ps1
```

## Output

Each session is `recordings/<timestamp>/{mic.opus, system.opus, meta.json}` —
48/16 kHz mono Opus (~14–22 MB/hour/track), whisper-ready; `meta.json` is
written atomically. Transcripts, summaries, and speaker labels land in the
same folder; the GUI shows them in-app (view button; search + filters on the
list; find-in-transcript with highlight).

## Project

Conventions: `AGENTS.md` · design tokens: `DESIGN.md` · verification surfaces:
`feature-map/`.
