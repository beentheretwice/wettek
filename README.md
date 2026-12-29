# Notes

Windows note-taking app for meetings. Captures your microphone and system
audio on two separate tracks, transcribes and labels speakers locally while
you record, and writes a cited summary when the call ends. Rejoining a call
within an hour offers to link the new recording as Part N of the same note.

## Download

Grab `WettekNotes.exe` (or the zip) from the latest
[GitHub Release](https://github.com/beentheretwice/wettek/releases/latest).
On first launch, **••• → Install to Start Menu** installs for the current
user without admin rights. The built-in setup downloads the speech and
speaker models plus the ONNX Runtime library on first run; Python is only
needed if you switch to the Whisper transcription engine in Settings.

## Build from source

Prerequisites:

- Windows, Rust toolchain (`cargo`)
- Optional Whisper fallback: Python 3 + `pip install -r requirements.txt`
- Optional manual model fetch: `powershell tools/get-models.ps1`
- `ffmpeg` on PATH (audio import helpers)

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

## Privacy & telemetry

All speech and speaker models run locally. Telemetry is disabled across every
runtime: ONNX Runtime is initialized with `with_telemetry(false)`, Python
workers set `HF_HUB_DISABLE_TELEMETRY=1`, `DO_NOT_TRACK=1`,
`ANONYMIZED_TELEMETRY=False`, and `CACTUS_TELEMETRY=0`, and cached Whisper
models run with `HF_HUB_OFFLINE=1` (`local_files_only=True`) so transcription
makes zero network calls. Model downloads happen only during first-run setup
from pinned official sources (Hugging Face, nuget.org, PyPI). The only
outbound request with transcript text is the summary call to your configured
LLM endpoint in Settings.
