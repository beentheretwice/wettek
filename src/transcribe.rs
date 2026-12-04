//! Transcription orchestration: runs the Python ASR worker per track, merges
//! results into transcript.md / transcript.json inside the session folder.
//!
//! Everything is local: faster-whisper (CPU, int8) + models in the HF cache.
//! Progress is reported through a callback so both the CLI and the GUI can
//! display it without this module knowing about either.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::Serialize;

use crate::diarize::{self, Diarizer};
use crate::error::{Error, Result};
use crate::session::{SessionMeta, TrackKind};
use crate::transcript::{self, SpeakerSpan, Utterance};

#[derive(Debug, Clone)]
pub struct TranscribeOptions {
    pub model: String, // "small" default; "large-v3-turbo" for quality
    pub language: Option<String>,
}

impl Default for TranscribeOptions {
    fn default() -> Self {
        Self { model: "small".into(), language: None }
    }
}

#[derive(Debug, Serialize)]
pub struct TranscriptFile {
    pub session: String,
    pub model: String,
    pub utterances: Vec<Utterance>,
}

/// Locate tools/transcribe.py next to the exe (installed layout) or in cwd
/// (development layout).
pub fn find_worker_script() -> Result<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("tools").join("transcribe.py"));
            // target/debug/wettek.exe -> repo root is two levels up
            candidates.push(dir.join("..").join("..").join("tools").join("transcribe.py"));
        }
    }
    candidates.push(PathBuf::from("tools").join("transcribe.py"));
    candidates
        .into_iter()
        .find(|p| p.is_file())
        .ok_or_else(|| Error::Device("tools/transcribe.py not found".into()))
}

fn run_asr(
    python: &str,
    script: &Path,
    input: &Path,
    output: &Path,
    opts: &TranscribeOptions,
    log: &mut dyn FnMut(String),
) -> Result<()> {
    let mut cmd = Command::new(python);
    cmd.arg(script).arg(input).arg(output).arg("--model").arg(&opts.model);
    if let Some(lang) = &opts.language {
        cmd.arg("--language").arg(lang);
    }
    let vocab = PathBuf::from("vocab.txt");
    if vocab.is_file() {
        cmd.arg("--prompt-file").arg(&vocab);
    }
    cmd.stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| {
        Error::Device(format!(
            "cannot start python ('{python}'): {e}. Install Python 3 + `pip install -r requirements.txt`"
        ))
    })?;
    // Stream stderr progress lines.
    if let Some(err) = child.stderr.take() {
        use std::io::{BufRead, BufReader};
        for line in BufReader::new(err).lines() {
            if let Ok(l) = line {
                log(l);
            }
        }
    }
    let status = child.wait()?;
    if !status.success() {
        return Err(Error::Device(format!(
            "ASR worker failed on {} (status {status})",
            input.display()
        )));
    }
    Ok(())
}

/// Full pipeline for one session: optionally diarize the system track
/// (in-process, models from tools/models), then transcribe + merge + write.
pub fn transcribe_session_auto(
    dir: &Path,
    opts: &TranscribeOptions,
    diarize_enabled: bool,
    log: &mut dyn FnMut(String),
) -> Result<(PathBuf, PathBuf)> {
    let spans = if diarize_enabled {
        match diarize::find_models_dir() {
            Some(models) => {
                let sys_audio = dir.join(TrackKind::System.file_name());
                if sys_audio.is_file() {
                    let work = dir.join(".work");
                    fs::create_dir_all(&work)?;
                    log("diarizing system track…".to_string());
                    let samples = decode_to_16k(&sys_audio, &work)?;
                    let mut d = Diarizer::load(&models)?;
                    let spans = d.diarize(&samples, None, log)?;
                    log(format!("diarization: {} spans", spans.len()));
                    Some(spans)
                } else {
                    None
                }
            }
            None => {
                log("diarization models missing (run tools/get-models.ps1); using Them".to_string());
                None
            }
        }
    } else {
        None
    };
    transcribe_session(dir, opts, spans.as_deref(), log)
}

