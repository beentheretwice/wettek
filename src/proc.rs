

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


/// Single-instance enforcement: terminate other processes with the same
/// image name (GUI launches only; CLI invocations never call this).
#[cfg(windows)]
pub fn kill_other_instances(image_name: &str) {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
    use windows_sys::Win32::System::Threading::*;
    let own = std::process::id();
    // SAFETY: handles checked before use and always closed; PROCESSENTRY32W zeroed with dwSize set per API.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == 0 || snap == INVALID_HANDLE_VALUE {
            return;
        }
        let mut pe: PROCESSENTRY32W = std::mem::zeroed();
        pe.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut pe) != 0 {
            loop {
                let len = pe.szExeFile.iter().position(|c| *c == 0).unwrap_or(pe.szExeFile.len());
                let name = String::from_utf16_lossy(&pe.szExeFile[..len]);
                if name.eq_ignore_ascii_case(image_name) && pe.th32ProcessID != own {
                    let h = OpenProcess(PROCESS_TERMINATE, 0, pe.th32ProcessID);
                    if h != 0 && h != INVALID_HANDLE_VALUE {
                        TerminateProcess(h, 0);
                        CloseHandle(h);
                    }
                }
                if Process32NextW(snap, &mut pe) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
}

#[cfg(not(windows))]
pub fn kill_other_instances(_image_name: &str) {}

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
