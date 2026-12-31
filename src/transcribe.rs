

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Serialize;

use crate::diarize::{self, Diarizer};
use crate::error::{Error, Result};
use crate::session::{SessionMeta, TrackKind};
use crate::transcript::{self, SpeakerSpan, Utterance};

/// Structured progress for UIs (the string log stays for the CLI).
#[derive(Debug, Clone)]
pub enum TranscribeProgress {
    Stage(String),
    TrackStart,
    AsrProgress { secs: f64 },
}

pub fn parse_worker_line(l: &str) -> Option<TranscribeProgress> {
    let l = l.trim();
    if let Some(secs) = l.strip_prefix("progress ").and_then(|s| s.trim().parse::<f64>().ok()) {
        Some(TranscribeProgress::AsrProgress { secs })
    } else if let Some(stage) = l.strip_prefix("stage ").map(str::trim).filter(|s| !s.is_empty()) {
        Some(TranscribeProgress::Stage(stage.to_string()))
    } else {
        None
    }
}

pub type ProgressTx = std::sync::mpsc::Sender<(PathBuf, TranscribeProgress)>;

#[derive(Debug, Clone)]
pub struct TranscribeOptions {
    pub model: String,
    pub language: Option<String>,
    /// Set to abort: the ASR child is killed, Err("cancelled") returned.
    pub cancel: Option<Arc<AtomicBool>>,
    /// Set to pause: the ASR child process is suspended (and between tracks
    /// we simply wait). Honest semantics: suspension is immediate-ish.
    pub pause: Option<Arc<AtomicBool>>,
    pub progress: Option<ProgressTx>,
    /// Whisper bias terms from Settings; wins over vocab.txt files when set.
    pub vocab_text: Option<String>,
    /// The user's name (plus optional respelling) appended to the whisper
    /// bias so the transcript spells it right at the source.
    pub user_name: Option<(String, String)>,
    /// Python interpreter to run the worker with; empty/None = "python".
    pub python: Option<String>,
    pub asr_engine: String,
    pub cpu_threads: u32,
    pub beam_size: u32,
    pub batch_size: u32,
}

impl Default for TranscribeOptions {
    fn default() -> Self {

        Self {
            model: "small".into(),
            language: None,
            cancel: None,
            pause: None,
            progress: None,
                    vocab_text: None,
            user_name: None,
            python: None,
            asr_engine: "nemotron".into(),
            cpu_threads: 0,
            beam_size: 5,
            batch_size: 1,
        }
    }
}

impl TranscribeOptions {
    fn is_cancelled(&self) -> bool {
        self.cancel.as_ref().map(|f| f.load(Ordering::Relaxed)).unwrap_or(false)
    }

    fn is_paused(&self) -> bool {
        self.pause.as_ref().map(|f| f.load(Ordering::Relaxed)).unwrap_or(false)
    }

    fn emit(&self, dir: &Path, msg: TranscribeProgress) {
        if let Some(tx) = &self.progress {
            let _ = tx.send((dir.to_path_buf(), msg));
        }
    }

