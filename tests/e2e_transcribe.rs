//! End-to-end: synthesize two voices (SAPI), build a fake two-track session,
//! run the real CLI. Needs Python + faster-whisper + ffmpeg. Ignored by default.
//! Run: cargo test --test e2e_transcribe -- --ignored --nocapture

use std::fs;
use std::path::Path;
use std::process::Command;

fn ps(cmd: &str) {
    let status = Command::new("powershell").args(["-Command", cmd]).status().expect("powershell");
    assert!(status.success(), "powershell failed: {cmd}");
}

fn synth(voice: &str, text: &str, out: &Path) {
    let cmd = format!(
        "Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
         $s.SelectVoice('{voice}'); $s.SetOutputToWaveFile('{}'); $s.Speak('{text}'); $s.Dispose()",
        out.display()
    );
    ps(&cmd);
}

fn to_opus(wav: &Path, opus: &Path) {
    let status = Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-i"])
        .arg(wav)
        .args(["-ac", "1", "-ar", "48000", "-c:a", "libopus", "-b:a", "32k"])
        .arg(opus)
        .status()
        .expect("ffmpeg");
    assert!(status.success());
}

fn models_missing() -> bool {
    !(Path::new("tools/models/pyannote-segmentation-3-0.onnx").is_file()
        && Path::new("tools/models/3dspeaker_campplus_en.onnx").is_file()
        && Path::new("tools/models/onnxruntime.dll").is_file())
}

#[test]
#[ignore]
fn diarizes_two_speakers_in_system_track() {
    if models_missing() {
        eprintln!("diarization models missing (tools/get-models.ps1), skipping");
        return;
    }
    let root = std::env::temp_dir().join(format!("wettek-e2e-dia-{}", std::process::id()));
    let dir = root.join("2026-12-04_13-00-00");
    fs::create_dir_all(&dir).unwrap();

    // System track: Zira, then David, then Zira (one continuous file).
    let sys_wav = root.join("sys.wav");
    let script = format!(
        "Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
         $s.SetOutputToWaveFile('{}'); \
         $s.SelectVoice('Microsoft Zira Desktop'); $s.Speak('First speaker talking now about the quarterly results and the roadmap.'); \
         $s.SelectVoice('Microsoft David Desktop'); $s.Speak('Second speaker here, I disagree with the timeline and want more testing.'); \
         $s.SelectVoice('Microsoft Zira Desktop'); $s.Speak('Fair point, let us schedule a follow up review next week.'); $s.Dispose()",
        sys_wav.display()
    );
    ps(&script);
    to_opus(&sys_wav, &dir.join("system.opus"));
    to_opus(&sys_wav, &dir.join("mic.opus")); // content irrelevant here
    fs::write(
        dir.join("meta.json"),
        r#"{"app":"wettek-test","started_at":"2026-12-04T13:00:00+00:00","stopped_at":"2026-12-04T13:00:30+00:00","paused_s":0.0,
            "tracks":[["system",{"file":"system.opus","device":"sapi","duration_s":20.0,"bytes":1,"sample_rate":48000,"bitrate_bps":48000,"dropped_chunks":0,"start_offset_ms":0}]]}"#,
    )
    .unwrap();

    let status = Command::new(env!("CARGO_BIN_EXE_wettek"))
        .arg("--transcribe")
        .arg(&dir)
        .arg("--model")
        .arg("small")
        .status()
        .expect("run wettek");
    assert!(status.success());

    let md = fs::read_to_string(dir.join("transcript.md")).unwrap();
    assert!(md.contains("Speaker 1"), "no Speaker 1:\n{md}");
    assert!(md.contains("Speaker 2"), "no Speaker 2:\n{md}");
    fs::remove_dir_all(&root).ok();
}

#[test]
#[ignore]
fn transcribe_two_track_session() {
    let root = std::env::temp_dir().join(format!("wettek-e2e-{}", std::process::id()));
    let dir = root.join("2026-12-04_12-00-00");
    fs::create_dir_all(&dir).unwrap();

    let mic_wav = root.join("mic.wav");
    let sys_wav = root.join("sys.wav");
    synth(
        "Microsoft Zira Desktop",
        "Hello team, this is the weekly sync. I will send the report tomorrow.",
        &mic_wav,
    );
    synth(
        "Microsoft David Desktop",
        "Thanks. The deployment is finished and the client approved it.",
        &sys_wav,
    );
    to_opus(&mic_wav, &dir.join("mic.opus"));
    to_opus(&sys_wav, &dir.join("system.opus"));
    fs::write(
        dir.join("meta.json"),
        r#"{"app":"wettek-test","started_at":"2026-12-04T12:00:00+00:00","stopped_at":"2026-12-04T12:00:20+00:00","paused_s":0.0,
            "tracks":[["mic",{"file":"mic.opus","device":"sapi","duration_s":7.0,"bytes":1,"sample_rate":48000,"bitrate_bps":32000,"dropped_chunks":0,"start_offset_ms":0}],
                      ["system",{"file":"system.opus","device":"sapi","duration_s":7.0,"bytes":1,"sample_rate":48000,"bitrate_bps":32000,"dropped_chunks":0,"start_offset_ms":200}]]}"#,
    )
    .unwrap();

    // --no-diarize: this test covers the Me/Them merge contract; speaker
    // labels have their own test above.
    let status = Command::new(env!("CARGO_BIN_EXE_wettek"))
        .arg("--transcribe")
        .arg(&dir)
        .arg("--model")
        .arg("small")
        .arg("--no-diarize")
        .status()
        .expect("run wettek");
    assert!(status.success());

    let md = fs::read_to_string(dir.join("transcript.md")).unwrap();
    let lower = md.to_lowercase();
    assert!(lower.contains("**[") && lower.contains("] me:**"), "no Me line:\n{md}");
    assert!(lower.contains("] them:**"), "no Them line:\n{md}");
    assert!(lower.contains("report"), "mic content missing:\n{md}");
    assert!(lower.contains("deployment"), "system content missing:\n{md}");

    fs::remove_dir_all(&root).ok();
}
