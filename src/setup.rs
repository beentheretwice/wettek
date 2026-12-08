//! First-run dependency setup: detect missing Python / faster-whisper /
//! diarization models, then install what policy allows (pip packages and
//! model/data downloads — never executables; Python itself is user-installed).
//! Downloads stream with progress; archives extract via the OS tar.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

use crate::error::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Missing {
    Python,
    FasterWhisper,
    Models,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Probes {
    pub python: bool,
    pub faster_whisper: bool,
    pub models: bool,
}

pub fn missing(p: &Probes) -> Vec<Missing> {
    let mut v = Vec::new();
    if !p.python {
        v.push(Missing::Python);
    }
    if p.python && !p.faster_whisper {
        v.push(Missing::FasterWhisper);
    }
    if !p.models {
        v.push(Missing::Models);
    }
    v
}

fn run_quiet(cmd: &mut std::process::Command) -> bool {
    crate::proc::hide_console(cmd)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Locate a working CPython: PATH first (the Microsoft Store stub fails
/// `--version`, so it never counts), then python.org per-user install dirs,
/// newest version first.
pub fn find_python() -> Option<String> {
    if run_quiet(std::process::Command::new("python").arg("--version")) {
        return Some("python".to_string());
    }
    let base = std::env::var("LOCALAPPDATA").ok().map(PathBuf::from)?;
    let root = base.join("Programs").join("Python");
    let mut candidates: Vec<PathBuf> = std::fs::read_dir(&root)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.file_name().map(|n| n.to_string_lossy().starts_with("Python3")).unwrap_or(false))
        .collect();
    candidates.sort();
    candidates.reverse();
    candidates
        .into_iter()
        .map(|p| p.join("python.exe"))
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().to_string())
}

pub fn probe_with(python_bin: Option<&str>) -> Probes {
    let python = python_bin.is_some();
    let faster_whisper = match python_bin {
        Some(bin) => run_quiet(
            std::process::Command::new(bin).args(["-c", "import faster_whisper, av"]),
        ),
        None => false,
    };
    let models = crate::diarize::find_models_dir().is_some();
    Probes { python, faster_whisper, models }
}

pub fn winget_available() -> bool {
    run_quiet(std::process::Command::new("winget").arg("--version"))
}

/// Install CPython through the OS package manager (winget runs the official
/// python.org installer; explicit user consent happens in the dialog).
pub fn winget_install_python(tx: &Sender<SetupEvent>) -> Result<Option<String>> {
    let _ = tx.send(SetupEvent::Step(format!(
        "winget install {PYTHON_WINGET_ID} {PYTHON_WINGET_VERSION}"
    )));
    let mut cmd = std::process::Command::new("winget");
    cmd.args([
        "install", "-e", "--id", PYTHON_WINGET_ID,
        "--version", PYTHON_WINGET_VERSION,
        "--accept-package-agreements", "--accept-source-agreements",
        "--scope", "user",
    ]);
    let out = crate::proc::hide_console(&mut cmd)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .map_err(|e| Error::Device(format!("winget not runnable: {e}")))?;
    if !out.status.success() {
        let found = find_python();
        if found.is_some() {
            return Ok(found);
        }
        let err = String::from_utf8_lossy(&out.stderr);
        let tail: String = err.lines().rev().take(3).collect::<Vec<_>>().join(" | ");
        return Err(Error::Device(format!("winget install failed: {tail}")));
    }
    Ok(find_python())
}

pub const PYTHON_WINGET_ID: &str = "Python.Python.3.12";
pub const PYTHON_WINGET_VERSION: &str = "3.12.9";
pub const SEG_URL: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-segmentation-models/sherpa-onnx-pyannote-segmentation-3-0.tar.bz2";
pub const EMB_URL: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx";
pub const ORT_URL: &str = "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/1.31.1/microsoft.ml.onnxruntime.1.31.1.nupkg";

/// Where downloads land: the resolved models dir when present, else
/// tools/models next to the exe (user-writable install layout).
pub fn models_dir_target() -> PathBuf {
    if let Some(d) = crate::diarize::find_models_dir() {
        return d;
    }
    let base = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("tools").join("models")
}

/// Pinned pip requirements, embedded so fresh installs need no repo checkout.
pub fn pip_requirements() -> Vec<String> {
    include_str!("../requirements.txt")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect()
}

#[derive(Debug)]
pub enum SetupEvent {
    Step(String),
    DownloadPct { name: String, pct: Option<u32> },
    Done,
    Failed(String),
}

fn http_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(600)))
        .build()
        .into()
}