    /// Block while paused (between tracks); Err on cancel.
    fn wait_if_paused(&self) -> Result<()> {
        while self.is_paused() {
            if self.is_cancelled() {
                return Err(Error::Device("cancelled".into()));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if self.is_cancelled() {
            return Err(Error::Device("cancelled".into()));
        }
        Ok(())
    }
}

#[derive(Debug, Serialize)]
pub struct TranscriptFile {
    pub session: String,
    pub model: String,
    pub utterances: Vec<Utterance>,
}

/// Combine the base bias list with the user's name (and respelling) into
/// the final whisper prompt text. Name goes in as a natural phrase plus the
/// bare spelling so both context and spelling bias apply.
pub fn merge_vocab_text(base: Option<&str>, user_name: &str, pronunciation: &str) -> Option<String> {
    let name = user_name.trim();
    let pron = pronunciation.trim();
    let name_line = if name.is_empty() {
        None
    } else if pron.is_empty() {
        Some(format!("{name}"))
    } else {
        Some(format!("{name}, {pron}"))
    };
    let base = base.map(str::trim).filter(|t| !t.is_empty());
    match (base, name_line) {
        (None, None) => None,
        (Some(b), None) => Some(b.to_string()),
        (None, Some(n)) => Some(n),
        (Some(b), Some(n)) => Some(format!("{b}
{n}")),
    }
}

/// ASR bias list: cwd (dev), next to the exe, or %APPDATA%\wettek.
/// transcribe.py auto-appends vocab.local.txt found beside the returned file.
pub fn strip_vocab_comments(raw: &str) -> String {
    raw.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn load_vocab_bias(vocab_prompt: &str, user_name: &str, pron: &str) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    let custom = strip_vocab_comments(vocab_prompt);
    if !custom.is_empty() {
        parts.push(custom);
    }
    if let Some(path) = find_vocab() {
        if let Ok(raw) = fs::read_to_string(&path) {
            let clean = strip_vocab_comments(&raw);
            if !clean.is_empty() {
                parts.push(clean);
            }
        }
        if let Some(parent) = path.parent() {
            if let Ok(raw) = fs::read_to_string(parent.join("vocab.local.txt")) {
                let clean = strip_vocab_comments(&raw);
                if !clean.is_empty() {
                    parts.push(clean);
                }
            }
        }
    }
    let joined = parts.join("\n");
    merge_vocab_text(Some(&joined), user_name, pron)
}

pub(crate) fn find_vocab() -> Option<PathBuf> {
    let mut candidates = vec![PathBuf::from("vocab.txt")];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("vocab.txt"));
        }
    }
    if let Ok(app) = std::env::var("APPDATA") {
        candidates.push(PathBuf::from(app).join("WettekNotes").join("vocab.txt"));
    }
    candidates.into_iter().find(|p| p.is_file())
}

/// Locate tools/transcribe.py next to the exe (installed layout) or in cwd
/// (development layout).
pub fn find_worker_script() -> Result<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("tools").join("transcribe.py"));

            candidates.push(dir.join("..").join("..").join("tools").join("transcribe.py"));
        }
    }
    candidates.push(PathBuf::from("tools").join("transcribe.py"));
    candidates
        .into_iter()
        .find(|p| p.is_file())
        .ok_or_else(|| Error::Device("tools/transcribe.py not found".into()))
}

pub fn find_tune_script() -> Result<PathBuf> {
    let worker = find_worker_script()?;
    let dir = worker.parent().unwrap_or(std::path::Path::new("tools"));
    let p = dir.join("tune_whisper.py");
    if p.is_file() {
        Ok(p)
    } else {
        Err(Error::Device("tools/tune_whisper.py not found".into()))
    }
}

pub(crate) fn read_pipe_lines<R: std::io::Read>(reader: R, mut on_line: impl FnMut(String)) {
    use std::io::{BufRead, BufReader};
    let mut r = BufReader::new(reader);
    let mut buf = Vec::with_capacity(4096);
    loop {
        buf.clear();
        match r.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                while matches!(buf.last(), Some(b'\n' | b'\r')) {
                    buf.pop();
                }
                on_line(String::from_utf8_lossy(&buf).into_owned());
            }
        }
    }
}

