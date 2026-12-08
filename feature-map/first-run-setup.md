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
- **Python 3.12.9**: detected on PATH (Microsoft Store stub never counts) or
  in `%LOCALAPPDATA%\Programs\Python\Python3*`; installed via
  `winget install Python.Python.3.12 --version 3.12.9 --scope user`
  (winget verifies the python.org installer hash). No winget → amber note +
  `python.org` button + Re-check.
- **faster-whisper 1.2.1 + av 18.1.1** (PyPI, pinned in requirements.txt,
  embedded via include_str): `pip install`, with `ensurepip` recovery when
  pip itself is broken; then the whisper `small` weights are pre-fetched so
  the first transcription does not stall.
- **Speaker models** (~600 MB): pyannote segmentation (k2-fsa release
  tar.bz2), 3dspeaker embedding (k2-fsa release), onnxruntime 1.31.1
  (nuget.org) — `.part` + rename, extraction via System32 tar into a created
  dir; target = existing models dir or `tools/models` next to the exe.
  `find_models_dir` requires all three files including onnxruntime.dll.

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

Corner cases (hardened): a download only counts complete when the byte
count matches content-length (clean-FIN drops are rejected); every download
retries up to 3 times with 1 s/3 s backoff and per-process `.part` names
(concurrent instances never clobber each other); every artifact step is
idempotent so Retry after a crash resumes only what is missing; stale
extract dirs are cleaned before re-extraction; winget "already installed"
falls back to interpreter detection instead of erroring; broken pip is
recovered via ensurepip.
