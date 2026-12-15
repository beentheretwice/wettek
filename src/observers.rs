use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;

use crate::meeting::{
    AudioCallTracker, HANGUP_REQUIRED_MISSES, HangupDebounce, MeetingApp, MeetingEvent,
    extract_meeting_title, fallback_call_title, meeting_app_key, peak_is_active,
};

pub fn observer_log(msg: &str) {
    let Ok(base) = std::env::var("APPDATA") else { return };
    let dir = std::path::PathBuf::from(base).join("WettekNotes");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("observer.log");
    if path.metadata().map(|m| m.len() > 2 * 1024 * 1024).unwrap_or(false) {
        let _ = std::fs::write(&path, "");
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        use std::io::Write;
        let _ = writeln!(f, "[{}] {msg}", chrono::Local::now().to_rfc3339());
    }
}

pub fn classify_window(process: &str, title: &str) -> Option<MeetingApp> {
    let proc = process.to_ascii_lowercase();
    let base = proc.rsplit(['\\', '/']).next().unwrap_or(&proc);
    match base {
        "ms-teams.exe" | "ms-teams" => {
            if title.contains("| Microsoft Teams") {
                Some(MeetingApp::Teams)
            } else {
                None
            }
        }
        "zoom.exe" | "zoom" => {
            if title.contains("Zoom Meeting") || title.contains("Zoom Workplace") {
                Some(MeetingApp::Zoom)
            } else {
                None
            }
        }
        "msedge.exe" | "chrome.exe" | "msedge" | "chrome" => {
            let t = title.trim();
            if t.starts_with("Meet - ") || t.contains(") Meet - ") {
                Some(MeetingApp::Meet)
            } else if t.contains("| Microsoft Teams") {
                Some(MeetingApp::Teams)
            } else {
                None
            }
        }
        _ => None,
    }
}

pub fn parse_roster_item(automation_id: &str, name: &str) -> Option<String> {
    if !automation_id.starts_with("calling-roster-item-") {
        return None;
    }
    let clean = name
        .split([',', '('])
        .next()
        .unwrap_or(name)
        .trim()
        .to_string();
    if clean.is_empty() { None } else { Some(clean) }
}

pub const FAST_TICK_MS: u64 = 500;
pub const RECORDING_TICK_MS: u64 = 1000;
pub const UIA_EVERY_TICKS: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObserverAction {
    SkipRecording,
    TitlesOnly,
    TitlesAndUia,
}

pub fn action_for_tick(recording: bool, tick: u32) -> ObserverAction {
    if recording {
        ObserverAction::SkipRecording
    } else if tick.is_multiple_of(UIA_EVERY_TICKS) {
        ObserverAction::TitlesAndUia
    } else {
        ObserverAction::TitlesOnly
    }
}

pub fn should_report_call(action: ObserverAction, has_candidate: bool, uia_confirmed: bool) -> bool {
    if !has_candidate {
        return false;
    }
    uia_confirmed || action == ObserverAction::TitlesOnly
}

pub fn spawn_observer(tx: Sender<MeetingEvent>, recording_active: Arc<AtomicBool>) {
    #[cfg(windows)]
    {
        std::thread::Builder::new()
            .name("meeting-observer".into())
            .spawn(move || windows_impl::run(tx, recording_active))
            .ok();
    }
    #[cfg(not(windows))]
    {
        let _ = (tx, recording_active);
    }
}

