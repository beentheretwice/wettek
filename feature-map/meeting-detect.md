# Meeting detection and prompt-to-record

## User path
1. With Settings → Recording → "Detect conference meetings (Teams, Meet)" / "Détecter les réunions (Teams, Meet)" enabled (default), a background thread polls every 500 ms using a cached-PID title check (plain EnumWindows + GetWindowTextW; Meet/Zoom detected in <=500 ms) and runs the read-only UIA hangup-button check every 1 s only when a Teams/browser candidate exists (<=1 s latency). While any recording is ongoing (Arc<AtomicBool> recording_active), all window/process/UIA scans pause completely and no false MeetingEvent::Ended is emitted.
2. When native Teams (`hangup-button` AutomationId), Teams in Edge/Chrome (`hangup-button` in the browser UIA tree), Zoom (`Zoom Meeting` / `Zoom Workplace` window title), or Google Meet in Edge/Chrome (`Meet - ...` window title) is detected while Notes is Idle, a prompt card appears above the record panel: "Meeting detected in {app}. Record it?" / "Réunion détectée dans {app}. Enregistrer ?".
3. Clicking "Record" / "Enregistrer" starts two-track recording immediately (no consent dialog). Clicking "Dismiss" / "Ignorer" hides the prompt until the next detected call. If the opt-in "Automatically record detected meetings" / "Enregistrer automatiquement les réunions détectées" toggle (Settings → Recording, or the tray checkmark) is on, a detected call while Idle starts recording immediately without the prompt, shows a top banner "Recording started automatically in {app}" / "Enregistrement démarré automatiquement dans {app}", and never re-triggers for the same call (`should_auto_record` dedupe until `MeetingEvent::Ended`). Default is off.
4. The meeting window title is parsed by `extract_meeting_title` (strips unread `(N)` prefixes, browser suffixes, `Conversation |` / `Réunion |` prefixes, and `| Microsoft Teams`; Meet room codes like `Meet - abc-defg-hij` are not used as note titles). Both prompt-Record and auto-record persist it as `meta.json` `title` plus `meta.json` `meeting_app` (`Teams`, `Google Meet`, `Zoom`, `Slack`). The library row meta line and detail subtitle show the meeting app badge (accent color) before the duration.
5. When Teams exposes its participant roster (`calling-roster-item-*` AutomationIds), names are captured for offline roster-aware speaker fusion (`src/meeting.rs`). Roster size never forces the speaker count.
6. When the call ends while recording, the silence watchdog tightens to a 10-second timeout with a 15-second warning countdown (never an instant stop); any voice activity cancels it.

## Deterministic selectors
- Record button: UIA name `"Record"` (EN) / `"Enregistrer"` (FR) inside the record panel group.
- Dismiss button: UIA name `"Dismiss"` (EN) / `"Ignorer"` (FR).
- Settings toggle: UIA checkbox name `"Detect conference meetings (Teams, Meet)"` (EN) / `"Détecter les réunions (Teams, Meet)"` (FR).

## What Proves It Works
- `cargo test --bin WettekNotes` covers window/title classification (`observers.rs`) and roster fusion + tightened-timeout state transitions (`meeting.rs`).
- Native Teams French/English call UI exposes `hangup-button` regardless of UI locale; leaving the call removes `hangup-button` and triggers `MeetingEvent::Ended`.
- No recording starts without an explicit click on Record (or the normal Start button).