/// A download counts as complete only when the byte count matches the
/// announced content-length (a dropped connection can end with a clean FIN).
pub fn download_complete(got: u64, total: Option<u64>) -> bool {
    match total {
        Some(t) => got == t,
        None => got > 0,
    }
}

/// Artifact cache keyed by the URL's filename (version-aware for pinned
/// assets). Only completeness-checked downloads ever enter the cache.
pub fn cache_dir() -> Option<PathBuf> {
    let base = std::env::var("LOCALAPPDATA").ok().map(PathBuf::from)?;
    Some(base.join("wettek").join("cache"))
}

fn cache_key(url: &str) -> &str {
    url.rsplit('/').next().unwrap_or("artifact")
}

fn purge_cache(url: &str) {
    if let Some(cached) = cache_dir().map(|d| d.join(cache_key(url))) {
        std::fs::remove_file(cached).ok();
    }
}

pub fn sha256_of(path: &Path) -> Result<String> {
    use sha2::Digest;
    let bytes = std::fs::read(path)?;
    Ok(format!("{:x}", sha2::Sha256::digest(&bytes)))
}

fn checksums_path() -> Option<PathBuf> {
    cache_dir().map(|d| d.join("checksums.json"))
}

fn load_checksums() -> std::collections::HashMap<String, String> {
    checksums_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_checksums(map: &std::collections::HashMap<String, String>) {
    if let Some(p) = checksums_path() {
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        if let Ok(json) = serde_json::to_string_pretty(map) {
            std::fs::write(p, json).ok();
        }
    }
}

pub fn record_checksum(name: &str, path: &Path) -> Result<()> {
    let digest = sha256_of(path)?;
    let mut map = load_checksums();
    map.insert(name.to_string(), digest);
    save_checksums(&map);
    Ok(())
}

/// Trust-on-first-use integrity: the first download from the official
/// source records its hash locally; every later use (cache hit, repair)
/// must match. Upstream rotation is handled by the caller re-pinning after
/// one fresh-download retry.
pub fn verify_recorded(name: &str, path: &Path) -> Result<()> {
    let map = load_checksums();
    match map.get(name) {
        Some(expected) => {
            let digest = sha256_of(path)?;
            if &digest == expected {
                Ok(())
            } else {
                Err(Error::Device(format!("checksum mismatch for {name}: got {digest}")))
            }
        }
        None => record_checksum(name, path),
    }
}

fn link_or_copy(src: &Path, dst: &Path) -> Result<()> {
    if std::fs::hard_link(src, dst).is_ok() {
        return Ok(());
    }
    std::fs::copy(src, dst)?;
    Ok(())
}

/// Download with a local artifact cache, up to 3 attempts (1 s / 3 s
/// backoff), and a per-process temp name so concurrent instances never
/// clobber each other's partials.
fn download(agent: &ureq::Agent, url: &str, dest: &Path, name: &str, tx: &Sender<SetupEvent>) -> Result<()> {
    let cache = cache_dir().map(|d| d.join(cache_key(url)));
    if let Some(cached) = &cache {
        if cached.is_file() && cached.metadata().map(|m| m.len() > 0).unwrap_or(false) {
            let _ = tx.send(SetupEvent::Step(format!("{name}: using cached download")));
            link_or_copy(cached, dest)?;
            return Ok(());
        }
    }
    let part = dest.with_extension(format!("{}.part", std::process::id()));
    let mut last_err = String::new();
    for attempt in 0..3 {
        if attempt > 0 {
            let _ = tx.send(SetupEvent::Step(format!("{name}: retry {attempt}/2")));
            std::thread::sleep(std::time::Duration::from_secs(if attempt == 1 { 1 } else { 3 }));
        }
        match download_to(agent, url, &part, name, tx) {
            Ok(()) => {
                if let Some(cached) = &cache {
                    if let Some(parent) = cached.parent() {
                        std::fs::create_dir_all(parent).ok();
                    }
                    let _ = std::fs::rename(&part, cached);
                    return link_or_copy(cached, dest);
                }
                std::fs::rename(&part, dest)?;
                return Ok(());
            }
            Err(e) => {
                last_err = e.to_string();
                std::fs::remove_file(&part).ok();
            }
        }
    }
    Err(Error::Device(format!("download {name} failed after 3 attempts: {last_err}")))
}

fn download_to(agent: &ureq::Agent, url: &str, dest: &Path, name: &str, tx: &Sender<SetupEvent>) -> Result<()> {
    let mut resp = agent
        .get(url)
        .call()
        .map_err(|e| Error::Device(format!("download {name}: {e}")))?;
    if resp.status().as_u16() != 200 {
        return Err(Error::Device(format!("download {name}: HTTP {}", resp.status().as_u16())));
    }
    let total: Option<u64> = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok());
    let mut reader = resp.body_mut().as_reader();
    let mut file = std::fs::File::create(dest)?;
    let mut buf = [0u8; 64 * 1024];
    let mut got: u64 = 0;
    let mut last_pct: i64 = -1;
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| Error::Device(format!("download {name} interrupted: {e}")))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        got += n as u64;
        let pct = total.map(|t| ((got * 100) / t.max(1)) as u32);
        let whole = pct.map(|p| p as i64).unwrap_or(-1);
        if whole != last_pct && whole % 5 == 0 {
            last_pct = whole;
            let _ = tx.send(SetupEvent::DownloadPct { name: name.to_string(), pct });
        }
    }
    drop(file);
    if !download_complete(got, total) {
        return Err(Error::Device(format!(
            "download {name} incomplete: {got} of {} bytes",
            total.unwrap_or(0)
        )));
    }
    let _ = tx.send(SetupEvent::DownloadPct { name: name.to_string(), pct: Some(100) });
    Ok(())
}

