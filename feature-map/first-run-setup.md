# Feature: first-run setup

Startup dependency check with guided install. Probes run on a background
thread (`setup::find_python` + `probe_with`); when nothing is missing the
app starts silently with no dialog.

## User Path
Launch with a missing component → centered modal "First-run setup" /
"Configuration initiale" listing what is missing → `Download & install` /
`Télécharger et installer` → progress bar + scrolling log → dialog closes,
banner "setup complete — everything is ready" / "configuration terminée —
tout est prêt". `Re-check` re-probes; `Later` dismisses until next launch.

## What is checked / installed (official sources, exact versions only)
- **Live speech model (Nemotron 3.5 INT8, ~700 MB)**: probed via
  `asr::models_present()`; downloaded from Hugging Face
  `laniakita/nemotron-3.5-asr-streaming-0.6b-ONNX` (OpenMDW-1.1) into
  `tools/models/nemotron-3.5-int8/` (`config.json`, `decoder_joint.int8.onnx`,
  `encoder.int8.onnx`, `encoder.int8.onnx.data`, `tokenizer.model`, stored
  as `encoder.onnx` / `encoder.onnx.data` for `parakeet-rs` plus a
  same-inode NTFS hard-link `encoder.int8.onnx.data` so ONNX Runtime's
  graph-internal external-data path validation succeeds).
- **TinyASR speech models (Telegram, ~75 MB compressed, EN/FR packs)**:
  only required when Settings -> Transcription -> engine is `tinyasr`;
  probed via `tiny_asr::models_present()`; downloaded from Hugging Face
  `TelegramMessenger/TinyASR` (`models/*.gz`, Apache-2.0) into
  `tools/models/tinyasr/` and gunzipped in place: `silero_vad.onnx`,
  `tinypar.tpar`, `tinylid.bin`, `en-es-it-pt.tzf`, `fr-de.tzf` (the
  Nemotron 3.5 model is not required for this engine).
- **Speaker diarization model (Nemotron-3 Sortformer INT8, ~110 MB)**:
  probed at `tools/models/nemotron3_diar_v3.mm-int8.onnx`; downloaded from
  Hugging Face `ooobo/nemotron-3-diarization-onnx-int8` (derived from NVIDIA
  `nvidia/Nemotron-3-Diarization`, OpenMDW-1.1).
- **ONNX Runtime 1.31.1** (nuget.org, ~55 MB): extracted from the official
  nupkg into `tools/models/onnxruntime.dll`.
- **Legacy fallback speaker models** (~35 MB): pyannote segmentation 3.0 +
  3dspeaker CAM++ (k2-fsa releases) so the fallback diarizer works offline.
- **Python 3.12.9 + faster-whisper 1.2.1 / av 18.1.1** (optional fallback):
  only required when Settings → Transcription → engine is `faster-whisper`.
  With the default Nemotron engine, missing Python does not block setup or
  recording. When Whisper is selected, CPython 3.12.9 is installed via
  `winget install Python.Python.3.12 --version 3.12.9 --scope user` (official
  python.org manifest) and PyPI pins in `requirements.txt` via `pip` +
  `ensurepip`, followed by the `small` weight prefetch.
- Standalone installs place `transcribe.py`, `get-models.ps1`, and
  `requirements.txt` in a real `%LOCALAPPDATA%\Programs\WettekNotes\tools`
  folder (no dependency on a source checkout).

## Deterministic Selectors / Accessibility Labels
- Window title: `First-run setup` / `Configuration initiale`
- Buttons: `Download & install`/`Télécharger et installer` (disabled while
  running or when Python is missing without winget), `Re-check`/`Revérifier`,
  `Later`/`Plus tard`, `Retry`/`Réessayer` after a failure, `python.org`
- Progress: `ProgressBar` + last 5 log lines; failures render
  `setup failed:`/`échec de la configuration:` in the danger color

## What Proves It Works
All present → no dialog. Models renamed away → dialog lists only the models
line → install → percentage log advances → dialog closes → banner → the
three model files exist and `find_models_dir` succeeds. A dead install
worker surfaces as an error (channel-disconnect detection), double-clicks
are ignored while running.

Downloads are cached in `%LOCALAPPDATA%\WettekNotes\cache` (keyed by the
versioned URL filename; pip/HF/winget keep their own caches) — a repair or
reinstall links from the cache instead of re-downloading. Integrity is
trust-on-first-use: the first official download records its SHA-256 in
`cache\checksums.json`; every cache hit and repair must match, a mismatch
purges the cache entry and retries fresh once, and a still-mismatching
fresh download is treated as an upstream rotation and re-pinned with a log
note. Nothing is hardcoded, so upstream version changes never brick setup.

Corner cases (hardened): a download only counts complete when the byte
count matches content-length (clean-FIN drops are rejected); every download
retries up to 3 times with 1 s/3 s backoff and per-process `.part` names
(concurrent instances never clobber each other); every artifact step is
idempotent so Retry after a crash resumes only what is missing; stale
extract dirs are cleaned before re-extraction; winget "already installed"
falls back to interpreter detection instead of erroring; broken pip is
recovered via ensurepip.
