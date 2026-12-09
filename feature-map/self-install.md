# Self install / uninstall

Per-user install managed from the app menu; no admin rights, no console
window flashes (all shell spawns go through `proc::hide_console`).

## Reach

List view → `•••` menu → state-dependent entry (disabled while an install
operation is running):

- not installed → UIA name `Install to Start Menu`
- installed → UIA name `Uninstall Notes`

Installed state = `%LOCALAPPDATA%\Programs\WettekNotes\WettekNotes.exe` exists.

## Behavior

- **Install**: copies the running exe to `%LOCALAPPDATA%\Programs\WettekNotes\`,
  junctions `tools` (models, ONNX runtime, transcribe.py) when a repo/dev
  tools dir is detected, hardlinks `vocab.txt`/`vocab.local.txt`, junctions
  `%APPDATA%\WettekNotes\recordings` to a detected repo recordings dir, creates
  Start Menu shortcut `Notes.lnk`. Banner: "installed — Notes is in the
  Start Menu"; entry flips to `Uninstall Notes` without restart.
- **Uninstall**: removes shortcut + program files. Invoked from the installed
  exe, the app spawns a detached self-delete (`rd /s /q` after ~2 s), then
  closes its own window. Invoked from a dev copy, it removes files and keeps
  running. User data in `%APPDATA%\WettekNotes` (settings, voices.json, app.ron,
  recordings junction) is never touched.

## Proof

- Install: `Notes.lnk` exists under Start Menu `Programs`; the installed exe
  launches standalone (sessions list loads via the recordings junction).
- Uninstall: shortcut and install dir gone; `%APPDATA%\WettekNotes` intact.
- No console window appears at any point (CREATE_NO_WINDOW on every spawn).