/// Decode any audio file to 16 kHz mono f32 via ffmpeg (pre-installed app)
/// into a temp wav, then read it back. Used by the diarizer.
fn decode_to_16k(audio: &Path, work: &Path) -> Result<Vec<f32>> {
    let wav = work.join(format!(
        "{}.16k.wav",
        audio.file_stem().unwrap_or_default().to_string_lossy()
    ));
    let status = Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-i"])
        .arg(audio)
        .args(["-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le"])
        .arg(&wav)
        .status()
        .map_err(|e| Error::Device(format!("ffmpeg not runnable: {e}")))?;
    if !status.success() {
        return Err(Error::Device(format!("ffmpeg failed on {}", audio.display())));
    }
    let mut reader = hound::WavReader::open(&wav)?;
    let samples: Vec<f32> = reader
        .samples::<i16>()
        .filter_map(|s| s.ok())
        .map(|s| s as f32 / 32768.0)
        .collect();
    let _ = fs::remove_file(&wav);
    Ok(samples)
}

/// Transcribe every track of a session, write transcript.json + transcript.md.
/// `system_spans`: diarization spans for the system track; None = "Them".
pub fn transcribe_session(
    dir: &Path,
    opts: &TranscribeOptions,
    system_spans: Option<&[SpeakerSpan]>,
    log: &mut dyn FnMut(String),
) -> Result<(PathBuf, PathBuf)> {
    let meta_raw = fs::read_to_string(dir.join("meta.json")).map_err(|_| {
        Error::Device(format!("{} has no meta.json (not a finished session?)", dir.display()))
    })?;
    let meta: SessionMeta = serde_json::from_str(&meta_raw)
        .map_err(|e| Error::Device(format!("corrupt meta.json: {e}")))?;

    let script = find_worker_script()?;
    let python = std::env::var("WETTEK_PYTHON").unwrap_or_else(|_| "python".to_string());
    let work = dir.join(".work");
    fs::create_dir_all(&work)?;

    let mut parsed = std::collections::HashMap::new();
    for (kind, tmeta) in &meta.tracks {
        let audio = dir.join(&tmeta.file);
        if !audio.is_file() {
            log(format!("skipping {kind:?}: {} missing", tmeta.file));
            continue;
        }
        let out = work.join(format!("{}.json", kind.label()));
        log(format!(
            "transcribing {} ({:.0}s, model {})…",
            kind.label(),
            tmeta.duration_s,
            opts.model
        ));
        run_asr(&python, &script, &audio, &out, opts, log)?;
        let json = fs::read_to_string(&out)?;
        parsed.insert(*kind, transcript::parse_track_json(&json)?);
    }
    if parsed.is_empty() {
        return Err(Error::Device("no audio tracks to transcribe".into()));
    }

    let empty = transcript::TrackTranscript { language: String::new(), segments: Vec::new() };
    let offset = |k: TrackKind| -> f64 {
        meta.track(k).map(|t| t.start_offset_ms as f64 / 1000.0).unwrap_or(0.0)
    };
    let mic = parsed.get(&TrackKind::Mic).unwrap_or(&empty);
    let sys = parsed.get(&TrackKind::System).unwrap_or(&empty);
    let labels = system_spans.map(|spans| diarize::assign_labels(&sys.segments, spans));
    let merged = transcript::merge(
        mic,
        offset(TrackKind::Mic),
        sys,
        offset(TrackKind::System),
        labels.as_deref(),
    );

    let title = format!(
        "Session {}",
        dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
    );
    let md_path = dir.join("transcript.md");
    fs::write(&md_path, transcript::render_markdown(&merged, &title))?;
    let json_path = dir.join("transcript.json");
    let tf = TranscriptFile { session: title, model: opts.model.clone(), utterances: merged };
    fs::write(&json_path, serde_json::to_string_pretty(&tf).map_err(|e| Error::Device(e.to_string()))?)?;
    log(format!("wrote {} and {}", md_path.display(), json_path.display()));
    Ok((md_path, json_path))
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_worker_script_from_repo_root() {
        // Tests run with cwd = crate root, where tools/transcribe.py exists.
        assert!(super::find_worker_script().is_ok());
    }
}