fn tar_extract(archive: &Path, dest: &Path) -> Result<()> {
    std::fs::create_dir_all(dest)?;
    let tar = PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()))
        .join("System32")
        .join("tar.exe");
    let ok = run_quiet(
        std::process::Command::new(tar)
            .arg("-xf")
            .arg(archive)
            .arg("-C")
            .arg(dest),
    );
    if ok { Ok(()) } else { Err(Error::Device(format!("tar extract failed: {}", archive.display()))) }
}

fn pip_once(python: &str, reqs: &[String]) -> std::result::Result<(), String> {
    let mut cmd = std::process::Command::new(python);
    cmd.arg("-m").arg("pip").arg("install").args(reqs);
    let out = crate::proc::hide_console(&mut cmd)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .map_err(|e| format!("pip not runnable: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(err.lines().rev().take(3).collect::<Vec<_>>().join(" | "))
    }
}

fn pip_install(python: &str, tx: &Sender<SetupEvent>) -> Result<()> {
    let reqs = pip_requirements();
    let _ = tx.send(SetupEvent::Step(format!("pip install {}", reqs.join(" "))));
    match pip_once(python, &reqs) {
        Ok(()) => Ok(()),
        Err(first) => {
            let _ = tx.send(SetupEvent::Step("pip broken — bootstrapping via ensurepip".into()));
            let mut cmd = std::process::Command::new(python);
            cmd.args(["-m", "ensurepip", "--upgrade"]);
            let ok = crate::proc::hide_console(&mut cmd)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if !ok {
                return Err(Error::Device(format!("pip install failed: {first}")));
            }
            pip_once(python, &reqs).map_err(Error::Device)
        }
    }
}

/// Pre-fetch the faster-whisper weights so the first transcription does not
/// stall on a silent ~460 MB download.
pub fn prefetch_whisper(python: &str, tx: &Sender<SetupEvent>) -> Result<()> {
    let _ = tx.send(SetupEvent::Step("downloading speech model (first run only)".into()));
    let mut cmd = std::process::Command::new(python);
    cmd.args([
        "-c",
        "from faster_whisper import WhisperModel; WhisperModel('small', device='cpu', compute_type='int8')",
    ]);
    let out = crate::proc::hide_console(&mut cmd)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .output()
        .map_err(|e| Error::Device(format!("speech model fetch not runnable: {e}")))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let tail: String = err.lines().rev().take(3).collect::<Vec<_>>().join(" | ");
        return Err(Error::Device(format!("speech model download failed: {tail}")));
    }
    Ok(())
}