#[cfg(windows)]
mod windows_impl {
    use super::*;
    use std::collections::HashSet;
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    use std::sync::mpsc::Sender;
    use windows::core::Interface;
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator,
        MMDeviceEnumerator,
    };
    use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
    };
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationCondition, IUIAutomationElement,
        TreeScope_Descendants, UIA_AutomationIdPropertyId, UIA_ClassNamePropertyId,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsWindow,
        IsWindowVisible,
    };

    fn make_bstr_variant(s: &str) -> VARIANT {
        VARIANT::from(s)
    }

    struct WindowInfo {
        hwnd: HWND,
        pid: u32,
        title: String,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
        // SAFETY: lparam is the &mut Vec<WindowInfo> pointer passed to EnumWindows below.
        unsafe {
        let list = &mut *(lparam.0 as *mut Vec<WindowInfo>);
        if !IsWindowVisible(hwnd).as_bool() {
            return windows::core::BOOL(1);
        }
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return windows::core::BOOL(1);
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let n = GetWindowTextW(hwnd, &mut buf);
        if n <= 0 {
            return windows::core::BOOL(1);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        list.push(WindowInfo {
            hwnd,
            pid,
            title: String::from_utf16_lossy(&buf[..n as usize]),
        });
        windows::core::BOOL(1)
        }
    }

    fn all_teams_pids() -> HashSet<u32> {
        use windows::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
            TH32CS_SNAPPROCESS,
        };
        let mut out = HashSet::new();
        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
            let mut entry = PROCESSENTRY32W::default();
            entry.dwSize = core::mem::size_of::<PROCESSENTRY32W>() as u32;
            if Process32FirstW(snap, &mut entry).is_ok() {
                loop {
                    let end = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
                    let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
                    if name.eq_ignore_ascii_case("ms-teams.exe") {
                        out.insert(entry.th32ProcessID);
                    }
                    if Process32NextW(snap, &mut entry).is_err() {
                        break;
                    }
                }
            }
            let _ = windows::Win32::Foundation::CloseHandle(snap);
        }
        out
    }

    fn max_teams_peak(mgr: &IAudioSessionManager2, pids: &HashSet<u32>) -> f32 {
        if pids.is_empty() {
            return 0.0;
        }
        unsafe {
            let Ok(en) = mgr.GetSessionEnumerator() else { return 0.0 };
            let n = en.GetCount().unwrap_or(0);
            let mut peak = 0.0f32;
            for i in 0..n {
                let Ok(ctl) = en.GetSession(i) else { continue };
                let Ok(ctl2) = ctl.cast::<IAudioSessionControl2>() else { continue };
                let Ok(pid) = ctl2.GetProcessId() else { continue };
                if !pids.contains(&pid) {
                    continue;
                }
                if let Ok(meter) = ctl.cast::<IAudioMeterInformation>() {
                    if let Ok(p) = meter.GetPeakValue() {
                        peak = peak.max(p);
                    }
                }
            }
            peak
        }
    }

    fn best_teams_title(windows: &[WindowInfo], pids: &HashSet<u32>) -> String {
        let mut fallback: Option<String> = None;
        for w in windows {
            if !pids.contains(&w.pid) {
                continue;
            }
            let t = w.title.trim();
            if t.is_empty() {
                continue;
            }
            if let Some(subj) = t.strip_suffix("| Microsoft Teams") {
                let subj = subj.trim();
                if !subj.is_empty() && !matches!(subj, "Activity" | "Chat" | "Teams" | "Calendar" | "Calls" | "Files" | "OneDrive" | "Apps") {
                    return subj.to_string();
                }
            }
            if fallback.is_none() {
                fallback = Some(t.to_string());
            }
        }
        fallback.unwrap_or_else(|| {
            fallback_call_title(&MeetingApp::Teams, &chrono::Local::now().format("%H:%M").to_string())
        })
    }

    fn process_name(pid: u32) -> Option<String> {
        use windows::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
            TH32CS_SNAPPROCESS,
        };
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
            let mut entry = PROCESSENTRY32W::default();
            entry.dwSize = core::mem::size_of::<PROCESSENTRY32W>() as u32;
            if Process32FirstW(snap, &mut entry).is_ok() {
                loop {
                    if entry.th32ProcessID == pid {
                        let end = entry
                            .szExeFile
                            .iter()
                            .position(|&c| c == 0)
                            .unwrap_or(entry.szExeFile.len());
                        let _ = windows::Win32::Foundation::CloseHandle(snap);
                        return Some(String::from_utf16_lossy(&entry.szExeFile[..end]));
                    }
                    if Process32NextW(snap, &mut entry).is_err() {
                        break;
                    }
                }
            }
            let _ = windows::Win32::Foundation::CloseHandle(snap);
        }
        None
    }

    fn read_roster(
        el: &IUIAutomationElement,
        cond: &IUIAutomationCondition,
    ) -> HashSet<String> {
        let mut names = HashSet::new();
        unsafe {
            if let Ok(items) = el.FindAll(TreeScope_Descendants, cond) {
                let n = items.Length().unwrap_or(0);
                for i in 0..n {
                    if let Ok(item) = items.GetElement(i)
                        && let Ok(id) = item.CurrentAutomationId()
                        && let Ok(nm) = item.CurrentName()
                        && let Some(clean) = parse_roster_item(&id.to_string(), &nm.to_string())
                    {
                        names.insert(clean);
                    }
                }
            }
        }
        names
    }

    pub fn run(tx: Sender<MeetingEvent>, recording_active: Arc<AtomicBool>) {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let Ok(uia): windows::core::Result<IUIAutomation> =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
            else {
                return;
            };

            let hangup_cond: IUIAutomationCondition = match uia.CreatePropertyCondition(
                UIA_AutomationIdPropertyId,
                &make_bstr_variant("hangup-button"),
            ) {
                Ok(c) => c,
                Err(_) => return,
            };
            let roster_cond: IUIAutomationCondition = match uia.CreatePropertyCondition(
                UIA_ClassNamePropertyId,
                &make_bstr_variant("ui-TreeItemPersonaLayout"),
            ) {
                Ok(c) => c,
                Err(_) => return,
            };

            let mut active_app: Option<MeetingApp> = None;
            let mut active_hwnd: Option<HWND> = None;
            let mut hangup_watch = HangupDebounce::default();
            let mut audio_tracker = AudioCallTracker::default();
            let mut teams_pids: HashSet<u32> = HashSet::new();
            let audio_mgr: Option<IAudioSessionManager2> = (|| unsafe {
                let enumr: IMMDeviceEnumerator =
                    CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER).ok()?;
                let dev = enumr.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
                dev.Activate(CLSCTX_INPROC_SERVER, None).ok()
            })();
            observer_log(&format!(
                "observer started (wasapi_audio={})",
                audio_mgr.is_some()
            ));
            let mut last_roster: HashSet<String> = HashSet::new();
            let mut proc_cache: HashMap<u32, Option<String>> = HashMap::new();
            let mut tick = 0u32;
            let mut elapsed_s = 0.0f64;

            loop {
                std::thread::sleep(Duration::from_millis(FAST_TICK_MS));
                tick = tick.wrapping_add(1);
                elapsed_s += FAST_TICK_MS as f64 / 1000.0;
                let action = action_for_tick(recording_active.load(Ordering::Relaxed), tick);
                if tick % 4 == 1 {
                    teams_pids = all_teams_pids();
                }
                let peak = audio_mgr
                    .as_ref()
                    .map(|m| max_teams_peak(m, &teams_pids))
                    .unwrap_or(0.0);
                let audio_active = peak_is_active(peak);
                let audio_started = audio_tracker.observe(audio_active);
                if audio_started {
                    observer_log(&format!("Teams audio active (peak={peak:.4}, pids={})", teams_pids.len()));
                }
                if action == ObserverAction::SkipRecording {
                    if tick % UIA_EVERY_TICKS == 0 {
                        if let (Some(app), Some(hwnd)) = (active_app.clone(), active_hwnd) {
                            if IsWindow(Some(hwnd)).as_bool() {
                                let mut buf = [0u16; 256];
                                let n = GetWindowTextW(hwnd, &mut buf);
                                let title = if n > 0 {
                                    String::from_utf16_lossy(&buf[..n as usize])
                                } else {
                                    String::new()
                                };
                                let present = if app == MeetingApp::Meet {
                                    classify_window("msedge.exe", &title) == Some(MeetingApp::Meet)
                                } else {
                                    uia.ElementFromHandle(hwnd)
                                        .ok()
                                        .and_then(|root| {
                                            root.FindFirst(TreeScope_Descendants, &hangup_cond).ok()
                                        })
                                        .is_some()
                                };
                                let was_ended = hangup_watch.ended;
                                if hangup_watch.observe(present) {
                                    if tx.send(MeetingEvent::Ended { app: app.clone(), at_s: elapsed_s }).is_err() {
                                        return;
                                    }
                                } else if was_ended && present {
                                    if tx.send(MeetingEvent::Started {
                                        app: app.clone(),
                                        title: extract_meeting_title(&app, &title),
                                        at_s: elapsed_s,
                                    }).is_err() {
                                        return;
                                    }
                                }
                            } else {
                                active_hwnd = None;
                                if audio_active {
                                    hangup_watch.observe(true);
                                } else if audio_tracker.take_silence_end()
                                    && tx.send(MeetingEvent::Ended { app: app.clone(), at_s: elapsed_s }).is_err()
                                {
                                    return;
                                }
                            }
                        }
                    }
                    if active_hwnd.is_none() && tick % UIA_EVERY_TICKS == 0 {
                        if let Some(want_app) = active_app.clone() {
                            let mut wins: Vec<WindowInfo> = Vec::new();
                            let _ = EnumWindows(Some(enum_cb), LPARAM(&mut wins as *mut _ as isize));
                            for w in &wins {
                                let len = GetWindowTextLengthW(w.hwnd);
                                if len <= 0 {
                                    continue;
                                }
                                let mut buf = vec![0u16; (len + 1) as usize];
                                let n = GetWindowTextW(w.hwnd, &mut buf);
                                if n <= 0 {
                                    continue;
                                }
                                let title = String::from_utf16_lossy(&buf[..n as usize]);
                                let is_match = match want_app {
                                    MeetingApp::Teams => title.contains("| Microsoft Teams")
                                        && uia.ElementFromHandle(w.hwnd)
                                            .ok()
                                            .and_then(|root| root.FindFirst(TreeScope_Descendants, &hangup_cond).ok())
                                            .is_some(),
                                    MeetingApp::Meet => classify_window("msedge.exe", &title) == Some(MeetingApp::Meet),
                                    _ => false,
                                };
                                if is_match {
                                    active_hwnd = Some(w.hwnd);
                                    hangup_watch = HangupDebounce::default();
                                    if tx.send(MeetingEvent::Started {
                                        app: want_app.clone(),
                                        title: extract_meeting_title(&want_app, &title),
                                        at_s: elapsed_s,
                                    }).is_err() {
                                        return;
                                    }
                                    break;
                                }
                            }
                        }
                    }
                    if active_hwnd.is_none()
                        && active_app == Some(MeetingApp::Teams)
                        && !audio_active
                        && audio_tracker.take_silence_end()
                    {
                        if let Some(app) = active_app.clone() {
                            observer_log("call ended via Teams audio silence (30 s)");
                            if tx.send(MeetingEvent::Ended { app, at_s: elapsed_s }).is_err() {
                                return;
                            }
                        }
                    }
                    std::thread::sleep(Duration::from_millis(RECORDING_TICK_MS - FAST_TICK_MS));
                    continue;
                }

                let mut windows: Vec<WindowInfo> = Vec::new();
                let _ = EnumWindows(Some(enum_cb), LPARAM(&mut windows as *mut _ as isize));
                if proc_cache.len() > 512 {
                    proc_cache.clear();
                }

                let mut found_call: Option<(MeetingApp, Option<String>, Option<IUIAutomationElement>)> = None;
                for w in &windows {
                    let proc = proc_cache
                        .entry(w.pid)
                        .or_insert_with(|| process_name(w.pid));
                    let Some(proc) = proc.as_deref() else { continue };
                    let Some(app) = classify_window(proc, &w.title) else { continue };
                    let title = extract_meeting_title(&app, &w.title);
                    if app == MeetingApp::Meet {
                        active_hwnd = Some(w.hwnd);
                        found_call = Some((app, title, None));
                        break;
                    }
                    if action == ObserverAction::TitlesAndUia {
                        let Ok(root) = uia.ElementFromHandle(w.hwnd) else { continue };
                        if let Ok(el) = root.FindFirst(TreeScope_Descendants, &hangup_cond) {
                            active_hwnd = Some(w.hwnd);
                            found_call = Some((app, title, Some(el)));
                            break;
                        }
                    } else if should_report_call(action, active_app == Some(app.clone()), false) {
                        found_call = Some((app, title, None));
                        break;
                    }
                }

                if found_call.is_none() && audio_tracker.in_call {
                    let title = best_teams_title(&windows, &teams_pids);
                    active_hwnd = None;
                    found_call = Some((MeetingApp::Teams, Some(title), None));
                }
                if found_call.is_some() {
                    hangup_watch = HangupDebounce::default();
                }
                match (active_app.clone(), found_call) {
                    (None, Some((app, title, maybe_el))) => {
                        observer_log(&format!(
                            "call started: app={} title={:?} source={}",
                            meeting_app_key(&app),
                            title,
                            if maybe_el.is_some() { "uia" } else { "audio/title" }
                        ));
                        if tx.send(MeetingEvent::Started { app: app.clone(), title, at_s: elapsed_s }).is_err() {
                            return;
                        }
                        if let Some(el) = &maybe_el {
                            let names = read_roster(el, &roster_cond);
                            if !names.is_empty() {
                                last_roster = names.clone();
                                let mut list: Vec<String> = names.into_iter().collect();
                                list.sort();
                                let _ = tx.send(MeetingEvent::Roster { app: app.clone(), names: list });
                            }
                        }
                        active_app = Some(app);
                    }
                    (Some(app), Some((_, _, maybe_el))) => {
                        if let Some(el) = &maybe_el {
                            let names = read_roster(el, &roster_cond);
                            if !names.is_empty() && names != last_roster {
                                last_roster = names.clone();
                                let mut list: Vec<String> = names.into_iter().collect();
                                list.sort();
                                let _ = tx.send(MeetingEvent::Roster { app: app.clone(), names: list });
                            }
                        }
                    }
                    (Some(app), None) => {
                        observer_log(&format!("call ended: app={}", meeting_app_key(&app)));
                        active_hwnd = None;
                        last_roster.clear();
                        if tx.send(MeetingEvent::Ended { app, at_s: elapsed_s }).is_err() {
                            return;
                        }
                        active_app = None;
                    }
                    (None, None) => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_skips_all_scans() {
        for tick in 0..6 {
            assert_eq!(action_for_tick(true, tick), ObserverAction::SkipRecording);
        }
        assert_eq!(action_for_tick(false, 2), ObserverAction::TitlesAndUia);
        assert_eq!(action_for_tick(false, 3), ObserverAction::TitlesOnly);
        assert_eq!(action_for_tick(false, 4), ObserverAction::TitlesAndUia);
    }

    #[test]
    fn teams_call_does_not_flap_between_uia_ticks() {
        assert!(should_report_call(ObserverAction::TitlesAndUia, true, true));
        assert!(!should_report_call(ObserverAction::TitlesAndUia, true, false));
        assert!(should_report_call(ObserverAction::TitlesOnly, true, false));
        assert!(!should_report_call(ObserverAction::TitlesOnly, false, false));
    }

    #[test]
    fn classifies_native_teams_and_zoom() {
        assert_eq!(
            classify_window("ms-teams.exe", "Conversation | OWI All hands | Microsoft Teams"),
            Some(MeetingApp::Teams)
        );
        assert_eq!(classify_window("Zoom.exe", "Zoom Meeting"), Some(MeetingApp::Zoom));
        assert_eq!(classify_window("explorer.exe", "Meet - abc | Microsoft Teams"), None);
    }

    #[test]
    fn classifies_browser_meet_and_teams() {
        assert_eq!(
            classify_window("msedge.exe", "(2) Meet - abc-defg-hij - Microsoft Edge"),
            Some(MeetingApp::Meet)
        );
        assert_eq!(
            classify_window("chrome.exe", "General | OWI | Microsoft Teams - Google Chrome"),
            Some(MeetingApp::Teams)
        );
        assert_eq!(classify_window("msedge.exe", "Google Meet - Microsoft Edge"), None);
    }

    #[test]
    fn parses_roster_item_names() {
        assert_eq!(
            parse_roster_item("calling-roster-item-8:live:abc", "Mehdi, Microphone désactivé"),
            Some("Mehdi".into())
        );
        assert_eq!(parse_roster_item("hangup-button", "Leave"), None);
    }
}
