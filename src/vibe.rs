//! Import Vibe (thewh1teagle/vibe) sessions as first-class wettek sessions.
//!
//! Vibe layout (investigated 2026-12-04): `<root>/<Name>-<yyyymmdd-hhmmss>/`
//! with `audio.wav` (16 kHz mono PCM16, MIXED both sides) and
//! `transcript.vibe.json` `{name, createdAt, segments: [{start, stop, text,
//! speaker, words}], summary?}` — times in milliseconds, speaker = int id.
//!
//! Import = new session dir (timestamped from createdAt, titled with the Vibe
//! name), audio re-encoded to system.opus (48 kHz mono, our standard), Vibe's
//! own transcript converted to transcript.md/json (speaker ids -> "Speaker N"),
//! and summary -> summary.md. Sessions with empty segments import audio only.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::audio::{MonoResampler, OUT_RATE};
use crate::error::{Error, Result};
use crate::session::{SessionMeta, TrackKind, TrackMeta, write_meta};
use crate::transcript::{self, Utterance, Word};
use crate::writer::{OPUS_RATES, encode_samples_at};

#[derive(Debug, Deserialize)]
pub struct VibeTranscript {
    pub name: String,
    #[serde(rename = "createdAt")]
    pub created_at: String,
    #[serde(default)]
    pub segments: Vec<VibeSegment>,
    #[serde(default)]
    pub summary: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct VibeSegment {
    pub start: u64, // ms
    pub stop: u64,  // ms
    pub text: String,
    #[serde(default)]
    pub speaker: Option<i64>,
    #[serde(default)]
    pub words: Vec<VibeWord>,
}

#[derive(Debug, Deserialize)]
pub struct VibeWord {
    pub start: u64,
    pub stop: u64,
    pub text: String,
}

pub fn parse_vibe_json(json: &str) -> Result<VibeTranscript> {
    serde_json::from_str(json).map_err(|e| Error::Device(format!("bad vibe transcript: {e}")))
}

/// Vibe segments -> our utterances: ms -> s, speaker id n -> "Speaker {n+1}".
pub fn to_utterances(vt: &VibeTranscript) -> Vec<Utterance> {
    vt.segments
        .iter()
        .map(|s| Utterance {
            start: s.start as f64 / 1000.0,
            end: s.stop as f64 / 1000.0,
            speaker: match s.speaker {
                Some(n) if n >= 0 => format!("Speaker {}", n + 1),
                _ => "Them".to_string(),
            },
            text: s.text.trim().to_string(),
            words: s
                .words
                .iter()
                .map(|w| Word {
                    start: w.start as f64 / 1000.0,
                    end: w.stop as f64 / 1000.0,
                    word: w.text.clone(),
                    prob: 0.0,
                })
                .collect(),
        })
        .collect()
}

/// Session dirs under a Vibe root (dirs containing transcript.vibe.json).
pub fn scan_vibe_root(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(root) {
        for entry in rd.flatten() {
            let dir = entry.path();
            if dir.is_dir() && dir.join("transcript.vibe.json").is_file() {
                out.push(dir);
            }
        }
    }
    out.sort();
    out
}

/// True when a session imported from this Vibe recording already exists.
pub fn already_imported(out_root: &Path, created_at: &str) -> bool {
    crate::session::scan_sessions(out_root).iter().any(|s| {
        s.meta
            .as_ref()
            .map(|m| m.app == "vibe-import" && m.started_at == created_at)
            .unwrap_or(false)
    })
}

/// Import one Vibe session dir into `out_root` as a wettek session.
/// Returns Ok(None) when this recording was already imported (idempotent).
pub fn import_session(
    vibe_dir: &Path,
    out_root: &Path,
    log: &mut dyn FnMut(String),
) -> Result<Option<PathBuf>> {
    let vt = parse_vibe_json(&fs::read_to_string(vibe_dir.join("transcript.vibe.json"))?)?;
    if already_imported(out_root, &vt.created_at) {
        log(format!("skipping {} (already imported)", vt.name));
        return Ok(None);
    }

    // Session dir named from createdAt (falls back to now).
    let started = chrono::DateTime::parse_from_rfc3339(&vt.created_at)
        .map(|d| d.with_timezone(&chrono::Local))
        .unwrap_or_else(|_| chrono::Local::now());
    let base = started.format("%Y-%m-%d_%H-%M-%S").to_string();
    let mut dir = out_root.join(&base);
    let mut n = 1;
    while dir.exists() {
        dir = out_root.join(format!("{base}-vibe{n}"));
        n += 1;
    }
    fs::create_dir_all(&dir)?;

    // Audio: wav (any rate, mono/stereo) -> mono f32 -> 48 kHz -> system.opus.
    let wav_path = vibe_dir.join("audio.wav");
    if !wav_path.is_file() {
        return Err(Error::Device(format!("no audio.wav in {}", vibe_dir.display())));
    }
    log(format!("importing {} …", vt.name));
    let mut reader = hound::WavReader::open(&wav_path)?;
    let spec = reader.spec();
    let raw: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Int => reader
            .samples::<i16>()
            .filter_map(|s| s.ok())
            .map(|s| s as f32 / 32768.0)
            .collect(),
        hound::SampleFormat::Float => reader.samples::<f32>().filter_map(|s| s.ok()).collect(),
    };
    let channels = spec.channels.max(1) as usize;
    let mono: Vec<f32> = if channels == 1 {
        raw
    } else {
        raw.chunks_exact(channels).map(|f| f.iter().sum::<f32>() / channels as f32).collect()
    };
    // Encode at the native rate when Opus supports it (Vibe records 16 kHz —
    // resampling to 48 kHz dominated import time and adds nothing for ASR);
    // resample to 48 kHz only for exotic rates.
    let (samples_enc, rate) = if OPUS_RATES.contains(&spec.sample_rate) {
        (mono, spec.sample_rate)
    } else {
        let mut rs = MonoResampler::new(spec.sample_rate as usize, OUT_RATE as usize)?;
        (rs.process_all(&mono)?, OUT_RATE)
    };
    let (duration_s, bytes) =
        encode_samples_at(TrackKind::System, &dir.join("system.opus"), &samples_enc, rate)?;

