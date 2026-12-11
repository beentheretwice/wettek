use std::path::Path;

use crate::error::{Error, Result};

pub const RUN_VALUE_NAME: &str = "WettekNotes";
pub const AUTOSTART_ARG: &str = "--autostart";
const RUN_KEY_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

pub fn run_command(exe: &Path) -> Result<String> {
    let text = exe.to_string_lossy();
    if text.contains('"') {
        return Err(Error::Device(
            "launch-at-startup path contains a quote character".into(),
        ));
    }
    Ok(format!("\"{text}\" {AUTOSTART_ARG}"))
}

pub fn command_matches_exe(raw: &str, exe: &Path) -> bool {
    let Ok(expected) = run_command(exe) else {
        return false;
    };
    raw.trim().eq_ignore_ascii_case(&expected)
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, GetLastError};
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
        RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
        RegSetValueExW,
    };

    fn wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    pub fn read_raw() -> Option<String> {
        unsafe {
            let path = wide(RUN_KEY_PATH);
            let name = wide(RUN_VALUE_NAME);
            let mut key: HKEY = 0;
            if RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_QUERY_VALUE, &mut key)
                != ERROR_SUCCESS
            {
                return None;
            }
            let mut kind = 0u32;
            let mut bytes = [0u8; 2048];
            let mut len = bytes.len() as u32;
            let rc = RegQueryValueExW(
                key,
                name.as_ptr(),
                std::ptr::null(),
                &mut kind,
                bytes.as_mut_ptr(),
                &mut len,
            );
            RegCloseKey(key);
            if rc != ERROR_SUCCESS || kind != REG_SZ || len < 2 {
                return None;
            }
            let u16s: Vec<u16> = bytes[..(len as usize - 2)]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            Some(String::from_utf16_lossy(&u16s))
        }
    }

    pub fn is_enabled() -> bool {
        let Ok(exe) = std::env::current_exe() else {
            return false;
        };
        read_raw()
            .map(|raw| command_matches_exe(&raw, &exe))
            .unwrap_or(false)
    }

    pub fn set_enabled(enabled: bool) -> Result<()> {
        if !enabled {
            return remove();
        }
        let exe = std::env::current_exe()?;
        let cmd = run_command(&exe)?;
        let mut wide_cmd: Vec<u16> = std::ffi::OsStr::new(&cmd)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let path = wide(RUN_KEY_PATH);
        let name = wide(RUN_VALUE_NAME);
        unsafe {
            let mut key: HKEY = 0;
            let mut disp = 0u32;
            let rc = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                path.as_ptr(),
                0,
                std::ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                std::ptr::null(),
                &mut key,
                &mut disp,
            );
            if rc != ERROR_SUCCESS {
                return Err(Error::Device(format!(
                    "cannot open per-user startup key (code {rc})"
                )));
            }
            let bytes = std::slice::from_raw_parts_mut(
                wide_cmd.as_mut_ptr() as *mut u8,
                wide_cmd.len() * 2,
            );
            let rc = RegSetValueExW(
                key,
                name.as_ptr(),
                0,
                REG_SZ,
                bytes.as_ptr(),
                bytes.len() as u32,
            );
            RegCloseKey(key);
            if rc != ERROR_SUCCESS {
                return Err(Error::Device(format!(
                    "cannot write per-user startup entry (code {rc})"
                )));
            }
        }
        Ok(())
    }

    fn remove() -> Result<()> {
        let path = wide(RUN_KEY_PATH);
        let name = wide(RUN_VALUE_NAME);
        unsafe {
            let mut key: HKEY = 0;
            let rc = RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_SET_VALUE, &mut key);
            if rc == ERROR_FILE_NOT_FOUND {
                return Ok(());
            }
            if rc != ERROR_SUCCESS {
                return Err(Error::Device(format!(
                    "cannot open per-user startup key (code {rc})"
                )));
            }
            let rc = RegDeleteValueW(key, name.as_ptr());
            RegCloseKey(key);
            if rc != ERROR_SUCCESS && rc != ERROR_FILE_NOT_FOUND {
                let _ = GetLastError();
                return Err(Error::Device(format!(
                    "cannot remove per-user startup entry (code {rc})"
                )));
            }
        }
        Ok(())
    }
}

pub fn is_enabled() -> bool {
    #[cfg(windows)]
    {
        imp::is_enabled()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub fn set_enabled(enabled: bool) -> Result<()> {
    #[cfg(windows)]
    {
        return imp::set_enabled(enabled);
    }
    #[cfg(not(windows))]
    {
        let _ = enabled;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn builds_quoted_command_with_autostart_flag() {
        let exe = PathBuf::from(r"C:\Users\Me\Programs\WettekNotes\WettekNotes.exe");
        let cmd = run_command(&exe).unwrap();
        assert_eq!(
            cmd,
            r#""C:\Users\Me\Programs\WettekNotes\WettekNotes.exe" --autostart"#
        );
        assert!(command_matches_exe(&cmd, &exe));
        assert!(command_matches_exe(&cmd.to_uppercase(), &exe));
        assert!(!command_matches_exe(
            r#""C:\Users\Me\Programs\WettekNotes\WettekNotes.exe""#,
            &exe
        ));
    }

    #[test]
    fn rejects_quote_in_path() {
        let bad = PathBuf::from(r#"C:\bad" --evil"#.to_string());
        assert!(run_command(&bad).is_err());
        assert!(!command_matches_exe("anything", &bad));
    }

    #[test]
    fn stale_path_is_not_treated_as_enabled() {
        let exe = PathBuf::from(r"C:\New\WettekNotes.exe");
        assert!(!command_matches_exe(
            r#""C:\Old\WettekNotes.exe" --autostart"#,
            &exe
        ));
    }
}
