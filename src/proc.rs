

/// Prevents console-subsystem children (cmd, powershell, python) from
/// flashing a console window when spawned from the GUI-subsystem exe.
pub(crate) fn hide_console(cmd: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}


pub fn is_notes_window(title: &str, process_name: &str) -> bool {
    title == "Notes" && process_name.eq_ignore_ascii_case("WettekNotes.exe")
}

static GUI_MUTEX_HANDLE: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

pub fn ensure_single_gui_instance(suffix: Option<&str>) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError};
        use windows_sys::Win32::System::Threading::CreateMutexW;
        let base = match suffix {
            Some(s) if !s.is_empty() => format!("Local\\WettekNotes.GUI.SingleInstance.{s}"),
            _ => "Local\\WettekNotes.GUI.SingleInstance".to_string(),
        };
        let name: Vec<u16> = base
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            let h = CreateMutexW(std::ptr::null(), 1, name.as_ptr());
            if h == 0 {
                return true;
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                CloseHandle(h);
                focus_existing_gui();
                return false;
            }
            GUI_MUTEX_HANDLE.store(h as isize, std::sync::atomic::Ordering::Relaxed);
        }
        true
    }
    #[cfg(not(windows))]
    {
        true
    }
}

#[cfg(windows)]
fn focus_existing_gui() {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, FindWindowW, GetWindowThreadProcessId, SetForegroundWindow, ShowWindow,
        SW_RESTORE, SW_SHOW,
    };
    let title: Vec<u16> = "Notes".encode_utf16().chain(std::iter::once(0)).collect();
    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: lparam is the &Vec<u16> pointer passed to EnumWindows below; HWNDs are validated by IsWindow/ShowWindow.
        unsafe {
        let expected = &*(lparam as *const Vec<u16>);
        let mut buf = [0u16; 64];
        let n = windows_sys::Win32::UI::WindowsAndMessaging::GetWindowTextW(hwnd, buf.as_mut_ptr(), 64);
        if n > 0 && &buf[..n as usize] == &expected[..expected.len() - 1] {
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if let Some(proc) = process_exe_name(pid)
                && is_notes_window("Notes", &proc)
            {
                if windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd) == 0 {
                    ShowWindow(hwnd, SW_SHOW);
                } else {
                    ShowWindow(hwnd, SW_RESTORE);
                }
                SetForegroundWindow(hwnd);
                return 0;
            }
        }
        1
        }
    }
    unsafe {
        if FindWindowW(std::ptr::null(), title.as_ptr()) == 0 {
            return;
        }
        EnumWindows(Some(cb), &title as *const Vec<u16> as isize);
    }
}

#[cfg(windows)]
fn process_exe_name(pid: u32) -> Option<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == 0 || snap == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut pe: PROCESSENTRY32W = std::mem::zeroed();
        pe.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut found = None;
        if Process32FirstW(snap, &mut pe) != 0 {
            loop {
                if pe.th32ProcessID == pid {
                    let len = pe.szExeFile.iter().position(|&c| c == 0).unwrap_or(pe.szExeFile.len());
                    found = Some(String::from_utf16_lossy(&pe.szExeFile[..len]));
                    break;
                }
                if Process32NextW(snap, &mut pe) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_window_matcher_requires_title_and_image() {
        assert!(is_notes_window("Notes", "WettekNotes.exe"));
        assert!(is_notes_window("Notes", "wetteknotes.EXE"));
        assert!(!is_notes_window("Notes", "explorer.exe"));
        assert!(!is_notes_window("Notes - Settings", "WettekNotes.exe"));
    }

    #[test]
    fn no_telemetry_env_sets_all_opt_outs() {
        let mut cmd = std::process::Command::new("python");
        harden_no_telemetry(&mut cmd);
        let envs: std::collections::HashMap<_, _> = cmd
            .get_envs()
            .filter_map(|(k, v)| v.map(|val| (k.to_string_lossy().into_owned(), val.to_string_lossy().into_owned())))
            .collect();
        assert_eq!(envs.get("HF_HUB_DISABLE_TELEMETRY").map(String::as_str), Some("1"));
        assert_eq!(envs.get("DO_NOT_TRACK").map(String::as_str), Some("1"));
        assert_eq!(envs.get("ANONYMIZED_TELEMETRY").map(String::as_str), Some("False"));
        assert_eq!(envs.get("CACTUS_TELEMETRY").map(String::as_str), Some("0"));
        assert_eq!(envs.get("NEEDLE_TELEMETRY").map(String::as_str), Some("0"));
        assert_eq!(envs.get("TRANSFORMERS_OFFLINE").map(String::as_str), Some("1"));
        assert_eq!(envs.get("PIP_DISABLE_PIP_VERSION_CHECK").map(String::as_str), Some("1"));
    }
}

#[cfg(windows)]
pub fn set_suspended(pid: u32, suspend: bool) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
    use windows_sys::Win32::System::Threading::*;
    // SAFETY: handles checked against 0/INVALID_HANDLE_VALUE before use; snapshot and thread handles always closed.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snap == 0 || snap == INVALID_HANDLE_VALUE {
            return false;
        }
        let mut te: THREADENTRY32 = std::mem::zeroed();
        te.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
        let mut ok = Thread32First(snap, &mut te);
        let mut any = false;
        while ok != 0 {
            if te.th32OwnerProcessID == pid {
                let h = OpenThread(THREAD_SUSPEND_RESUME, 0, te.th32ThreadID);
                if h != 0 {
                    if suspend {
                        SuspendThread(h);
                    } else {
                        ResumeThread(h);
                    }
                    CloseHandle(h);
                    any = true;
                }
            }
            ok = Thread32Next(snap, &mut te);
        }
        CloseHandle(snap);
        any
    }
}

#[cfg(not(windows))]
pub fn set_suspended(_pid: u32, _suspend: bool) -> bool {
    false
}

pub(crate) fn terminate_tree(pid: u32) {
    #[cfg(windows)]
    {
        let _ = set_suspended(pid, false);
        let mut cmd = std::process::Command::new("taskkill");
        cmd.args(["/PID", &pid.to_string(), "/T", "/F"]);
        let _ = hide_console(&mut cmd)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
    }
}

pub fn harden_no_telemetry(cmd: &mut std::process::Command) -> &mut std::process::Command {
    cmd.env("HF_HUB_DISABLE_TELEMETRY", "1")
        .env("DO_NOT_TRACK", "1")
        .env("ANONYMIZED_TELEMETRY", "False")
        .env("CACTUS_TELEMETRY", "0")
        .env("NEEDLE_TELEMETRY", "0")
        .env("TRANSFORMERS_OFFLINE", "1")
        .env("PIP_DISABLE_PIP_VERSION_CHECK", "1")
}