    let meta = SessionMeta {
        app: "vibe-import".into(),
        started_at: vt.created_at.clone(),
        stopped_at: vt.created_at.clone(),
        paused_s: 0.0,
        tracks: vec![(
            TrackKind::System,
            TrackMeta {
                file: "system.opus".into(),
                device: "vibe import (mixed)".into(),
                duration_s,
                bytes,
                sample_rate: rate,
                bitrate_bps: 48_000,
                dropped_chunks: 0,
                start_offset_ms: 0,
            },
        )],
        title: Some(vt.name.clone()),
    };
    write_meta(&dir, &meta)?;

    // Transcript + summary, if Vibe has them.
    let utterances = to_utterances(&vt);
    if !utterances.is_empty() {
        let tf = crate::transcribe::TranscriptFile {
            session: vt.name.clone(),
            model: "vibe-import".into(),
            utterances: utterances.clone(),
        };
        fs::write(
            dir.join("transcript.json"),
            serde_json::to_string_pretty(&tf).map_err(|e| Error::Device(e.to_string()))?,
        )?;
        fs::write(
            dir.join("transcript.md"),
            transcript::render_markdown(&utterances, &vt.name),
        )?;
    }
    if let Some(summary) = &vt.summary {
        fs::write(dir.join("summary.md"), summary)?;
    }
    log(format!("imported {} -> {}", vt.name, dir.display()));
    Ok(Some(dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = include_str!("../tests/fixtures/vibe_sample.json");

    #[test]
    fn parses_real_shape() {
        let vt = parse_vibe_json(SAMPLE).unwrap();
        assert_eq!(vt.name, "Onboarding training v1");
        assert_eq!(vt.segments.len(), 3);
        assert_eq!(vt.segments[0].speaker, Some(0));
        assert_eq!(vt.segments[2].speaker, None);
        assert!(vt.summary.as_deref().unwrap().contains("Overview"));
    }

    #[test]
    fn utterances_map_ms_and_speakers() {
        let vt = parse_vibe_json(SAMPLE).unwrap();
        let us = to_utterances(&vt);
        assert_eq!(us[0].speaker, "Speaker 1");
        assert_eq!(us[1].speaker, "Speaker 2");
        assert_eq!(us[2].speaker, "Them");
        assert!((us[0].start - 0.880).abs() < 1e-9);
        assert!((us[0].end - 1.071).abs() < 1e-9);
        assert_eq!(us[0].words.len(), 2);
        assert!((us[0].words[1].end - 0.982).abs() < 1e-9);
    }

    /// Full import against a synthetic Vibe dir (hermetic: no models needed).
    #[test]
    fn import_session_end_to_end() {
        let root = std::env::temp_dir().join(format!("wettek-vibe-{}", std::process::id()));
        let vdir = root.join("vibe-src").join("Test call-20261202-103723");
        fs::create_dir_all(&vdir).unwrap();
        // 1 s 16 kHz mono sine wav.
        let mut w = hound::WavWriter::create(
            vdir.join("audio.wav"),
            hound::WavSpec {
                channels: 1,
                sample_rate: 16_000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        for i in 0..16_000u32 {
            let v = (i as f32 * 440.0 * 2.0 * std::f32::consts::PI / 16_000.0).sin();
            w.write_sample((v * 12_000.0) as i16).unwrap();
        }
        w.finalize().unwrap();
        fs::write(vdir.join("transcript.vibe.json"), SAMPLE).unwrap();

        let out = root.join("recordings");
        let dir = import_session(&vdir, &out, &mut |_| {}).unwrap().expect("imported");
        // Second import of the same recording is a no-op.
        assert!(import_session(&vdir, &out, &mut |_| {}).unwrap().is_none());

        assert!(dir.join("system.opus").is_file());
        assert!(dir.join("transcript.md").is_file());
        assert!(dir.join("summary.md").is_file());
        let meta: SessionMeta =
            serde_json::from_str(&fs::read_to_string(dir.join("meta.json")).unwrap()).unwrap();
        assert_eq!(meta.title.as_deref(), Some("Onboarding training v1"));
        let dur = meta.track(TrackKind::System).unwrap().duration_s;
        assert!((dur - 1.0).abs() < 0.1, "duration {dur}");
        // Opus is decodable.
        let f = fs::File::open(dir.join("system.opus")).unwrap();
        assert!(opus_pure::OggOpusReader::new(std::io::BufReader::new(f)).is_ok());

        fs::remove_dir_all(&root).ok();
    }
}
