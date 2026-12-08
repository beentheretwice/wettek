# Self install / uninstall

Per-user install managed from the app menu; no admin rights, no console
window flashes (all shell spawns go through `proc::hide_console`).

## Reach

List view → `•••` menu → state-dependent entry (disabled while an install
operation is running):

- not installed → UIA name `Install to Start Menu`
- installed → UIA name `Uninstall Notes`

Installed state = `%LOCALAPPDATA%\Programs\Notes\notes.exe` exists (a legacy `Programs\wettek` install + `wettek.lnk` are removed on install).

## Behavior

- **Install**: copies the running exe to `%LOCALAPPDATA%\Programs\wettek\`,
  junctions `tools` (models, ONNX runtime, transcribe.py) when a repo/dev
  tools dir is detected, hardlinks `vocab.txt`/`vocab.local.txt`, junctions
  `%APPDATA%\wettek\recordings` to a detected repo recordings dir, creates
  Start Menu shortcut `wettek.lnk`. Banner: "installed — wettek is in the
  Start Menu"; entry flips to `Uninstall wettek` without restart.
- **Uninstall**: removes shortcut + program files. Invoked from the installed
  exe, the app spawns a detached self-delete (`rd /s /q` after ~2 s), then
  closes its own window. Invoked from a dev copy, it removes files and keeps
  running. User data in `%APPDATA%\wettek` (settings, voices.json, app.ron,
  recordings junction) is never touched.

## Proof

- Install: `wettek.lnk` exists under Start Menu `Programs`; the installed exe
  launches standalone (sessions list loads via the recordings junction).
- Uninstall: shortcut and install dir gone; `%APPDATA%\wettek` intact.
- No console window appears at any point (CREATE_NO_WINDOW on every spawn).
