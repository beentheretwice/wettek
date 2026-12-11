# Feature Map — Notes (desktop)

Contract between code and verification: `verify-cli drive --uia-name` selectors
come from these files. Update in the same commit as the feature; delete with it.

Selectors are documented in English. The UI is localized (auto OS detection +
••• → Language / Langue): force English before selector verification, or map
labels via `src/i18n.rs` (`tr()` table) for the active language.

| File | Feature | Reachable via | Proven by |
|---|---|---|---|
| [record.md](record.md) | Two-track recording (mic + system) | List view, "Start" | mic.opus + system.opus + meta.json in a new session dir |
| [library-list.md](library-list.md) | Session list, search, filter chips | List view (default) | Rows render; chips filter; title search narrows |
| [session-detail.md](session-detail.md) | In-app detail: summary + transcript | Row "view" button | Title, summary card, speaker-colored transcript lines |
| [find-in-transcript.md](find-in-transcript.md) | Find bar: filter/highlight/navigate | Detail view find field | n/N counter; prev/next scrolls to match |
| [tasks.md](tasks.md) | Task center: parallel transcribe jobs | Row "transcribe" | Tasks card with progress %, pause, cancel |
| [summarize.md](summarize.md) | LLM summary (Kimi for Coding) | Detail "summarize" | summary.md written; card appears on reload |
| [settings.md](settings.md) | LLM settings window | "•••" menu → "Settings…" | Editable endpoint/model/key; Save persists |
| [self-install.md](self-install.md) | Per-user install/uninstall | "•••" menu → state-dependent entry | Shortcut + install dir appear/disappear; user data preserved |
| [first-run-setup.md](first-run-setup.md) | Dependency check + guided install | automatic at startup when components missing | Dialog lists missing parts; install shows progress; banner on completion |
| [meeting-detect.md](meeting-detect.md) | Detect Teams/Zoom/Meet calls via Win32 UIA, prompt or opt-in auto-record, roster capture, hybrid meeting-end stop |
| [tray-and-startup.md](tray-and-startup.md) | System tray quick actions, close-to-tray, per-user HKCU autostart, single-instance focus handoff |
