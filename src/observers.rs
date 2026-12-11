use std::sync::mpsc::Sender;
use std::time::Duration;

use crate::meeting::{MeetingApp, MeetingEvent, extract_meeting_title};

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

pub fn spawn_observer(tx: Sender<MeetingEvent>) {
    #[cfg(windows)]
    {
        std::thread::Builder::new()
            .name("meeting-observer".into())
            .spawn(move || windows_impl::run(tx))
            .ok();
    }
    #[cfg(not(windows))]
    {
        let _ = tx;
    }
}

#[cfg(windows)]
mod windows_impl {
    use super::*;
    use std::collections::HashSet;
    use std::sync::mpsc::Sender;
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
    };
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationCondition, IUIAutomationElement,
        TreeScope_Descendants, UIA_AutomationIdPropertyId, UIA_ClassNamePropertyId,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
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

    pub fn run(tx: Sender<MeetingEvent>) {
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
            let mut last_roster: HashSet<String> = HashSet::new();
            let mut elapsed_s = 0.0f64;

            loop {
                std::thread::sleep(Duration::from_millis(2000));
                elapsed_s += 2.0;
                let mut windows: Vec<WindowInfo> = Vec::new();
                let _ = EnumWindows(Some(enum_cb), LPARAM(&mut windows as *mut _ as isize));

                let mut found_call: Option<(MeetingApp, Option<String>, Option<IUIAutomationElement>)> = None;
                for w in &windows {
                    let Some(proc) = process_name(w.pid) else { continue };
                    let Some(app) = classify_window(&proc, &w.title) else { continue };
                    let title = extract_meeting_title(&app, &w.title);
                    if app == MeetingApp::Meet || app == MeetingApp::Zoom {
                        if app == MeetingApp::Meet {
                            found_call = Some((app, title, None));
                            break;
                        }
                    }
                    let Ok(root) = uia.ElementFromHandle(w.hwnd) else { continue };
                    if let Ok(el) = root.FindFirst(TreeScope_Descendants, &hangup_cond) {
                        found_call = Some((app, title, Some(el)));
                        break;
                    }
                }

                match (active_app.clone(), found_call) {
                    (None, Some((app, title, maybe_el))) => {
                        if tx.send(MeetingEvent::Started { app: app.clone(), title, at_s: elapsed_s }).is_err() {
                            return;
                        }
                        if let Some(el) = &maybe_el
                            && let Ok(items) = el.FindAll(TreeScope_Descendants, &roster_cond) {
                            let mut names = HashSet::new();
                            let n = items.Length().unwrap_or(0);
                            for i in 0..n {
                                if let Ok(item) = items.GetElement(i)
                                    && let Ok(id) = item.CurrentAutomationId()
                                    && let Ok(nm) = item.CurrentName()
                                {
                                    if let Some(clean) = parse_roster_item(&id.to_string(), &nm.to_string()) {
                                        names.insert(clean);
                                    }
                                }
                            }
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
                        if let Some(el) = &maybe_el
                            && let Ok(items) = el.FindAll(TreeScope_Descendants, &roster_cond) {
                            let mut names = HashSet::new();
                            let n = items.Length().unwrap_or(0);
                            for i in 0..n {
                                if let Ok(item) = items.GetElement(i)
                                    && let Ok(id) = item.CurrentAutomationId()
                                    && let Ok(nm) = item.CurrentName()
                                {
                                    if let Some(clean) = parse_roster_item(&id.to_string(), &nm.to_string()) {
                                        names.insert(clean);
                                    }
                                }
                            }
                            if !names.is_empty() && names != last_roster {
                                last_roster = names.clone();
                                let mut list: Vec<String> = names.into_iter().collect();
                                list.sort();
                                let _ = tx.send(MeetingEvent::Roster { app: app.clone(), names: list });
                            }
                        }
                    }
                    (Some(app), None) => {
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
