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
    Runtime,
    Models,
    NativeAsr,
    TinyAsr,
    Sortformer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Probes {
    pub python: bool,
    pub faster_whisper: bool,
    pub needs_whisper: bool,
    pub needs_tinyasr: bool,
    pub runtime: bool,
    pub legacy_models: bool,
    pub native_asr: bool,
    pub tiny_asr: bool,
    pub sortformer: bool,
}

pub fn missing(p: &Probes) -> Vec<Missing> {
    let mut v = Vec::new();
    if p.needs_tinyasr {
        if !p.tiny_asr {
            v.push(Missing::TinyAsr);
        }
    } else if !p.native_asr {
        v.push(Missing::NativeAsr);
    }
    if !p.sortformer {
        v.push(Missing::Sortformer);
    }
    if !p.runtime {
        v.push(Missing::Runtime);
    }
    if !p.legacy_models {
        v.push(Missing::Models);
    }
    if p.needs_whisper {
        if !p.python {
            v.push(Missing::Python);
        } else if !p.faster_whisper {
            v.push(Missing::FasterWhisper);
        }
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

pub fn probe_with(python_bin: Option<&str>, needs_whisper: bool, needs_tinyasr: bool) -> Probes {
    let python = python_bin.is_some();
    let faster_whisper = match python_bin {
        Some(bin) => run_quiet(
            std::process::Command::new(bin).args(["-c", "import faster_whisper, av"]),
        ),
        None => false,
    };
    let dir = crate::diarize::find_models_dir()
        .unwrap_or_else(models_dir_target);
    let runtime = dir.join("onnxruntime.dll").is_file();
    let legacy_models = dir.join("pyannote-segmentation-3-0.onnx").is_file()
        && dir.join("3dspeaker_campplus_en.onnx").is_file();
    let native_asr = crate::asr::models_present();
    let tiny_asr = crate::tiny_asr::models_present();
    let sortformer = dir.join("nemotron3_diar_v3.mm-int8.onnx").is_file();
    Probes {
        python,
        faster_whisper,
        needs_whisper,
        needs_tinyasr,
        runtime,
        legacy_models,
        native_asr,
        tiny_asr,
        sortformer,
    }
}

pub fn winget_available() -> bool {
    run_quiet(std::process::Command::new("winget").arg("--version"))
}

/// Install CPython through the OS package manager (winget runs the official
/// python.org installer; explicit user consent happens in the dialog).
pub fn winget_install_python(tx: &Sender<SetupEvent>) -> Result<Option<String>> {
    let _ = tx.send(SetupEvent::Step(SetupMsg::WingetInstall));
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
pub const NEMOTRON_BASE: &str = "https://huggingface.co/laniakita/nemotron-3.5-asr-streaming-0.6b-ONNX/resolve/main";
pub const NEMOTRON_FILES: &[(&str, &str)] = &[
    ("config.json", "config.json"),
    ("decoder_joint.int8.onnx", "decoder_joint.onnx"),
    ("encoder.int8.onnx", "encoder.onnx"),
    ("encoder.int8.onnx.data", "encoder.onnx.data"),
    ("tokenizer.model", "tokenizer.model"),
];
pub const NEMOTRON_ENCODER_DATA_ALIAS: &str = "encoder.int8.onnx.data";
pub const SORTFORMER_URL: &str = "https://huggingface.co/ooobo/nemotron-3-diarization-onnx-int8/resolve/main/nemotron3_diar_v3.mm-int8.onnx";
pub const TINYASR_BASE: &str = "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models";
pub const TINYASR_FILES: &[(&str, &str)] = &[
    ("silero_vad.onnx.gz", "silero_vad.onnx"),
    ("tinypar.tpar.gz", "tinypar.tpar"),
    ("tinylid.bin.gz", "tinylid.bin"),
    ("en-es-it-pt.tzf.gz", "en-es-it-pt.tzf"),
    ("fr-de.tzf.gz", "fr-de.tzf"),
];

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetupMsg {
    PipInstall,
    EnsurePip,
    WhisperModel,
    SegModel,
    EmbModel,
    OrtRuntime,
    WingetInstall,
    NativeAsrModel { name: String },
    TinyAsrModel { name: String },
    SortformerModel,
    Retry { name: String, attempt: u32 },
    Cached { name: String },
    Repin,
}

#[derive(Debug)]
pub enum SetupEvent {
    Step(SetupMsg),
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
    Some(base.join("WettekNotes").join("cache"))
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
            let _ = tx.send(SetupEvent::Step(SetupMsg::Cached { name: name.to_string() }));
            link_or_copy(cached, dest)?;
            return Ok(());
        }
    }
    let part = dest.with_extension(format!("{}.part", std::process::id()));
    let mut last_err = String::new();
    for attempt in 0..3 {
        if attempt > 0 {
            let _ = tx.send(SetupEvent::Step(SetupMsg::Retry { name: name.to_string(), attempt: attempt + 1 }));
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

fn gunzip_to(src: &Path, dst: &Path) -> std::io::Result<()> {
    let input = std::fs::File::open(src)?;
    let mut decoder = flate2::read::GzDecoder::new(input);
    let output = std::fs::File::create(dst)?;
    let mut writer = std::io::BufWriter::new(output);
    std::io::copy(&mut decoder, &mut writer)?;
    writer.flush()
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
    crate::proc::harden_no_telemetry(&mut cmd);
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
    let _ = tx.send(SetupEvent::Step(SetupMsg::PipInstall));
    match pip_once(python, &reqs) {
        Ok(()) => Ok(()),
        Err(first) => {
            let _ = tx.send(SetupEvent::Step(SetupMsg::EnsurePip));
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
    let _ = tx.send(SetupEvent::Step(SetupMsg::WhisperModel));
    let mut cmd = std::process::Command::new(python);
    cmd.args([
        "-c",
        "from faster_whisper import WhisperModel; WhisperModel('small', device='cpu', compute_type='int8')",
    ]);
    crate::proc::harden_no_telemetry(&mut cmd);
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
    pub runtime: bool,
    pub legacy_models: bool,
    pub native_asr: bool,
    pub tiny_asr: bool,
    pub sortformer: bool,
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
    if plan.native_asr {
        let dir = models_dir_target().join(crate::asr::ENGINE_NAME);
        std::fs::create_dir_all(&dir)?;
        let agent = http_agent();
        for &(remote, local) in NEMOTRON_FILES {
            let dest = dir.join(local);
            if dest.is_file() {
                continue;
            }
            let label = format!("nemotron-{local}");
            let _ = tx.send(SetupEvent::Step(SetupMsg::NativeAsrModel { name: label.clone() }));
            let url = format!("{NEMOTRON_BASE}/{remote}");
            fetch_file(&agent, &url, &dest, &label, tx)?;
            if remote == "encoder.int8.onnx.data" {
                let alias = dir.join(NEMOTRON_ENCODER_DATA_ALIAS);
                if !alias.is_file() {
                    link_or_copy(&dest, &alias)?;
                }
            }
        }
    }

    if plan.tiny_asr {
        let dir = models_dir_target().join(crate::tiny_asr::DIR_NAME);
        std::fs::create_dir_all(&dir)?;
        let agent = http_agent();
        for &(remote, local) in TINYASR_FILES {
            let dest = dir.join(local);
            if dest.is_file() {
                continue;
            }
            let label = format!("tinyasr-{local}");
            let _ = tx.send(SetupEvent::Step(SetupMsg::TinyAsrModel { name: label.clone() }));
            let gz = dir.join(remote);
            std::fs::remove_file(&gz).ok();
            let url = format!("{TINYASR_BASE}/{remote}");
            fetch_file(&agent, &url, &gz, &label, tx)?;
            gunzip_to(&gz, &dest)
                .map_err(|e| Error::Device(format!("tinyasr unpack {local}: {e}")))?;
            std::fs::remove_file(&gz).ok();
        }
    }

    if plan.legacy_models || plan.sortformer || plan.runtime {
        let dir = models_dir_target();
        std::fs::create_dir_all(&dir)?;
        let agent = http_agent();

        if plan.legacy_models {
            let seg = dir.join("pyannote-segmentation-3-0.onnx");
            if !seg.is_file() {
                let _ = tx.send(SetupEvent::Step(SetupMsg::SegModel));
                let tgz = dir.join("seg.tar.bz2");
                std::fs::remove_dir_all(dir.join("sherpa-onnx-pyannote-segmentation-3-0")).ok();
                let step = download(&agent, SEG_URL, &tgz, "segmentation", tx)
                    .and_then(|_| tar_extract(&tgz, &dir))
                    .and_then(|_| {
                        let extracted =
                            dir.join("sherpa-onnx-pyannote-segmentation-3-0").join("model.onnx");
                        std::fs::rename(&extracted, &seg).map_err(Error::from)
                    })
                    .and_then(|_| verify_with_repin(SEG_URL, "pyannote-segmentation-3-0.onnx", &seg, tx));
                std::fs::remove_dir_all(dir.join("sherpa-onnx-pyannote-segmentation-3-0")).ok();
                std::fs::remove_file(&tgz).ok();
                step.map_err(|e| Error::Device(format!("segmentation model failed: {e}")))?;
            }

            let emb = dir.join("3dspeaker_campplus_en.onnx");
            if !emb.is_file() {
                let _ = tx.send(SetupEvent::Step(SetupMsg::EmbModel));
                fetch_file(&agent, EMB_URL, &emb, "3dspeaker_campplus_en.onnx", tx)
                    .map_err(|e| Error::Device(format!("embedding model failed: {e}")))?;
            }
        }

        if plan.sortformer {
            let sf = dir.join("nemotron3_diar_v3.mm-int8.onnx");
            if !sf.is_file() {
                let _ = tx.send(SetupEvent::Step(SetupMsg::SortformerModel));
                fetch_file(&agent, SORTFORMER_URL, &sf, "nemotron3_diar_v3.mm-int8.onnx", tx)
                    .map_err(|e| Error::Device(format!("sortformer model failed: {e}")))?;
            }
        }

        if plan.runtime {
            let ort = dir.join("onnxruntime.dll");
            if !ort.is_file() {
                let _ = tx.send(SetupEvent::Step(SetupMsg::OrtRuntime));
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
                    .and_then(|_| verify_with_repin(ORT_URL, "onnxruntime.dll", &ort, tx));
                std::fs::remove_dir_all(&extract).ok();
                std::fs::remove_file(&nupkg).ok();
                step.map_err(|e| Error::Device(format!("onnxruntime failed: {e}")))?;
            }
        }
    }
    Ok(())
}

fn verify_with_repin(url: &str, key: &str, path: &Path, tx: &Sender<SetupEvent>) -> Result<()> {
    match verify_recorded(key, path) {
        Ok(()) => Ok(()),
        Err(first) => {
            std::fs::remove_file(path).ok();
            purge_cache(url);
            let _ = tx.send(SetupEvent::Step(SetupMsg::Repin));
            Err(first)
        }
    }
}

fn fetch_file(
    agent: &ureq::Agent,
    url: &str,
    dest: &Path,
    label: &str,
    tx: &Sender<SetupEvent>,
) -> Result<()> {
    match download(agent, url, dest, label, tx).and_then(|_| verify_with_repin(url, label, dest, tx)) {
        Ok(()) => Ok(()),
        Err(first) => {
            let _ = tx.send(SetupEvent::Step(SetupMsg::Retry { name: label.to_string(), attempt: 2 }));
            match download(agent, url, dest, label, tx).and_then(|_| verify_recorded(label, dest)) {
                Ok(()) => Ok(()),
                Err(e) => {
                    if dest.is_file() {
                        let _ = tx.send(SetupEvent::Step(SetupMsg::Repin));
                        record_checksum(label, dest).ok();
                        return Ok(());
                    }
                    Err(Error::Device(format!("{label}: {first}; {e}")))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready() -> Probes {
        Probes {
            python: true,
            faster_whisper: true,
            needs_whisper: true,
            needs_tinyasr: false,
            runtime: true,
            legacy_models: true,
            native_asr: true,
            tiny_asr: true,
            sortformer: true,
        }
    }

    #[test]
    fn tinyasr_engine_requires_tinyasr_models() {
        let mut p = ready();
        p.needs_tinyasr = true;
        p.tiny_asr = false;
        assert_eq!(missing(&p), vec![Missing::TinyAsr]);
        p.tiny_asr = true;
        assert!(missing(&p).is_empty());
    }

    #[test]
    fn native_only_does_not_require_python() {
        let mut p = ready();
        p.needs_whisper = false;
        p.python = false;
        p.faster_whisper = false;
        assert!(missing(&p).is_empty());
    }

    #[test]
    fn whisper_engine_requires_python_and_package() {
        let mut p = ready();
        p.python = false;
        p.faster_whisper = false;
        assert_eq!(missing(&p), vec![Missing::Python]);
        p.python = true;
        assert_eq!(missing(&p), vec![Missing::FasterWhisper]);
    }

    #[test]
    fn missing_native_stack_items() {
        let mut p = ready();
        p.native_asr = false;
        p.sortformer = false;
        p.runtime = false;
        assert_eq!(missing(&p), vec![Missing::NativeAsr, Missing::Sortformer, Missing::Runtime]);
        p.native_asr = true;
        p.sortformer = true;
        p.runtime = true;
        p.legacy_models = false;
        assert_eq!(missing(&p), vec![Missing::Models]);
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
        for u in [SEG_URL, EMB_URL, ORT_URL, NEMOTRON_BASE, SORTFORMER_URL, TINYASR_BASE] {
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
    fn nemotron_external_data_alias_matches_upstream_graph_reference() {
        let (_, local) = NEMOTRON_FILES
            .iter()
            .find(|(remote, _)| *remote == "encoder.int8.onnx.data")
            .copied()
            .expect("encoder data entry");
        assert_eq!(local, "encoder.onnx.data");
        assert_eq!(NEMOTRON_ENCODER_DATA_ALIAS, "encoder.int8.onnx.data");
        assert_ne!(local, NEMOTRON_ENCODER_DATA_ALIAS);
    }

    #[test]
    fn exact_version_pins() {
        assert!(pip_requirements().iter().all(|r| r.contains("==")));
        assert!(ORT_URL.contains("1.31.1"));
        assert_eq!(PYTHON_WINGET_VERSION.split('.').count(), 3);
        assert!(PYTHON_WINGET_VERSION.chars().all(|c| c.is_ascii_digit() || c == '.'));
    }
}
