# Feature: system tray, close-to-tray, and launch at startup

## User path
- Tray icon ("Notes", pastel app icon) appears whenever the GUI runs and is
  removed on exit. While the window is hidden, eframe runs `App::logic`
  instead of `App::ui`; a shared `tick()` pumps tray commands, recorder
  events, close requests, and the silence watchdog in both paths so quick
  actions and live capture stay responsive while hidden. Double-clicking the icon (or choosing `Open Notes` /
  `Ouvrir Notes`) restores and focuses the main window.
- Tray menu quick actions: `Open Notes`/`Ouvrir Notes`,
  `Start recording`/`Démarrer l'enregistrement`,
  `Pause recording`/`Mettre en pause` or `Resume recording`/`Reprendre l'enregistrement`,
  `Stop recording`/`Arrêter l'enregistrement`, checkable
  `Auto-record meetings`/`Enregistrer les réunions automatiquement`,
  checkable `Launch at Windows startup`/`Lancer au démarrage de Windows`,
  and `Quit Notes`/`Quitter Notes`.
- Pause and Stop are disabled while idle; Start recording is disabled while
  recording or stopping.
- `Quit Notes` stops and finalizes any active recording (Ogg EOS +
  `meta.json`) before exiting; it never leaves a ghost tray icon.
- When `Launch at Windows startup` is enabled (Settings → App or tray),
  closing the window with X hides it to the tray instead of quitting.
  When disabled, X quits normally (and removes the tray icon).
- Launching with `--autostart` (used by the per-user Windows Run entry)
  starts hidden in the tray. If tray creation fails, the window is shown
  rather than leaving an invisible process.
- Launching Notes again from the Start Menu while an instance is already
  running restores/focuses that instance via a per-user named mutex
  (`Local\WettekNotes.GUI.SingleInstance`) instead of killing it. CLI
  commands (`--transcribe`, `--selftest`, `--voices`, `--list-devices`)
  never take the GUI mutex.

## Privileges and storage
- Autostart writes only `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`
  value `WettekNotes` = `"<current-exe>" --autostart` via Win32 registry
  APIs. No administrator rights, Windows Service, or Task Scheduler entry.
- Paths containing `"` are rejected; disabling tolerates a missing value.
  At startup `settings.launch_at_startup` reflects the actual registry value.

## Deterministic selectors
- Tray icon tooltip: `Notes`; overflow window class `NotifyIconOverflowWindow`
  or taskbar `Shell_TrayWnd` → `SystemTray`.
- Menu items (UIA names): `Open Notes`/`Ouvrir Notes`, `Start recording`/
  `Démarrer l'enregistrement`, `Pause recording`/`Mettre en pause`,
  `Stop recording`/`Arrêter l'enregistrement`, `Auto-record meetings`/
  `Enregistrer les réunions automatiquement`, `Launch at Windows startup`/
  `Lancer au démarrage de Windows`, `Quit Notes`/`Quitter Notes`.
- Settings checkbox: `Launch at Windows startup (minimize to tray)` /
  `Lancer au démarrage de Windows (réduire dans la zone de notification)`.

## What Proves It Works
- `cargo test --bin WettekNotes` covers Run command quoting/injection guard,
  stale-path detection, menu ID mapping, and quick-action enablement.
- With startup disabled, `WM_CLOSE` exits the process. With startup enabled,
  `WM_CLOSE` hides the window while the process stays alive; launching a
  second GUI instance restores the same PID; `Quit Notes` exits and removes
  the registry-independent tray icon.
Hidden launch: the main window starts hidden in the tray whenever `--autostart` is passed OR Settings → `Launch at startup` is enabled (falls back to showing the window only if tray creation fails). Clicking the tray icon or relaunching Notes restores the window via the single-instance mutex.
Isolated test instance: `WettekNotes --instance-suffix <name>` runs a sandboxed second instance (mutex `Local\WettekNotes.GUI.SingleInstance.<name>`, settings + recordings under `%TEMP%\WettekNotes-test-<name>` seeded once from real `settings.json`; tray icon, meeting observer, auto-record, setup probe, and ASR prewarm disabled; window forced visible). Note: eframe `glow` cannot create an OpenGL context on a hidden Win32 desktop (software OpenGL 1.1 only), so use `--instance-suffix` for isolated visible-desktop UIA runs when the owner is idle, or `--selftest N` for headless checks.
