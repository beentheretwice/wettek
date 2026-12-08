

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
