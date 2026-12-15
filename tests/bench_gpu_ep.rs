#[path = "../src/bench.rs"]
mod bench;

#[path = "bench_corpora.rs"]
mod corpora_h;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use corpora_h::harness::bench::{compute_der, rtf, wer};
use corpora_h::harness::{
    FFMPEG_TIMEOUT, SAMPLE_RATE, crate_root, diarization_spans, run_output_bounded, transcript_text,
};
use corpora_h::{Corpus, DER_COLLAR_S};

fn wav_duration_s(path: &Path) -> f64 {
    let reader = hound::WavReader::open(path).expect("open wav");
    reader.len() as f64 / f64::from(reader.spec().sample_rate)
}
use serde::Serialize;

#[derive(Debug, Serialize)]
struct EpRun {
    ep: String,
    corpus: String,
    audio_s: f64,
    asr_wall_s: f64,
    asr_rtf: f64,
    total_wall_s: f64,
    total_rtf: f64,
    wer: f64,
    der: f64,
    peak_rss_mb: f64,
    hyp_text: String,
}

fn peak_rss_mb(pid: u32) -> f64 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ};
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid);
            if h == 0 {
                return 0.0;
            }
            let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            let ok = GetProcessMemoryInfo(h, &mut pmc, pmc.cb);
            CloseHandle(h);
            if ok != 0 {
                return pmc.PeakWorkingSetSize as f64 / (1024.0 * 1024.0);
            }
        }
    }
    0.0
}

fn prepare_session(dir: &Path, wav: &Path, audio_s: f64) {
    if dir.exists() {
        fs::remove_dir_all(dir).expect("clean spike session");
    }
    fs::create_dir_all(dir).expect("create spike session");
    let sys = dir.join("system.opus");
    let out = run_output_bounded(
        {
            let mut c = Command::new("ffmpeg");
            c.args(["-nostdin", "-y", "-v", "error", "-i"])
                .arg(wav)
                .args(["-ac", "1", "-ar", "48000", "-c:a", "libopus", "-b:a", "32k"])
                .arg(&sys);
            c
        },
        FFMPEG_TIMEOUT,
        "spike ffmpeg",
    );
    assert!(out.status.success(), "ffmpeg failed: {}", String::from_utf8_lossy(&out.stderr));
    fs::copy(&sys, dir.join("mic.opus")).expect("copy mic.opus");
    let bytes = fs::metadata(&sys).map(|m| m.len()).unwrap_or(1);
    let meta = serde_json::json!({
        "app": "wettek-gpu-spike",
        "started_at": "2026-12-11T12:00:00+00:00",
        "stopped_at": "2026-12-11T12:03:00+00:00",
        "paused_s": 0.0,
        "tracks": [["system", {
            "file": "system.opus",
            "device": "corpus",
            "duration_s": audio_s,
            "bytes": bytes,
            "sample_rate": SAMPLE_RATE,
            "bitrate_bps": 32000,
            "dropped_chunks": 0,
            "start_offset_ms": 0
        }]]
    });
    fs::write(dir.join("meta.json"), serde_json::to_string_pretty(&meta).unwrap()).unwrap();
}

fn run_ep(exe: &Path, session: &Path, ep: &str, ort_dir: Option<&Path>) -> (f64, f64) {
    let mut cmd = Command::new(exe);
    cmd.arg("--transcribe")
        .arg(session)
        .arg("--asr-engine")
        .arg("nemotron")
        .env("WETTEK_ASR_EP", ep)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = ort_dir {
        let dll = dir.join("onnxruntime.dll");
        let old_path = std::env::var("PATH").unwrap_or_default();
        cmd.env("WETTEK_ORT_DLL", &dll)
            .env("PATH", format!("{};{old_path}", dir.display()));
    }
    let t0 = Instant::now();
    let mut child = cmd.spawn().expect("spawn spike cli");
    let pid = child.id();
    let mut peak = 0.0f64;
    let status = loop {
        peak = peak.max(peak_rss_mb(pid));
        if let Some(s) = child.try_wait().expect("wait spike cli") {
            break s;
        }
        std::thread::sleep(Duration::from_millis(80));
    };
    let wall = t0.elapsed().as_secs_f64();
    if !status.success() {
        let out = child.wait_with_output().expect("read spike stderr");
        panic!("EP {ep} failed: {}", String::from_utf8_lossy(&out.stderr));
    }
    (wall, peak)
}