fn run_asr(
    python: &str,
    script: &Path,
    input: &Path,
    output: &Path,
    partial: &Path,
    opts: &TranscribeOptions,
    log: &mut dyn FnMut(String),
) -> Result<()> {
    let mut cmd = Command::new(python);
    crate::proc::harden_no_telemetry(&mut cmd);
    crate::proc::hide_console(&mut cmd);
    cmd.arg(script)
        .arg(input)
        .arg(output)
        .arg("--model")
        .arg(&opts.model)
        .arg("--cpu-threads")
        .arg(opts.cpu_threads.to_string())
        .arg("--beam-size")
        .arg(opts.beam_size.to_string())
        .arg("--batch-size")
        .arg(opts.batch_size.to_string());
    if let Some(lang) = &opts.language {
        cmd.arg("--language").arg(lang);
    }
    let base_text = match opts.vocab_text.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        Some(text) => Some(text.to_string()),
        None => find_vocab().and_then(|p| std::fs::read_to_string(p).ok()),
    };
    let (name, pron) = opts
        .user_name
        .as_ref()
        .map(|(n, p)| (n.as_str(), p.as_str()))
        .unwrap_or(("", ""));
    if let Some(combined) = merge_vocab_text(base_text.as_deref(), name, pron) {
        let p = std::env::temp_dir().join(format!("wettek-vocab-{}.txt", std::process::id()));
        if std::fs::write(&p, combined).is_ok() {
            cmd.arg("--prompt-file").arg(&p);
        }
    }
    cmd.arg("--stream");
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| {
        Error::Device(format!(
            "cannot start python ('{python}'): {e}. Install Python 3 + `pip install -r requirements.txt`"
        ))
    })?;
    let pid = child.id();

    let (seg_tx, seg_rx) = std::sync::mpsc::channel::<String>();
    if let Some(out_pipe) = child.stdout.take() {
        let partial_path = partial.to_path_buf();
        std::thread::spawn(move || {
            use std::io::Write;
            let mut file = std::fs::File::create(&partial_path).ok();
            read_pipe_lines(out_pipe, |l| {
                if l.trim_start().starts_with('{') {
                    if let Some(f) = file.as_mut() {
                        let _ = writeln!(f, "{l}");
                        let _ = f.flush();
                    }
                    let _ = seg_tx.send(l);
                }
            });
        });
    }
    std::thread::spawn(move || while seg_rx.recv().is_ok() {});

    let (line_tx, line_rx) = std::sync::mpsc::channel::<String>();
    if let Some(err) = child.stderr.take() {
        std::thread::spawn(move || {
            read_pipe_lines(err, |l| {
                let _ = line_tx.send(l);
            });
        });
    }

    let mut suspended = false;
    let mut last_detail: Option<String> = None;
    loop {
        match line_rx.recv_timeout(Duration::from_millis(100)) {
            Ok(l) => {
                if let Some(prog) = parse_worker_line(&l) {
                    opts.emit(input.parent().unwrap_or(input), prog);
                } else if !l.trim().is_empty() {
                    last_detail = Some(l.clone());
                }
                log(l);
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if opts.is_cancelled() {
            crate::proc::terminate_tree(pid);
            let _ = child.kill();
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            while std::time::Instant::now() < deadline {
                match child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                    Err(_) => break,
                }
            }
            return Err(Error::Device("cancelled".into()));
        }
        let want_pause = opts.is_paused();
        if want_pause != suspended {
            crate::proc::set_suspended(pid, want_pause);
            suspended = want_pause;
        }
    }
    if suspended {
        crate::proc::set_suspended(pid, false);
    }
    let status = child.wait()?;
    if !status.success() {
        let detail = last_detail.map(|d| format!(": {d}")).unwrap_or_default();
        return Err(Error::Device(format!(
            "ASR worker failed on {} (status {status}){detail}",
            input.file_name().unwrap_or_default().to_string_lossy()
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
    let log_path = dir.join("transcribe.log");
    let log_file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .ok();
    let mut log_file = log_file;
    let tiny_ready = opts.asr_engine == "tinyasr" && crate::tiny_asr::ready_for(opts.language.as_deref());
    let use_tinyasr = tiny_ready;
    let use_nemotron = !use_tinyasr && opts.asr_engine != "whisper" && crate::asr::models_present();
    let engine_label = if use_tinyasr {
        crate::tiny_asr::ENGINE_NAME
    } else if use_nemotron {
        crate::asr::ENGINE_NAME
    } else {
        "faster-whisper"
    };
    let outer_log = log;
    let mut log = move |l: String| {
        if let Some(f) = log_file.as_mut() {
            use std::io::Write;
            let ts = chrono::Local::now().to_rfc3339();
            let _ = writeln!(f, "[{ts}] [{engine_label}] {l}");
        }
        outer_log(l);
    };
    log(format!(
        "session={} engine={} asr_engine={} language={:?}",
        dir.display(),
        engine_label,
        opts.asr_engine,
        opts.language
    ));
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
                    let voices = crate::voices::VoiceStore::load();
                    let voices = if voices.voices.is_empty() { None } else { Some(voices) };
                    let outcome = d.diarize(&samples, None, voices.as_ref(), &mut log)?;
                    let _ = fs::remove_dir(&work);
                    log(format!("diarization: {} spans", outcome.spans.len()));
                    let spans_file = dir.join("spans.json");
                    let json = serde_json::json!({ "spans": outcome.spans, "clusters": outcome.names });
                    if let Ok(text) = serde_json::to_string_pretty(&json) {
                        let _ = fs::write(&spans_file, text);
                    }
                    Some((outcome.spans, outcome.names))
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
    transcribe_session(dir, opts, spans, &mut log)
}

/// Decode any audio file to 16 kHz mono f32 via ffmpeg (pre-installed app)
/// into a temp wav, then read it back. Used by the diarizer.
pub(crate) fn decode_to_16k(audio: &Path, work: &Path) -> Result<Vec<f32>> {
    let wav = work.join(format!(
        "{}.16k.wav",
        audio.file_stem().unwrap_or_default().to_string_lossy()
    ));
    let mut cmd = Command::new("ffmpeg");
    let status = crate::proc::hide_console(&mut cmd)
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
    system: Option<(Vec<SpeakerSpan>, std::collections::HashMap<u32, String>)>,
    log: &mut dyn FnMut(String),
) -> Result<(PathBuf, PathBuf)> {
    let meta_raw = fs::read_to_string(dir.join("meta.json")).map_err(|_| {
        Error::Device(format!("{} has no meta.json (not a finished session?)", dir.display()))
    })?;
    let meta: SessionMeta = serde_json::from_str(&meta_raw)
        .map_err(|e| Error::Device(format!("corrupt meta.json: {e}")))?;

    let tiny_ready = opts.asr_engine == "tinyasr" && crate::tiny_asr::ready_for(opts.language.as_deref());
    let use_tinyasr = tiny_ready;
    let use_nemotron = !use_tinyasr && opts.asr_engine != "whisper" && crate::asr::models_present();
    if opts.asr_engine == "tinyasr" && !use_tinyasr {
        log("tinyasr models missing — falling back".to_string());
    }
    if opts.asr_engine == "nemotron" && !use_nemotron {
        log("nemotron models missing — falling back to faster-whisper".to_string());
    }
    let mut tiny_pool = if use_tinyasr {
        Some(crate::tiny_asr::Pool::new(if opts.cpu_threads > 0 { opts.cpu_threads as usize } else { 4 })?)
    } else {
        None
    };
    let nemotron_handle = if use_nemotron {
        Some(crate::asr::load_handle()?)
    } else {
        None
    };
    let script = if use_tinyasr || use_nemotron { None } else { Some(find_worker_script()?) };
    let python = opts
        .python
        .clone()
        .filter(|p| !p.trim().is_empty())
        .or_else(|| std::env::var("WETTEK_PYTHON").ok())
        .unwrap_or_else(|| "python".to_string());
    let work = dir.join(".work");
    fs::create_dir_all(&work)?;

    let mut parsed = std::collections::HashMap::new();
    for (kind, tmeta) in &meta.tracks {
        opts.wait_if_paused()?;
        let audio = dir.join(&tmeta.file);
        if !audio.is_file() {
            log(format!("skipping {kind:?}: {} missing", tmeta.file));
            continue;
        }
        opts.emit(dir, TranscribeProgress::TrackStart);
        let out = work.join(format!("{}.json", kind.label()));
        log(format!(
            "transcribing {} ({:.0}s, model {})…",
            kind.label(),
            tmeta.duration_s,
            if use_tinyasr {
                crate::tiny_asr::ENGINE_NAME
            } else if use_nemotron {
                crate::asr::ENGINE_NAME
            } else {
                &opts.model
            }
        ));
        let partial = dir.join(format!("{}.partial.jsonl", kind.label()));
        if use_tinyasr {
            let (name, pron) = opts
                .user_name
                .as_ref()
                .map(|(n, p)| (n.as_str(), p.as_str()))
                .unwrap_or(("", ""));
            let bias = load_vocab_bias(opts.vocab_text.as_deref().unwrap_or(""), name, pron);
            let hw_count = bias.as_deref().map(|b| crate::asr::parse_hotwords(b).len()).unwrap_or(0);
            log(format!(
                "track={} lang={} hotwords={hw_count}",
                kind.label(),
                opts.language.as_deref().unwrap_or("auto")
            ));
            let samples = decode_to_16k(&audio, &work)?;
            let pool = tiny_pool.as_mut().expect("tinyasr pool checked above");
            let tt = pool.transcribe(
                &samples,
                opts.language.as_deref(),
                bias.as_deref(),
                opts.cancel.clone(),
                |secs| opts.emit(dir, TranscribeProgress::AsrProgress { secs }),
            )?;
            if opts.is_cancelled() {
                return Err(Error::Device("cancelled".into()));
            }
            fs::remove_file(&partial).ok();
            parsed.insert(*kind, tt);
        } else if let Some(handle) = &nemotron_handle {
            let (name, pron) = opts
                .user_name
                .as_ref()
                .map(|(n, p)| (n.as_str(), p.as_str()))
                .unwrap_or(("", ""));
            let bias = load_vocab_bias(opts.vocab_text.as_deref().unwrap_or(""), name, pron);
            let hw_count = bias.as_deref().map(|b| crate::asr::parse_hotwords(b).len()).unwrap_or(0);
            log(format!(
                "track={} lang={} hotwords={hw_count}",
                kind.label(),
                opts.language.as_deref().unwrap_or("auto")
            ));
            let tt = crate::asr::transcribe_track(
                handle,
                &decode_to_16k(&audio, &work)?,
                opts.language.as_deref(),
                bias.as_deref(),
                opts.cancel.clone(),
                |secs| opts.emit(dir, TranscribeProgress::AsrProgress { secs }),
            )?;
            if opts.is_cancelled() {
                return Err(Error::Device("cancelled".into()));
            }
            fs::remove_file(&partial).ok();
            parsed.insert(*kind, tt);
        } else {
            let script = script.as_ref().expect("whisper script checked above");
            let result = run_asr(&python, script, &audio, &out, &partial, opts, log);
            fs::remove_file(&partial).ok();
            result?;
            let json = fs::read_to_string(&out)?;
            parsed.insert(*kind, transcript::parse_track_json(&json)?);
            fs::remove_file(&out).ok();
        }
    }
    let _ = fs::remove_dir(&work);
    if parsed.is_empty() {
        return Err(Error::Device("no audio tracks to transcribe".into()));
    }

    let empty = transcript::TrackTranscript { language: String::new(), segments: Vec::new() };
    let offset = |k: TrackKind| -> f64 {
        meta.track(k).map(|t| t.start_offset_ms as f64 / 1000.0).unwrap_or(0.0)
    };
    let mic = parsed.get(&TrackKind::Mic).unwrap_or(&empty);
    let sys = parsed.get(&TrackKind::System).unwrap_or(&empty);
    let labels = system
        .as_ref()
        .map(|(spans, names)| diarize::assign_labels(&sys.segments, spans, Some(names)));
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
    let model_label = if use_tinyasr {
        crate::tiny_asr::ENGINE_NAME.to_string()
    } else if use_nemotron {
        crate::asr::ENGINE_NAME.to_string()
    } else {
        opts.model.clone()
    };
    let tf = TranscriptFile { session: title, model: model_label, utterances: merged };
    fs::write(&json_path, serde_json::to_string_pretty(&tf).map_err(|e| Error::Device(e.to_string()))?)?;
    log(format!("wrote {} and {}", md_path.display(), json_path.display()));
    Ok((md_path, json_path))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn worker_stage_and_progress_lines_parse() {
        assert!(matches!(
            parse_worker_line("progress 300.0"),
            Some(TranscribeProgress::AsrProgress { secs }) if (secs - 300.0).abs() < 1e-6
        ));
        assert!(matches!(
            parse_worker_line("stage loading-model"),
            Some(TranscribeProgress::Stage(s)) if s == "loading-model"
        ));
        assert!(parse_worker_line("done segments=12").is_none());
    }

    #[test]
    fn vocab_comments_stripped_before_hotwords() {
        let raw = "# comment line\nVoLTE, PoP\n  # another\nOWI";
        assert_eq!(strip_vocab_comments(raw), "VoLTE, PoP\nOWI");
        let bias = load_vocab_bias("Acme", "Sara", "Sah-rah").unwrap_or_default();
        assert!(!bias.contains('#'));
        assert!(!bias.contains("transcribe.py"));
    }

    #[test]
    fn pipe_reader_survives_non_utf8_cp1252_bytes() {
        let bytes: &[u8] = b"{\"text\": \"caf\xe9\"}\r\n{\"text\": \"second\"}\n";
        let mut lines = Vec::new();
        read_pipe_lines(bytes, |l| lines.push(l));
        assert_eq!(lines.len(), 2, "must not drop pipe on invalid UTF-8: {lines:?}");
        assert!(lines[0].starts_with("{\"text\": \"caf"));
        assert_eq!(lines[1], "{\"text\": \"second\"}");
    }

    #[test]
    fn vocab_merge_combinations() {
        assert_eq!(merge_vocab_text(None, "", ""), None);
        assert_eq!(merge_vocab_text(Some("  "), "", ""), None);
        assert_eq!(merge_vocab_text(Some("Wi-Fi, LTE"), "", ""), Some("Wi-Fi, LTE".into()));
        assert_eq!(merge_vocab_text(None, "Sara", ""), Some("Sara".into()));
        assert_eq!(merge_vocab_text(None, "Sara", "Sah-rah"), Some("Sara, Sah-rah".into()));
        assert_eq!(
            merge_vocab_text(Some("Wi-Fi"), "Sara", "Sah-rah"),
            Some("Wi-Fi
Sara, Sah-rah".into())
        );
    }
    use super::*;

    #[test]
    fn finds_worker_script_from_repo_root() {

        assert!(find_worker_script().is_ok());
    }

    #[test]
    fn cancelled_before_start_aborts_immediately() {
        let dir = std::env::temp_dir().join(format!("wettek-cancel-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("meta.json"),
            r#"{"app":"t","started_at":"x","stopped_at":"x","paused_s":0.0,"tracks":[["mic",{"file":"mic.opus","device":"d","duration_s":1.0,"bytes":1,"sample_rate":48000,"bitrate_bps":32000,"dropped_chunks":0,"start_offset_ms":0}]]}"#,
        )
        .unwrap();
        std::fs::write(dir.join("mic.opus"), b"x").unwrap();
        let opts = TranscribeOptions {
            cancel: Some(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true))),
            ..Default::default()
        };
        let err = transcribe_session(&dir, &opts, None, &mut |_| {}).unwrap_err();
        assert!(err.to_string().contains("cancelled"), "got: {err}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn paused_blocks_until_cancel() {
        let opts = TranscribeOptions {
            pause: Some(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true))),
            cancel: Some(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false))),
            ..Default::default()
        };
        let cancel = opts.cancel.clone().unwrap();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        let t0 = std::time::Instant::now();
        assert!(opts.wait_if_paused().is_err());
        assert!(t0.elapsed() >= std::time::Duration::from_millis(140));
    }
}