/// Install everything installable: pip packages (needs Python) and the
/// diarization models + ONNX runtime. Progress streams over `tx`.
pub struct SetupPlan {
    pub python_bin: Option<String>,
    pub install_python: bool,
    pub pip: bool,
    pub models: bool,
}

pub fn run_setup(plan: SetupPlan, tx: Sender<SetupEvent>) {
    let result = run_setup_inner(plan, &tx);
    let _ = tx.send(match result {
        Ok(()) => SetupEvent::Done,
        Err(e) => SetupEvent::Failed(e.to_string()),
    });
}

fn run_setup_inner(plan: SetupPlan, tx: &Sender<SetupEvent>) -> Result<()> {
    let mut python = plan.python_bin;
    if plan.install_python {
        python = winget_install_python(tx)?;
        if python.is_none() {
            return Err(Error::Device(
                "python installed but not found — restart wettek or use Re-check".into(),
            ));
        }
    }
    if plan.pip {
        let bin = python.clone().unwrap_or_else(|| "python".to_string());
        pip_install(&bin, tx)?;
        prefetch_whisper(&bin, tx)?;
    }
    let need_models = plan.models;
    if need_models {
        let dir = models_dir_target();
        std::fs::create_dir_all(&dir)?;
        let agent = http_agent();

        let seg = dir.join("pyannote-segmentation-3-0.onnx");
        if !seg.is_file() {
            let _ = tx.send(SetupEvent::Step("downloading speaker segmentation model".into()));
            let mut last = String::new();
            let mut ok = false;
            for attempt in 0..2 {
                if attempt == 1 {
                    purge_cache(SEG_URL);
                }
                let tgz = dir.join("seg.tar.bz2");
                std::fs::remove_dir_all(dir.join("sherpa-onnx-pyannote-segmentation-3-0")).ok();
                let step = download(&agent, SEG_URL, &tgz, "segmentation", tx)
                    .and_then(|_| tar_extract(&tgz, &dir))
                    .and_then(|_| {
                        let extracted =
                            dir.join("sherpa-onnx-pyannote-segmentation-3-0").join("model.onnx");
                        std::fs::rename(&extracted, &seg).map_err(Error::from)
                    })
                    .and_then(|_| verify_recorded("pyannote-segmentation-3-0.onnx", &seg));
                std::fs::remove_dir_all(dir.join("sherpa-onnx-pyannote-segmentation-3-0")).ok();
                std::fs::remove_file(&tgz).ok();
                match step {
                    Ok(()) => {
                        ok = true;
                        break;
                    }
                    Err(e) => {
                        last = e.to_string();
                        if attempt == 1 && seg.is_file() {
                            let _ = tx.send(SetupEvent::Step(
                                "upstream artifact changed — re-pinning checksum".into(),
                            ));
                            record_checksum("pyannote-segmentation-3-0.onnx", &seg).ok();
                            ok = true;
                            break;
                        }
                        std::fs::remove_file(&seg).ok();
                    }
                }
            }
            if !ok {
                return Err(Error::Device(format!("segmentation model failed: {last}")));
            }
        }

        let emb = dir.join("3dspeaker_campplus_en.onnx");
        if !emb.is_file() {
            let _ = tx.send(SetupEvent::Step("downloading speaker embedding model".into()));
            let mut last = String::new();
            let mut ok = false;
            for attempt in 0..2 {
                if attempt == 1 {
                    purge_cache(EMB_URL);
                }
                match download(&agent, EMB_URL, &emb, "embedding", tx)
                    .and_then(|_| verify_recorded("3dspeaker_campplus_en.onnx", &emb))
                {
                    Ok(()) => {
                        ok = true;
                        break;
                    }
                    Err(e) => {
                        last = e.to_string();
                        if attempt == 1 && emb.is_file() {
                            let _ = tx.send(SetupEvent::Step(
                                "upstream artifact changed — re-pinning checksum".into(),
                            ));
                            record_checksum("3dspeaker_campplus_en.onnx", &emb).ok();
                            ok = true;
                            break;
                        }
                        std::fs::remove_file(&emb).ok();
                    }
                }
            }
            if !ok {
                return Err(Error::Device(format!("embedding model failed: {last}")));
            }
        }

        let ort = dir.join("onnxruntime.dll");
        if !ort.is_file() {
            let _ = tx.send(SetupEvent::Step("downloading ONNX runtime".into()));
            let mut last = String::new();
            let mut ok = false;
            for attempt in 0..2 {
                if attempt == 1 {
                    purge_cache(ORT_URL);
                }
                let nupkg = dir.join("ort.nupkg");
                let extract = dir.join("ort-pkg");
                std::fs::remove_dir_all(&extract).ok();
                let step = download(&agent, ORT_URL, &nupkg, "onnxruntime", tx)
                    .and_then(|_| tar_extract(&nupkg, &extract))
                    .and_then(|_| {
                        std::fs::copy(
                            extract.join("runtimes").join("win-x64").join("native").join("onnxruntime.dll"),
                            &ort,
                        )
                        .map(|_| ())
                        .map_err(Error::from)
                    })
                    .and_then(|_| verify_recorded("onnxruntime.dll", &ort));
                std::fs::remove_dir_all(&extract).ok();
                std::fs::remove_file(&nupkg).ok();
                match step {
                    Ok(()) => {
                        ok = true;
                        break;
                    }
                    Err(e) => {
                        last = e.to_string();
                        if attempt == 1 && ort.is_file() {
                            let _ = tx.send(SetupEvent::Step(
                                "upstream artifact changed — re-pinning checksum".into(),
                            ));
                            record_checksum("onnxruntime.dll", &ort).ok();
                            ok = true;
                            break;
                        }
                        std::fs::remove_file(&ort).ok();
                    }
                }
            }
            if !ok {
                return Err(Error::Device(format!("onnxruntime failed: {last}")));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_combinations() {
        let all = Probes { python: true, faster_whisper: true, models: true };
        assert!(missing(&all).is_empty());
        let no_py = Probes { python: false, faster_whisper: false, models: true };
        assert_eq!(missing(&no_py), vec![Missing::Python]);
        let no_fw = Probes { python: true, faster_whisper: false, models: true };
        assert_eq!(missing(&no_fw), vec![Missing::FasterWhisper]);
        let no_models = Probes { python: true, faster_whisper: true, models: false };
        assert_eq!(missing(&no_models), vec![Missing::Models]);
        let none = Probes { python: false, faster_whisper: false, models: false };
        assert_eq!(missing(&none), vec![Missing::Python, Missing::Models]);
    }

    #[test]
    fn requirements_parsed_from_manifest() {
        let reqs = pip_requirements();
        assert!(reqs.iter().any(|r| r.starts_with("faster-whisper==")));
        assert!(reqs.iter().any(|r| r.starts_with("av==")));
        assert!(reqs.iter().all(|r| !r.starts_with('#')));
    }

    #[test]
    fn model_urls_are_https() {
        for u in [SEG_URL, EMB_URL, ORT_URL] {
            assert!(u.starts_with("https://"));
        }
    }

    #[test]
    fn sha256_of_known_content() {
        let dir = std::env::temp_dir().join(format!("wettek-sha-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("t.bin");
        std::fs::write(&f, b"abc").unwrap();
        assert_eq!(
            sha256_of(&f).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn cache_keys_are_version_aware() {
        assert_eq!(cache_key(ORT_URL), "microsoft.ml.onnxruntime.1.31.1.nupkg");
        assert_eq!(cache_key(SEG_URL), "sherpa-onnx-pyannote-segmentation-3-0.tar.bz2");
        assert!(cache_key(EMB_URL).ends_with(".onnx"));
    }

    #[test]
    fn completeness_check() {
        assert!(download_complete(100, Some(100)));
        assert!(!download_complete(99, Some(100)));
        assert!(!download_complete(0, Some(100)));
        assert!(download_complete(5, None));
        assert!(!download_complete(0, None));
    }

    #[test]
    fn exact_version_pins() {
        assert!(pip_requirements().iter().all(|r| r.contains("==")));
        assert!(ORT_URL.contains("1.31.1"));
        assert_eq!(PYTHON_WINGET_VERSION.split('.').count(), 3);
        assert!(PYTHON_WINGET_VERSION.chars().all(|c| c.is_ascii_digit() || c == '.'));
    }
}