#[test]
#[ignore = "GPU EP spike: run sequentially with --release --features gpu-spike -- --ignored --nocapture"]
fn bench_gpu_ep_spike() {
    let root = crate_root();
    let exe = root.join("target").join("release").join("WettekNotes.exe");
    assert!(exe.is_file(), "build --release --features gpu-spike first");
    let corpora_root = root.join(".pi").join("artifacts").join("bench").join("corpora");
    let spike_root = root.join(".pi").join("artifacts").join("gpu-spike");
    let results_dir = spike_root.join("results");
    fs::create_dir_all(&results_dir).unwrap();

    let mut dirs: Vec<PathBuf> = fs::read_dir(&corpora_root)
        .expect("corpora dir")
        .filter_map(|e| e.ok().map(|x| x.path()))
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();

    let ort_cpu = root.join("tools").join("models");
    let ort_dml = spike_root.join("dml");
    let ort_ov = spike_root.join("ov");

    let mut all_runs: Vec<EpRun> = Vec::new();
    for (label, ep, ort_dir) in [
        ("cpu", "cpu", Some(ort_cpu.as_path())),
        ("dml", "directml", Some(ort_dml.as_path())),
        ("ov", "openvino", Some(ort_ov.as_path())),
    ] {
        for dir in &dirs {
            let name = dir.file_name().unwrap().to_string_lossy().into_owned();
            let gt_path = dir.join("ground_truth.json");
            let wav_path = dir.join("audio.wav");
            if !gt_path.is_file() || !wav_path.is_file() {
                continue;
            }
            let corpus = Corpus::from_json(&fs::read_to_string(&gt_path).unwrap()).unwrap();
            let audio_s = wav_duration_s(&wav_path);
            let audio_ms = (audio_s * 1000.0).round() as u128;

            let asr_sess = spike_root.join("runs").join(label).join(&name).join("asr");
            prepare_session(&asr_sess, &wav_path, audio_s);
            let (asr_wall, asr_rss) = run_ep(&exe, &asr_sess, ep, ort_dir);
            let asr_json = fs::read_to_string(asr_sess.join("transcript.json")).unwrap();
            let hyp_text = transcript_text(&asr_json).unwrap();
            let wer_score = wer(&corpus.text, &hyp_text);

            let full_sess = spike_root.join("runs").join(label).join(&name).join("full");
            prepare_session(&full_sess, &wav_path, audio_s);
            let (total_wall, full_rss) = run_ep(&exe, &full_sess, ep, ort_dir);
            let spans_json = fs::read_to_string(full_sess.join("spans.json")).unwrap();
            let hyp_spans = diarization_spans(&spans_json).unwrap();
            let refs = corpus.reference_spans();
            let der = compute_der(&refs, &hyp_spans, DER_COLLAR_S).der();

            let run = EpRun {
                ep: label.to_string(),
                corpus: name.clone(),
                audio_s,
                asr_wall_s: asr_wall,
                asr_rtf: rtf((asr_wall * 1000.0).round() as u128, audio_ms),
                total_wall_s: total_wall,
                total_rtf: rtf((total_wall * 1000.0).round() as u128, audio_ms),
                wer: wer_score,
                der,
                peak_rss_mb: asr_rss.max(full_rss),
                hyp_text,
            };
            println!(
                "SPIKE {label:4} {name:15} audio={audio_s:5.1}s  asr={asr_wall:5.2}s (RTF {:.3})  full={total_wall:5.2}s (RTF {:.3})  WER={:.1}%  DER={:.1}%  RSS={:.0}MB",
                run.asr_rtf, run.total_rtf, run.wer * 100.0, run.der * 100.0, run.peak_rss_mb
            );
            all_runs.push(run);
        }
    }

    let out = results_dir.join("all.json");
    fs::write(&out, serde_json::to_string_pretty(&all_runs).unwrap()).unwrap();
    println!("wrote {}", out.display());
}
