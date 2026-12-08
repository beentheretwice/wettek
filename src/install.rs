//! Self install/uninstall: per-user layout under %LOCALAPPDATA%\Programs\wettek
//! plus a Start Menu shortcut. Pure planning functions decide the steps from
//! detected state; the shell executes them (fs, mklink, PowerShell shortcut).

use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub install_dir: PathBuf,
    pub install_exe: PathBuf,
    pub shortcut: PathBuf,
    pub appdata_root: PathBuf,
}

pub fn layout(local_appdata: &Path, appdata: &Path, start_menu: &Path) -> Layout {
    let install_dir = local_appdata.join("Programs").join("Notes");
    Layout {
        install_exe: install_dir.join("notes.exe"),
        shortcut: start_menu.join("Programs").join("Notes.lnk"),
        appdata_root: appdata.join("wettek"),
        install_dir,
    }
}

pub fn layout_from_env() -> Option<Layout> {
    let local = std::env::var("LOCALAPPDATA").ok()?;
    let appdata = std::env::var("APPDATA").ok()?;
    Some(layout(Path::new(&local), Path::new(&appdata), Path::new(&appdata).join("Microsoft").join("Windows").join("Start Menu").as_path()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    NotInstalled,
    Installed { running_from_install: bool },
}

pub fn entry_key(status: Status) -> crate::i18n::T {
    match status {
        Status::NotInstalled => crate::i18n::T::InstallEntry,
        Status::Installed { .. } => crate::i18n::T::UninstallEntry,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    CopyExe { from: PathBuf, to: PathBuf },
    Junction { link: PathBuf, target: PathBuf },
    HardLink { link: PathBuf, target: PathBuf },
    Shortcut { lnk: PathBuf, target: PathBuf, workdir: PathBuf },
    RemovePath { path: PathBuf },
    SelfDelete { dir: PathBuf },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detected {
    pub current_exe: PathBuf,
    pub tools_dir: Option<PathBuf>,
    pub vocab: Option<PathBuf>,
    pub vocab_local: Option<PathBuf>,
    pub repo_recordings: Option<PathBuf>,
    pub appdata_recordings_exists: bool,
}

pub fn plan_install(l: &Layout, d: &Detected) -> Vec<Step> {
    let mut steps = vec![Step::CopyExe { from: d.current_exe.clone(), to: l.install_exe.clone() }];
    if let Some(parent) = l.install_dir.parent() {
        let legacy_dir = parent.join("wettek");
        if legacy_dir.is_dir() && legacy_dir != l.install_dir {
            steps.push(Step::RemovePath { path: legacy_dir });
        }
        let legacy_lnk = l
            .shortcut
            .parent()
            .map(|p| p.join("wettek.lnk"))
            .filter(|p| p.is_file());
        if let Some(lnk) = legacy_lnk {
            steps.push(Step::RemovePath { path: lnk });
        }
    }
    if let Some(tools) = &d.tools_dir {
        steps.push(Step::Junction { link: l.install_dir.join("tools"), target: tools.clone() });
    }
    for vocab in [&d.vocab, &d.vocab_local].into_iter().flatten() {
        if let Some(name) = vocab.file_name() {
            steps.push(Step::HardLink { link: l.install_dir.join(name), target: vocab.clone() });
        }
    }
    if !d.appdata_recordings_exists {
        if let Some(repo) = &d.repo_recordings {
            steps.push(Step::Junction {
                link: l.appdata_root.join("recordings"),
                target: repo.clone(),
            });
        }
    }
    steps.push(Step::Shortcut {
        lnk: l.shortcut.clone(),
        target: l.install_exe.clone(),
        workdir: l.install_dir.clone(),
    });
    steps
}

pub fn plan_uninstall(l: &Layout, running_from_install: bool) -> Vec<Step> {
    let mut steps = vec![
        Step::RemovePath { path: l.shortcut.clone() },
        Step::RemovePath { path: l.install_dir.join("tools") },
        Step::RemovePath { path: l.install_dir.join("vocab.txt") },
        Step::RemovePath { path: l.install_dir.join("vocab.local.txt") },
    ];
    if running_from_install {
        steps.push(Step::SelfDelete { dir: l.install_dir.clone() });
    } else {
        steps.push(Step::RemovePath { path: l.install_exe.clone() });
        steps.push(Step::RemovePath { path: l.install_dir.clone() });
    }
    steps
}

pub fn detect(l: &Layout) -> Detected {
    let current_exe = std::env::current_exe().unwrap_or_default();
    let tools_dir = crate::transcribe::find_worker_script()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()));
    let vocab = crate::transcribe::find_vocab();
    let vocab_local = vocab.as_ref().and_then(|v| {
        let stem = v.file_stem()?.to_str()?;
        let ext = v.extension()?.to_str()?;
        let local = v.with_file_name(format!("{stem}.local.{ext}"));
        local.is_file().then_some(local)
    });
    let repo_recordings = tools_dir
        .as_ref()
        .and_then(|t| t.parent().map(|p| p.join("recordings")).filter(|p| p.is_dir()));
    let appdata_recordings_exists = l.appdata_root.join("recordings").exists();
    Detected { current_exe, tools_dir, vocab, vocab_local, repo_recordings, appdata_recordings_exists }
}

pub fn status(l: &Layout, d: &Detected) -> Status {
    if !l.install_exe.is_file() {
        return Status::NotInstalled;
    }
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    Status::Installed {
        running_from_install: canon(&d.current_exe) == canon(&l.install_exe),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutcomeKind {
    Installed,
    Uninstalled,
}

pub struct Outcome {
    pub kind: OutcomeKind,
    pub quit: bool,
}

pub fn run(steps: Vec<Step>) -> Result<Outcome> {
    let mut quit = false;
    for step in &steps {
        exec_step(step, &mut quit)?;
    }
    let kind = match steps.first() {
        Some(Step::CopyExe { .. }) => OutcomeKind::Installed,
        _ => OutcomeKind::Uninstalled,
    };
    Ok(Outcome { kind, quit })
}

#[cfg(windows)]
fn exec_step(step: &Step, quit: &mut bool) -> Result<()> {
    match step {
        Step::CopyExe { from, to } => {
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let same = std::fs::canonicalize(from).ok() == std::fs::canonicalize(to).ok();
            if !same {
                std::fs::copy(from, to)?;
            }
        }
        Step::Junction { link, target } => {
            if !link.exists() {
                if let Some(parent) = link.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let mut cmd = std::process::Command::new("powershell");
                let out = crate::proc::hide_console(&mut cmd)
                    .args([
                        "-NoProfile",
                        "-Command",
                        "New-Item -ItemType Junction -Path $env:WT_LINK -Target $env:WT_TARGET | Out-Null",
                    ])
                    .env("WT_LINK", link)
                    .env("WT_TARGET", target)
                    .output()?;
                if !out.status.success() {
                    return Err(Error::Device(format!(
                        "junction failed: {}",
                        String::from_utf8_lossy(&out.stderr)
                    )));
                }
            }
        }
        Step::HardLink { link, target } => {
            if !link.exists() {
                std::fs::hard_link(target, link)?;
            }
        }
        Step::Shortcut { lnk, target, workdir } => {
            if let Some(parent) = lnk.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let script = "$s=(New-Object -ComObject WScript.Shell).CreateShortcut($env:WT_LNK);$s.TargetPath=$env:WT_TARGET;$s.WorkingDirectory=$env:WT_WORKDIR;$s.Description='Notes meeting recorder';$s.Save()";
            let mut cmd = std::process::Command::new("powershell");
            let out = crate::proc::hide_console(&mut cmd)
                .args(["-NoProfile", "-Command", script])
                .env("WT_LNK", lnk)
                .env("WT_TARGET", target)
                .env("WT_WORKDIR", workdir)
                .output()?;
            if !out.status.success() {
                return Err(Error::Device(format!(
                    "shortcut creation failed: {}",
                    String::from_utf8_lossy(&out.stderr)
                )));
            }
        }
        Step::RemovePath { path } => {
            if path.is_dir() {
                std::fs::remove_dir_all(path)?;
            } else if path.exists() {
                std::fs::remove_file(path)?;
            }
        }
        Step::SelfDelete { dir } => {
            let mut cmd = std::process::Command::new("powershell");
            crate::proc::hide_console(&mut cmd)
                .args([
                    "-NoProfile",
                    "-Command",
                    "Start-Sleep -Seconds 2; Remove-Item -Recurse -Force $env:WT_DIR",
                ])
                .env("WT_DIR", dir)
                .spawn()?;
            *quit = true;
        }
    }
    Ok(())
}

#[cfg(not(windows))]
fn exec_step(_step: &Step, _quit: &mut bool) -> Result<()> {
    Err(Error::Device("install is Windows-only".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_layout() -> Layout {
        layout(
            Path::new("C:/Users/u/AppData/Local"),
            Path::new("C:/Users/u/AppData/Roaming"),
            Path::new("C:/Users/u/AppData/Roaming/Microsoft/Windows/Start Menu"),
        )
    }

    #[test]
    fn layout_paths() {
        let l = test_layout();
        assert!(l.install_exe.ends_with("Programs/Notes/notes.exe"));
        assert!(l.shortcut.ends_with("Start Menu/Programs/Notes.lnk"));
        assert!(l.appdata_root.ends_with("Roaming/wettek"));
    }

    #[test]
    fn entry_key_flips_with_status() {
        assert_eq!(entry_key(Status::NotInstalled), crate::i18n::T::InstallEntry);
        assert_eq!(
            entry_key(Status::Installed { running_from_install: true }),
            crate::i18n::T::UninstallEntry
        );
        assert_eq!(
            entry_key(Status::Installed { running_from_install: false }),
            crate::i18n::T::UninstallEntry
        );
    }

    #[test]
    fn install_plan_full() {
        let l = test_layout();
        let d = Detected {
            current_exe: PathBuf::from("C:/repo/target/release/wettek.exe"),
            tools_dir: Some(PathBuf::from("C:/repo/tools")),
            vocab: Some(PathBuf::from("C:/repo/vocab.txt")),
            vocab_local: Some(PathBuf::from("C:/repo/vocab.local.txt")),
            repo_recordings: Some(PathBuf::from("C:/repo/recordings")),
            appdata_recordings_exists: false,
        };
        let steps = plan_install(&l, &d);
        assert!(matches!(steps.first(), Some(Step::CopyExe { .. })));
        assert!(steps.iter().any(|s| matches!(s, Step::Junction { link, .. } if link.ends_with("Notes/tools"))));
        assert!(steps.iter().any(|s| matches!(s, Step::HardLink { .. })));
        assert!(matches!(steps.last(), Some(Step::Shortcut { .. })));
        assert!(!steps.iter().any(|s| matches!(s, Step::SelfDelete { .. })));
    }

    #[test]
    fn install_plan_minimal_no_repo() {
        let l = test_layout();
        let d = Detected {
            current_exe: PathBuf::from("C:/dl/wettek.exe"),
            tools_dir: None,
            vocab: None,
            vocab_local: None,
            repo_recordings: None,
            appdata_recordings_exists: true,
        };
        let steps = plan_install(&l, &d);
        assert_eq!(steps.len(), 2);
        assert!(matches!(steps[0], Step::CopyExe { .. }));
        assert!(matches!(steps[1], Step::Shortcut { .. }));
    }

    #[test]
    fn uninstall_plan_running_elsewhere_removes_exe() {
        let l = test_layout();
        let steps = plan_uninstall(&l, false);
        assert!(steps.iter().any(|s| matches!(s, Step::RemovePath { path } if path.ends_with("notes.exe"))));
        assert!(!steps.iter().any(|s| matches!(s, Step::SelfDelete { .. })));
    }

    #[test]
    fn uninstall_plan_running_from_install_self_deletes() {
        let l = test_layout();
        let steps = plan_uninstall(&l, true);
        assert!(matches!(steps.last(), Some(Step::SelfDelete { .. })));
        assert!(!steps.iter().any(|s| matches!(s, Step::RemovePath { path } if path.ends_with("notes.exe"))));
    }
}
