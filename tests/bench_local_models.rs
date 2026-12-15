#[path = "../src/bench.rs"]
pub(crate) mod bench;

use std::fs;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::time::{Duration, Instant};

use bench::{best_speaker_agreement, compute_der, rtf, wer};
use serde::{Deserialize, Serialize};

pub(crate) const SAMPLE_RATE: u32 = 48_000;
const GAP_S: f64 = 0.8;
const POLL_INTERVAL: Duration = Duration::from_millis(150);
const ASR_TIMEOUT: Duration = Duration::from_secs(300);
const DIAR_TIMEOUT: Duration = Duration::from_secs(240);
const SAPI_TIMEOUT: Duration = Duration::from_secs(60);
pub(crate) const FFMPEG_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq)]
struct VoiceInfo {
    name: String,
    culture: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct VoicePersona {
    name: String,
    pitch_percent: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct GroundTruthTurn {
    start: f64,
    end: f64,
    speaker: usize,
    text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct GroundTruth {
    lang: String,
    audio_s: f64,
    turns: Vec<GroundTruthTurn>,
}

impl GroundTruth {
    fn reference_text(&self) -> String {
        self.turns
            .iter()
            .map(|t| t.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn reference_spans(&self) -> Vec<(f64, f64, usize)> {
        self.turns
            .iter()
            .map(|t| (t.start, t.end, t.speaker))
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct BenchReport {
    lang: &'static str,
    audio_s: f64,
    asr_wall_s: f64,
    total_wall_s: f64,
    wer: f64,
    der: f64,
    /// Equal-error rate in [0, 1], or -1.0 (`n/a`) when turn-level speaker embeddings are not exported.
    eer: f64,
    overlap: f64,
    peak_rss_mb: Option<f64>,
}

#[derive(Deserialize)]
struct TranscriptOut {
    utterances: Vec<TranscriptUtterance>,
}

#[derive(Deserialize)]
struct TranscriptUtterance {
    text: String,
}

#[derive(Deserialize)]
struct DiarizationOut {
    spans: Vec<DiarizationSpan>,
}

#[derive(Deserialize)]
struct DiarizationSpan {
    start: f64,
    end: f64,
    speaker: u32,
}

fn parse_installed_voices(raw: &str) -> Vec<VoiceInfo> {
    raw.lines()
        .filter_map(|line| {
            let (name, culture) = line.trim().split_once('|')?;
            let name = name.trim();
            let culture = culture.trim();
            if name.is_empty() || culture.is_empty() {
                return None;
            }
            Some(VoiceInfo {
                name: name.to_string(),
                culture: culture.to_string(),
            })
        })
        .collect()
}

fn select_personas(
    voices: &[VoiceInfo],
    lang: &str,
    preferred: [&str; 2],
) -> Option<(VoicePersona, VoicePersona)> {
    let prefix = format!("{}-", lang.to_lowercase());
    let matching: Vec<&VoiceInfo> = voices
        .iter()
        .filter(|v| {
            let culture = v.culture.to_lowercase();
            culture == lang.to_lowercase() || culture.starts_with(&prefix)
        })
        .collect();
    let neutral = |v: &VoiceInfo| VoicePersona {
        name: v.name.clone(),
        pitch_percent: 0,
    };
    let preferred_a = preferred
        .first()
        .and_then(|name| matching.iter().find(|v| &v.name == name));
    let preferred_b = preferred
        .get(1)
        .and_then(|name| matching.iter().find(|v| &v.name == name));
    if let (Some(a), Some(b)) = (preferred_a, preferred_b) {
        return Some((neutral(a), neutral(b)));
    }
    match matching.as_slice() {
        [a, b, ..] => Some((neutral(a), neutral(b))),
        [only] => Some((
            VoicePersona {
                name: only.name.clone(),
                pitch_percent: -20,
            },
            VoicePersona {
                name: only.name.clone(),
                pitch_percent: 20,
            },
        )),
        [] => None,
    }
}

fn concat_turns(turns: &[Vec<i16>], sample_rate: u32, gap_s: f64) -> (Vec<i16>, Vec<(f64, f64)>) {
    let gap_samples = (gap_s * sample_rate as f64).round() as usize;
    let speech_samples: usize = turns.iter().map(|t| t.len()).sum();
    let total = speech_samples + gap_samples * turns.len().saturating_sub(1);
    let mut samples = Vec::with_capacity(total);
    let mut spans = Vec::with_capacity(turns.len());
    for (i, turn) in turns.iter().enumerate() {
        if i > 0 {
            samples.resize(samples.len() + gap_samples, 0);
        }
        let start = samples.len() as f64 / sample_rate as f64;
        samples.extend_from_slice(turn);
        let end = samples.len() as f64 / sample_rate as f64;
        spans.push((start, end));
    }
    (samples, spans)
}

pub(crate) fn transcript_text(json: &str) -> Result<String, String> {
    let parsed: TranscriptOut = serde_json::from_str(json).map_err(|e| e.to_string())?;
    Ok(parsed
        .utterances
        .iter()
        .map(|u| u.text.as_str())
        .collect::<Vec<_>>()
        .join(" "))
}

pub(crate) fn diarization_spans(json: &str) -> Result<Vec<(f64, f64, usize)>, String> {
    let parsed: DiarizationOut = serde_json::from_str(json).map_err(|e| e.to_string())?;
    Ok(parsed
        .spans
        .iter()
        .map(|s| (s.start, s.end, s.speaker as usize))
        .collect())
}

pub(crate) fn overlap_fraction(matched_ms: usize, total_ms: usize) -> f64 {
    if total_ms == 0 {
        0.0
    } else {
        matched_ms as f64 / total_ms as f64
    }
}

impl BenchReport {
    fn rtfs(&self, audio_ms: u128) -> (f64, f64) {
        let asr_rtf = rtf((self.asr_wall_s * 1000.0).round() as u128, audio_ms);
        let total_rtf = rtf((self.total_wall_s * 1000.0).round() as u128, audio_ms);
        (asr_rtf, total_rtf)
    }

    fn validate(&self, audio_ms: u128) -> Result<(), String> {
        let (asr_rtf, total_rtf) = self.rtfs(audio_ms);
        if !(asr_rtf > 0.0 && asr_rtf < 5.0 && total_rtf > 0.0 && total_rtf < 5.0) {
            return Err(format!("bad RTF: {self:?}"));
        }
        if self.wer > 0.35 {
            return Err(format!("{} WER too high: {self:?}", self.lang.to_uppercase()));
        }
        if !self.der.is_finite() || self.der < 0.0 {
            return Err(format!("bad DER: {self:?}"));
        }
        if !self.eer.is_finite() || (self.eer != -1.0 && !(0.0..=1.0).contains(&self.eer)) {
            return Err(format!("bad EER: {self:?}"));
        }
        let min_overlap = if self.lang == "en" { 0.5 } else { 0.25 };
        if self.overlap < min_overlap {
            return Err(format!("speaker overlap too low: {self:?}"));
        }
        Ok(())
    }

    fn verify_and_print(&self, audio_ms: u128) {
        println!("{}", format_summary(self));
        if let Err(err) = self.validate(audio_ms) {
            panic!("{err}");
        }
    }
}

fn format_summary(report: &BenchReport) -> String {
    let audio_ms = (report.audio_s * 1000.0).round() as u128;
    let (asr_rtf, total_rtf) = report.rtfs(audio_ms);
    let eer = if report.eer < 0.0 {
        "n/a".to_string()
    } else {
        format!("{:.2}", report.eer)
    };
    let rss = report
        .peak_rss_mb
        .map(|mb| format!("{mb:.0}"))
        .unwrap_or_else(|| "unavailable".to_string());
    format!(
        "{}: audio_s={:.2} asr_wall_s={:.2} asr_rtf={:.2} total_wall_s={:.2} total_rtf={:.2} wer={:.2} der={:.2} eer={} spk_overlap_pct={:.1} peak_rss_mb={}",
        report.lang,
        report.audio_s,
        report.asr_wall_s,
        asr_rtf,
        report.total_wall_s,
        total_rtf,
        report.wer,
        report.der,
        eer,
        report.overlap * 100.0,
        rss
    )
}

fn utterances_for(lang: &str) -> [&'static str; 6] {
    match lang {
        "en" => [
            "Good morning team, let us review the quarterly budget and hiring plan.",
            "The engineering budget is on track, but we need two more testers.",
            "I will ask recruiting to prioritize the automation role this week.",
            "Meanwhile, my team can run the nightly regression suite manually.",
            "Please send the updated schedule before Friday so we can approve it.",
            "Sure, I will share the draft calendar right after this meeting.",
        ],
        "fr" => [
            "Bonjour l'équipe, passons en revue le budget du trimestre et les recrutements.",
            "Le budget technique est respecté, mais il nous faut deux testeurs de plus.",
            "Je vais demander aux recruteurs de prioriser ce poste cette semaine.",
            "En attendant, mon équipe peut lancer les tests de non-régression chaque nuit.",
            "Envoyez-moi le planning mis à jour avant vendredi pour validation finale.",
            "Très bien, je partagerai le calendrier juste après la réunion.",
        ],
        other => panic!("unsupported bench language: {other}"),
    }
}

fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

pub(crate) fn crate_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

pub(crate) fn models_missing() -> bool {
    let models = crate_root().join("tools").join("models");
    !(models.join("pyannote-segmentation-3-0.onnx").is_file()
        && models.join("3dspeaker_campplus_en.onnx").is_file()
        && models.join("onnxruntime.dll").is_file())
}

pub(crate) fn run_output_bounded(mut cmd: Command, timeout: Duration, label: &str) -> Output {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("failed to spawn {label}: {e}"));
    wait_bounded(&mut child, timeout, label, || {}).unwrap_or_else(|e| panic!("{e}"));
    child
        .wait_with_output()
        .unwrap_or_else(|e| panic!("failed to read {label} output: {e}"))
}

fn probe_voices() -> Vec<VoiceInfo> {
    let script = "Add-Type -AssemblyName System.Speech; \
                  $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
                  $s.GetInstalledVoices() | ForEach-Object { $_.VoiceInfo.Name + '|' + $_.VoiceInfo.Culture.Name }; \
                  $s.Dispose()";
    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-Command", script]);
    let output = run_output_bounded(cmd, SAPI_TIMEOUT, "SAPI voice probe");
    assert!(
        output.status.success(),
        "voice probe failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    parse_installed_voices(&String::from_utf8_lossy(&output.stdout))
}

fn synth_turn(persona: &VoicePersona, lang: &str, text: &str, wav: &Path) {
    let sign = if persona.pitch_percent >= 0 { "+" } else { "" };
    let ssml = format!(
        "<speak version=\"1.0\" xmlns=\"http://www.w3.org/2001/10/synthesis\" xml:lang=\"{lang}\"><prosody pitch=\"{sign}{}%\">{}</prosody></speak>",
        persona.pitch_percent,
        xml_escape(text)
    );
    let script = format!(
        "Add-Type -AssemblyName System.Speech; \
         $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
         $s.SelectVoice({}); \
         $s.SetOutputToWaveFile({}); \
         $s.SpeakSsml({}); \
         $s.Dispose()",
        ps_quote(&persona.name),
        ps_quote(&wav.to_string_lossy()),
        ps_quote(&ssml)
    );
    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-Command", &script]);
    let output = run_output_bounded(cmd, SAPI_TIMEOUT, "SAPI synthesis");
    assert!(
        output.status.success(),
        "SAPI synth failed for {}: {}",
        persona.name,
        String::from_utf8_lossy(&output.stderr)
    );
}

fn ffmpeg_convert(input: &Path, output_args: &[&str], output: &Path) {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-nostdin", "-y", "-v", "error", "-i"])
        .arg(input)
        .args(output_args)
        .arg(output);
    let out = run_output_bounded(cmd, FFMPEG_TIMEOUT, "ffmpeg");
    assert!(
        out.status.success(),
        "ffmpeg failed on {}: {}",
        input.display(),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn read_mono_i16(path: &Path) -> Vec<i16> {
    let mut reader = hound::WavReader::open(path).expect("open wav");
    reader
        .samples::<i16>()
        .map(|s| s.expect("read sample"))
        .collect()
}

fn write_mono_i16(path: &Path, samples: &[i16]) {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: SAMPLE_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec).expect("create wav");
    for &s in samples {
        writer.write_sample(s).expect("write sample");
    }
    writer.finalize().expect("finalize wav");
}

fn write_meta(dir: &Path, audio_s: f64) {
    let meta = serde_json::json!({
        "app": "wettek-bench",
        "started_at": "2026-12-10T12:00:00+00:00",
        "stopped_at": "2026-12-10T12:00:30+00:00",
        "paused_s": 0.0,
        "tracks": [["system", {
            "file": "system.opus",
            "device": "sapi",
            "duration_s": audio_s,
            "bytes": 1,
            "sample_rate": SAMPLE_RATE,
            "bitrate_bps": 32000,
            "dropped_chunks": 0,
            "start_offset_ms": 0
        }]]
    });
    fs::write(
        dir.join("meta.json"),
        serde_json::to_string_pretty(&meta).expect("meta json"),
    )
    .expect("write meta.json");
}

fn prepare_session(dir: &Path, clip_opus: &Path, audio_s: f64) {
    if dir.exists() {
        fs::remove_dir_all(dir).expect("clean session dir");
    }
    fs::create_dir_all(dir).expect("create session dir");
    fs::copy(clip_opus, dir.join("system.opus")).expect("copy clip.opus");
    write_meta(dir, audio_s);
}

fn build_clip(lang: &str, personas: &(VoicePersona, VoicePersona), out_dir: &Path) -> GroundTruth {
    fs::create_dir_all(out_dir).expect("create bench dir");
    let texts = utterances_for(lang);
    let mut turn_samples = Vec::with_capacity(texts.len());
    for (i, text) in texts.iter().enumerate() {
        let persona = if i % 2 == 0 { &personas.0 } else { &personas.1 };
        let raw_wav = out_dir.join(format!("turn_{i}.raw.wav"));
        let pcm_wav = out_dir.join(format!("turn_{i}.pcm.wav"));
        synth_turn(persona, lang, text, &raw_wav);
        ffmpeg_convert(
            &raw_wav,
            &["-ac", "1", "-ar", "48000", "-c:a", "pcm_s16le"],
            &pcm_wav,
        );
        turn_samples.push(read_mono_i16(&pcm_wav));
        fs::remove_file(&raw_wav).ok();
        fs::remove_file(&pcm_wav).ok();
    }
    let (samples, spans) = concat_turns(&turn_samples, SAMPLE_RATE, GAP_S);
    let clip_wav = out_dir.join("clip.wav");
    let clip_opus = out_dir.join("clip.opus");
    write_mono_i16(&clip_wav, &samples);
    ffmpeg_convert(
        &clip_wav,
        &["-ac", "1", "-ar", "48000", "-c:a", "libopus", "-b:a", "32k"],
        &clip_opus,
    );
    fs::remove_file(&clip_wav).ok();
    let turns = texts
        .iter()
        .enumerate()
        .map(|(i, text)| GroundTruthTurn {
            start: spans[i].0,
            end: spans[i].1,
            speaker: i % 2,
            text: (*text).to_string(),
        })
        .collect();
    GroundTruth {
        lang: lang.to_string(),
        audio_s: samples.len() as f64 / SAMPLE_RATE as f64,
        turns,
    }
}

#[cfg(windows)]
fn process_working_set(pid: u32) -> Option<u64> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

    if pid == 0 {
        return None;
    }
    // SAFETY: handle checked against 0/INVALID_HANDLE_VALUE before use and always closed; PROCESS_MEMORY_COUNTERS zeroed with cb set per API.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle == 0 || handle == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut counters: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let ok = GetProcessMemoryInfo(handle, &mut counters, counters.cb);
        CloseHandle(handle);
        if ok == 0 {
            return None;
        }
        Some(counters.WorkingSetSize as u64)
    }
}

#[cfg(not(windows))]
fn process_working_set(_pid: u32) -> Option<u64> {
    None
}

#[cfg(windows)]
fn direct_child_pids(parent_pid: u32) -> Vec<u32> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    if parent_pid == 0 {
        return Vec::new();
    }
    let mut pids = Vec::new();
    // SAFETY: snapshot handle checked against 0/INVALID_HANDLE_VALUE before use and always closed; PROCESSENTRY32W zeroed with dwSize set per API.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == 0 || snap == INVALID_HANDLE_VALUE {
            return pids;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                if entry.th32ParentProcessID == parent_pid && entry.th32ProcessID != 0 {
                    pids.push(entry.th32ProcessID);
                }
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    pids
}

#[cfg(not(windows))]
fn direct_child_pids(_parent_pid: u32) -> Vec<u32> {
    Vec::new()
}

#[cfg(windows)]
fn terminate_pid(pid: u32) {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, TerminateProcess, PROCESS_TERMINATE,
    };

    // SAFETY: handle checked against 0/INVALID_HANDLE_VALUE before use and always closed.
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if handle != 0 && handle != INVALID_HANDLE_VALUE {
            TerminateProcess(handle, 1);
            CloseHandle(handle);
        }
    }
}

#[cfg(not(windows))]
fn terminate_pid(_pid: u32) {}

fn terminate_tree(child: &mut Child) {
    for pid in direct_child_pids(child.id()) {
        terminate_pid(pid);
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn sum_rss(root: Option<u64>, children: &[Option<u64>]) -> Option<u64> {
    if root.is_none() && children.iter().all(Option::is_none) {
        return None;
    }
    let child_sum: u64 = children.iter().flatten().sum();
    Some(root.unwrap_or(0).saturating_add(child_sum))
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct PeakRss {
    peak_bytes: Option<u64>,
}

impl PeakRss {
    fn record(&mut self, bytes: Option<u64>) {
        if let Some(b) = bytes {
            self.peak_bytes = Some(self.peak_bytes.map_or(b, |p| p.max(b)));
        }
    }

    fn peak_mb(&self) -> Option<f64> {
        self.peak_bytes.map(|b| b as f64 / (1024.0 * 1024.0))
    }
}

fn sample_tree_rss(root_pid: u32) -> Option<u64> {
    let root = process_working_set(root_pid);
    let children: Vec<Option<u64>> = direct_child_pids(root_pid)
        .into_iter()
        .map(process_working_set)
        .collect();
    sum_rss(root, &children)
}

fn wait_bounded(
    child: &mut Child,
    timeout: Duration,
    label: &str,
    mut on_poll: impl FnMut(),
) -> Result<ExitStatus, String> {
    let deadline = Instant::now() + timeout;
    loop {
        on_poll();
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => {}
            Err(err) => return Err(format!("failed to poll {label}: {err}")),
        }
        let now = Instant::now();
        if now >= deadline {
            terminate_tree(child);
            return Err(format!("{label} timed out after {timeout:?}"));
        }
        std::thread::sleep(POLL_INTERVAL.min(deadline.saturating_duration_since(now)));
    }
}

pub(crate) fn run_cli(dir: &Path, diarize: bool) -> (Duration, Option<f64>) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_WettekNotes"));
    cmd.current_dir(crate_root())
        .env("PYTHONIOENCODING", "utf-8")
        .arg("--transcribe")
        .arg(dir)
        .arg("--model")
        .arg("small")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let (timeout, label) = if diarize {
        (DIAR_TIMEOUT, "diarized wettek run")
    } else {
        cmd.arg("--no-diarize");
        (ASR_TIMEOUT, "asr-only wettek run")
    };
    let t0 = Instant::now();
    let mut child = cmd.spawn().expect("spawn wettek");
    let pid = child.id();
    let mut peak = PeakRss::default();
    let status = wait_bounded(&mut child, timeout, label, || {
        peak.record(sample_tree_rss(pid));
    })
    .unwrap_or_else(|e| panic!("{e} in {}", dir.display()));
    let wall = t0.elapsed();
    assert!(status.success(), "{label} failed in {}", dir.display());
    let peak_rss_mb = peak.peak_mb();
    if peak_rss_mb.is_none() {
        eprintln!("rss=unavailable");
    }
    (wall, peak_rss_mb)
}

fn bench_language(lang: &'static str, personas: &(VoicePersona, VoicePersona)) -> BenchReport {
    let root = crate_root()
        .join(".pi")
        .join("artifacts")
        .join("bench")
        .join(lang);
    let gt = build_clip(lang, personas, &root);
    let gt_json = serde_json::to_string_pretty(&gt).expect("ground truth json");
    fs::write(root.join("ground_truth.json"), gt_json).expect("write ground_truth.json");

    let audio_ms = (gt.audio_s * 1000.0).round() as u128;
    let asr_dir = root.join("asr");
    prepare_session(&asr_dir, &root.join("clip.opus"), gt.audio_s);
    let (asr_wall, _) = run_cli(&asr_dir, false);
    let asr_transcript =
        fs::read_to_string(asr_dir.join("transcript.json")).expect("read asr transcript.json");
    let hyp_text = transcript_text(&asr_transcript).expect("parse asr transcript");
    let wer_score = wer(&gt.reference_text(), &hyp_text);

    let diar_dir = root.join("diar");
    prepare_session(&diar_dir, &root.join("clip.opus"), gt.audio_s);
    let (total_wall, peak_rss_mb) = run_cli(&diar_dir, true);
    let spans_json =
        fs::read_to_string(diar_dir.join("spans.json")).expect("read diar spans.json");
    let hyp_spans = diarization_spans(&spans_json).expect("parse diar spans");
    let der = compute_der(&gt.reference_spans(), &hyp_spans, 0.25).der();
    let (matched_ms, total_ms) = best_speaker_agreement(&gt.reference_spans(), &hyp_spans);
    let overlap = overlap_fraction(matched_ms, total_ms);

    let report = BenchReport {
        lang,
        audio_s: gt.audio_s,
        asr_wall_s: asr_wall.as_secs_f64(),
        total_wall_s: total_wall.as_secs_f64(),
        wer: wer_score,
        der,
        eer: -1.0,
        overlap,
        peak_rss_mb,
    };
    report.verify_and_print(audio_ms);
    report
}

#[test]
#[ignore]
fn bench_local_models_en_fr() {
    if models_missing() {
        eprintln!("diarization models missing (tools/get-models.ps1), skipping");
        return;
    }
    let voices = probe_voices();
    let en = select_personas(
        &voices,
        "en",
        ["Microsoft David Desktop", "Microsoft Zira Desktop"],
    )
    .expect("no English SAPI voices installed");
    bench_language("en", &en);

    match select_personas(
        &voices,
        "fr",
        ["Microsoft Hortense Desktop", "Microsoft Julie Desktop"],
    ) {
        Some(fr) => {
            bench_language("fr", &fr);
        }
        None => println!("SKIP fr: no FR SAPI voice"),
    }
}

mod tests {
    use super::*;

    fn voice(name: &str, culture: &str) -> VoiceInfo {
        VoiceInfo {
            name: name.to_string(),
            culture: culture.to_string(),
        }
    }

    #[test]
    fn parses_installed_voices_and_ignores_blank_lines() {
        let raw = "Microsoft David Desktop|en-US\r\n\r\nMicrosoft Hortense Desktop|fr-FR\n";
        assert_eq!(
            parse_installed_voices(raw),
            vec![
                voice("Microsoft David Desktop", "en-US"),
                voice("Microsoft Hortense Desktop", "fr-FR"),
            ]
        );
    }

    #[test]
    fn prefers_requested_english_pair_with_neutral_pitch() {
        let voices = vec![
            voice("Microsoft Zira Desktop", "en-US"),
            voice("Microsoft David Desktop", "en-US"),
            voice("Microsoft Hortense Desktop", "fr-FR"),
        ];
        let pair = select_personas(&voices, "en", [
            "Microsoft David Desktop",
            "Microsoft Zira Desktop",
        ])
        .expect("en pair");
        assert_eq!(
            pair,
            (
                VoicePersona {
                    name: "Microsoft David Desktop".into(),
                    pitch_percent: 0,
                },
                VoicePersona {
                    name: "Microsoft Zira Desktop".into(),
                    pitch_percent: 0,
                },
            )
        );
    }

    #[test]
    fn falls_back_to_first_two_regional_voices_when_preferred_missing() {
        let voices = vec![
            voice("Microsoft Denise Desktop", "fr-FR"),
            voice("Microsoft Jean Desktop", "fr-FR"),
        ];
        let pair = select_personas(&voices, "fr", [
            "Microsoft Hortense Desktop",
            "Microsoft Julie Desktop",
        ])
        .expect("fr pair");
        assert_eq!(pair.0.name, "Microsoft Denise Desktop");
        assert_eq!(pair.1.name, "Microsoft Jean Desktop");
        assert_eq!(pair.0.pitch_percent, 0);
        assert_eq!(pair.1.pitch_percent, 0);
    }

    #[test]
    fn single_voice_uses_pitch_shifted_personas_and_missing_returns_none() {
        let voices = vec![voice("Microsoft Hortense Desktop", "fr-FR")];
        let pair = select_personas(&voices, "fr", [
            "Microsoft Hortense Desktop",
            "Microsoft Julie Desktop",
        ])
        .expect("single fr voice");
        assert_eq!(pair.0.name, "Microsoft Hortense Desktop");
        assert_eq!(pair.1.name, "Microsoft Hortense Desktop");
        assert_ne!(pair.0.pitch_percent, pair.1.pitch_percent);
        assert!(select_personas(&voices, "de", ["A", "B"]).is_none());
    }

    #[test]
    fn concat_turns_inserts_exact_gap_and_tracks_spans() {
        let turns = vec![vec![1, 2, 3], vec![4, 5]];
        let (samples, spans) = concat_turns(&turns, 10, 0.2);
        assert_eq!(samples, vec![1, 2, 3, 0, 0, 4, 5]);
        assert_eq!(spans, vec![(0.0, 0.3), (0.5, 0.7)]);
        let (empty, empty_spans) = concat_turns(&[], 10, 0.2);
        assert!(empty.is_empty());
        assert!(empty_spans.is_empty());
    }

    #[test]
    fn ground_truth_roundtrips_and_exposes_reference_text_and_spans() {
        let gt = GroundTruth {
            lang: "fr".into(),
            audio_s: 4.0,
            turns: vec![
                GroundTruthTurn {
                    start: 0.0,
                    end: 1.5,
                    speaker: 0,
                    text: "Bonjour l'équipe.".into(),
                },
                GroundTruthTurn {
                    start: 2.3,
                    end: 4.0,
                    speaker: 1,
                    text: "Résumé approuvé.".into(),
                },
            ],
        };
        assert_eq!(gt.reference_text(), "Bonjour l'équipe. Résumé approuvé.");
        assert_eq!(gt.reference_spans(), vec![(0.0, 1.5, 0), (2.3, 4.0, 1)]);
        let json = serde_json::to_string(&gt).expect("serialize");
        let back: GroundTruth = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, gt);
    }

    #[test]
    fn extracts_hypothesis_text_and_diarization_clusters() {
        let transcript = r#"{"session":"s","model":"small","utterances":[
            {"start":0.0,"end":1.2,"speaker":"Them","text":"Hello team","words":[]},
            {"start":2.0,"end":3.0,"speaker":"Them","text":"budget approved","words":[]}
        ]}"#;
        assert_eq!(
            transcript_text(transcript).expect("text"),
            "Hello team budget approved"
        );
        assert!(transcript_text("not json").is_err());

        let spans = r#"{"spans":[
            {"start":0.0,"end":1.2,"speaker":3},
            {"start":2.0,"end":3.0,"speaker":7}
        ],"clusters":{"3":"Speaker 1","7":"Speaker 2"}}"#;
        assert_eq!(
            diarization_spans(spans).expect("spans"),
            vec![(0.0, 1.2, 3), (2.0, 3.0, 7)]
        );
        assert!(diarization_spans("{}").is_err());
    }

    #[test]
    fn overlap_fraction_handles_zero_total() {
        assert_eq!(overlap_fraction(750, 1000), 0.75);
        assert_eq!(overlap_fraction(0, 0), 0.0);
    }

    #[test]
    fn summary_line_formats_metrics_and_unavailable_rss() {
        let report = BenchReport {
            lang: "en",
            audio_s: 30.0,
            asr_wall_s: 6.0,
            total_wall_s: 9.0,
            wer: 0.05,
            der: 0.12,
            eer: -1.0,
            overlap: 0.92,
            peak_rss_mb: Some(512.4),
        };
        assert_eq!(
            format_summary(&report),
            "en: audio_s=30.00 asr_wall_s=6.00 asr_rtf=0.20 total_wall_s=9.00 total_rtf=0.30 wer=0.05 der=0.12 eer=n/a spk_overlap_pct=92.0 peak_rss_mb=512"
        );
        let measured_eer = BenchReport {
            eer: 0.08,
            ..report
        };
        let line = format_summary(&measured_eer);
        assert!(line.contains("eer=0.08"), "{line}");
        let no_rss = BenchReport {
            lang: "fr",
            audio_s: 28.0,
            peak_rss_mb: None,
            ..report
        };
        let line = format_summary(&no_rss);
        assert!(line.contains("peak_rss_mb=unavailable"), "{line}");
    }

    #[test]
    fn der_computes_collar_025_from_ground_truth_and_spans_json() {
        let gt = GroundTruth {
            lang: "en".into(),
            audio_s: 4.0,
            turns: vec![
                GroundTruthTurn {
                    start: 0.0,
                    end: 2.0,
                    speaker: 0,
                    text: "first".into(),
                },
                GroundTruthTurn {
                    start: 2.0,
                    end: 4.0,
                    speaker: 1,
                    text: "second".into(),
                },
            ],
        };
        let spans_json = r#"{"spans":[
            {"start":0.0,"end":1.5,"speaker":4},
            {"start":2.5,"end":4.0,"speaker":9}
        ],"clusters":{"4":"Speaker 1","9":"Speaker 2"}}"#;
        let hyps = diarization_spans(spans_json).expect("spans");
        let d = compute_der(&gt.reference_spans(), &hyps, 0.25);
        assert_eq!(d.miss, 0.4);
        assert_eq!(d.confusion, 0.0);
        assert!((d.der() - 0.4 / 2.8).abs() < 1e-9, "{d:?}");
        assert_eq!(d.total_speech, 2.8);

        let merged_json = r#"{"spans":[{"start":0.0,"end":4.0,"speaker":4}],"clusters":{"4":"Speaker 1"}}"#;
        let merged = diarization_spans(merged_json).expect("merged spans");
        let confused = compute_der(&gt.reference_spans(), &merged, 0.25);
        assert!(confused.confusion > 0.0, "{confused:?}");
        assert!(confused.der() > 0.0);
    }

    #[test]
    fn report_validation_enforces_wer_gate_for_both_en_and_fr() {
        let base = BenchReport {
            lang: "en",
            audio_s: 30.0,
            asr_wall_s: 6.0,
            total_wall_s: 9.0,
            wer: 0.35,
            der: 0.10,
            eer: -1.0,
            overlap: 0.5,
            peak_rss_mb: None,
        };
        assert!(base.validate(30_000).is_ok());
        assert!(
            BenchReport {
                wer: 0.36,
                ..base
            }
            .validate(30_000)
            .is_err()
        );

        let fr = BenchReport {
            lang: "fr",
            overlap: 0.43,
            ..base
        };
        assert!(fr.validate(30_000).is_ok());
        let fr_high_wer = BenchReport {
            wer: 0.36,
            ..fr
        };
        let err = fr_high_wer
            .validate(30_000)
            .expect_err("FR WER above 0.35 must fail");
        assert!(err.contains("FR WER"), "unexpected error: {err}");
    }

    #[test]
    fn report_rtfs_computes_both_ratios_from_shared_helper() {
        let report = BenchReport {
            lang: "en",
            audio_s: 30.0,
            asr_wall_s: 6.0,
            total_wall_s: 9.0,
            wer: 0.05,
            der: 0.12,
            eer: -1.0,
            overlap: 0.92,
            peak_rss_mb: Some(512.4),
        };
        assert_eq!(report.rtfs(30_000), (0.2, 0.3));
        assert_eq!(report.rtfs(0), (0.0, 0.0));
    }

    #[test]
    fn crate_root_resolves_manifest_dir() {
        assert_eq!(crate_root(), Path::new(env!("CARGO_MANIFEST_DIR")));
        assert!(crate_root().join("Cargo.toml").is_file());
    }

    #[test]
    fn sum_rss_combines_parent_and_child_working_sets() {
        assert_eq!(sum_rss(None, &[]), None);
        assert_eq!(sum_rss(None, &[None]), None);
        assert_eq!(sum_rss(Some(100), &[None, Some(200), Some(300)]), Some(600));
        assert_eq!(sum_rss(None, &[Some(200)]), Some(200));
    }

    #[test]
    fn peak_rss_keeps_high_water_mark_and_handles_unavailable() {
        let mut peak = PeakRss::default();
        assert_eq!(peak.peak_mb(), None);
        peak.record(None);
        assert_eq!(peak.peak_mb(), None);
        peak.record(Some(100 * 1024 * 1024));
        peak.record(Some(768 * 1024 * 1024));
        peak.record(Some(300 * 1024 * 1024));
        peak.record(None);
        assert_eq!(peak.peak_mb(), Some(768.0));
    }

    #[cfg(windows)]
    #[test]
    fn process_working_set_reads_live_process_and_rejects_missing_pid() {
        let own = process_working_set(std::process::id()).expect("own working set");
        assert!(own > 0);
        assert_eq!(process_working_set(u32::MAX), None);
    }

    #[cfg(windows)]
    #[test]
    fn direct_child_pids_discovers_spawned_child() {
        assert!(direct_child_pids(u32::MAX).is_empty());
        let mut child = Command::new("cmd")
            .args(["/c", "ping -n 4 127.0.0.1 >nul"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn cmd");
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut found = Vec::new();
        while Instant::now() < deadline {
            found = direct_child_pids(child.id());
            if !found.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        terminate_tree(&mut child);
        assert!(!found.is_empty(), "expected cmd child process in snapshot");
    }

    #[cfg(windows)]
    #[test]
    fn wait_bounded_returns_fast_status_and_kills_on_timeout() {
        let mut fast = Command::new("cmd")
            .args(["/c", "exit 0"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn fast cmd");
        let status = wait_bounded(&mut fast, Duration::from_secs(5), "fast cmd", || {})
            .expect("fast cmd succeeds");
        assert!(status.success());

        let mut slow = Command::new("cmd")
            .args(["/c", "ping -n 5 127.0.0.1 >nul"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn slow cmd");
        let t0 = Instant::now();
        let err = wait_bounded(&mut slow, Duration::from_millis(150), "slow cmd", || {})
            .expect_err("slow cmd must time out");
        assert!(err.contains("slow cmd timed out"), "unexpected error: {err}");
        assert!(t0.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn report_validation_enforces_rtf_bounds_and_language_overlap() {
        let base = BenchReport {
            lang: "en",
            audio_s: 30.0,
            asr_wall_s: 6.0,
            total_wall_s: 9.0,
            wer: 0.05,
            der: 0.10,
            eer: -1.0,
            overlap: 0.5,
            peak_rss_mb: None,
        };
        assert!(base.validate(30_000).is_ok());
        assert!(
            BenchReport {
                overlap: 0.49,
                ..base
            }
            .validate(30_000)
            .is_err()
        );

        let fr = BenchReport {
            lang: "fr",
            overlap: 0.433,
            ..base
        };
        assert!(fr.validate(30_000).is_ok());
        assert!(
            BenchReport {
                overlap: 0.25,
                ..fr
            }
            .validate(30_000)
            .is_ok()
        );
        assert!(
            BenchReport {
                overlap: 0.24,
                ..fr
            }
            .validate(30_000)
            .is_err()
        );

        for (asr_wall_s, total_wall_s) in [
            (0.0, 9.0),
            (6.0, 0.0),
            (150.0, 9.0),
            (6.0, 150.0),
            (151.0, 9.0),
            (6.0, 151.0),
        ] {
            let report = BenchReport {
                asr_wall_s,
                total_wall_s,
                ..fr
            };
            assert!(
                report.validate(30_000).is_err(),
                "expected RTF rejection for {report:?}"
            );
        }

        let near_upper = BenchReport {
            asr_wall_s: 149.9,
            total_wall_s: 149.9,
            ..fr
        };
        assert!(near_upper.validate(30_000).is_ok());
    }

    #[test]
    fn report_validation_enforces_der_and_eer_bounds() {
        let base = BenchReport {
            lang: "en",
            audio_s: 30.0,
            asr_wall_s: 6.0,
            total_wall_s: 9.0,
            wer: 0.05,
            der: 0.0,
            eer: -1.0,
            overlap: 0.92,
            peak_rss_mb: None,
        };
        assert!(base.validate(30_000).is_ok());
        for der in [-0.01, f64::NAN, f64::INFINITY] {
            assert!(
                BenchReport { der, ..base }.validate(30_000).is_err(),
                "expected DER rejection for {der}"
            );
        }
        for eer in [-1.0, 0.0, 0.5, 1.0] {
            assert!(BenchReport { eer, ..base }.validate(30_000).is_ok());
        }
        for eer in [-1.01, -0.5, 1.01, f64::NAN] {
            assert!(
                BenchReport { eer, ..base }.validate(30_000).is_err(),
                "expected EER rejection for {eer}"
            );
        }
    }
}
