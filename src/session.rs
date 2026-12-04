//! Recording sessions on disk.
//!
//! Layout: `recordings/<yyyy-mm-dd_hh-mm-ss>/{mic.opus, system.opus, meta.json}`.
//! `meta.json` is written atomically (tmp + rename) when a recording stops, so a
//! crash never leaves a half-written metadata file. Sessions without a readable
//! `meta.json` still show up in the list (flagged incomplete) because the audio
//! files themselves are valid up to the last flushed Ogg page.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrackKind {
    Mic,
    System,
}

impl TrackKind {
    pub const ALL: [TrackKind; 2] = [TrackKind::Mic, TrackKind::System];

    pub fn file_name(self) -> &'static str {
        match self {
            TrackKind::Mic => "mic.opus",
            TrackKind::System => "system.opus",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            TrackKind::Mic => "mic",
            TrackKind::System => "system",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrackMeta {
    pub file: String,
    pub device: String,
    pub duration_s: f64,
    pub bytes: u64,
    pub sample_rate: u32,
    pub bitrate_bps: i32,
    /// Samples dropped because the encoder/disk fell behind (should stay 0).
    #[serde(default)]
    pub dropped_chunks: u64,
    /// When this track's first audio chunk arrived, ms after session start.
    /// Used to align tracks in the merged transcript. 0 for old sessions.
    #[serde(default)]
    pub start_offset_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionMeta {
    pub app: String,
    pub started_at: String, // RFC 3339, local offset
    pub stopped_at: String,
    pub paused_s: f64,
    pub tracks: Vec<(TrackKind, TrackMeta)>,
    /// Human-friendly name (e.g. imported Vibe session names). None = show date.
    #[serde(default)]
    pub title: Option<String>,
}

impl SessionMeta {
    pub fn track(&self, kind: TrackKind) -> Option<&TrackMeta> {
        self.tracks.iter().find(|(k, _)| *k == kind).map(|(_, t)| t)
    }

    pub fn duration_s(&self) -> f64 {
        self.tracks.iter().map(|(_, t)| t.duration_s).fold(0.0, f64::max)
    }

    pub fn total_bytes(&self) -> u64 {
        self.tracks.iter().map(|(_, t)| t.bytes).sum()
    }
}

/// A session as shown in the UI list.
#[derive(Debug, Clone)]
pub struct Session {
    pub dir: PathBuf,
    pub name: String,
    pub meta: Option<SessionMeta>,
    /// (kind, size on disk) for every audio file present, even without meta.
    pub files: Vec<(TrackKind, u64)>,
}

impl Session {
    pub fn total_bytes(&self) -> u64 {
        if let Some(m) = &self.meta {
            m.total_bytes()
        } else {
            self.files.iter().map(|(_, b)| b).sum()
        }
    }
}

/// Create a fresh, unique session directory under `root`.
pub fn create_session_dir(root: &Path) -> Result<PathBuf> {
    fs::create_dir_all(root)?;
    let stamp = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S").to_string();
    for n in 0..100 {
        let name = if n == 0 { stamp.clone() } else { format!("{stamp}-{n}") };
        let dir = root.join(name);
        if !dir.exists() {
            fs::create_dir(&dir)?;
            return Ok(dir);
        }
    }
    Err(crate::error::Error::Device(
        "could not create a unique session directory".into(),
    ))
}

/// Write `meta.json` atomically: tmp file + rename.
pub fn write_meta(dir: &Path, meta: &SessionMeta) -> Result<()> {
    let json = serde_json::to_string_pretty(meta)
        .map_err(|e| crate::error::Error::Device(format!("meta serialize: {e}")))?;
    let tmp = dir.join("meta.json.tmp");
    let dst = dir.join("meta.json");
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(json.as_bytes())?;
        f.sync_all().ok(); // best effort durability
    }
    fs::rename(&tmp, &dst)?;
    Ok(())
}

/// Scan the recordings root, newest first. Never fails: unreadable entries are
/// skipped so one bad folder can't hide the rest.
pub fn scan_sessions(root: &Path) -> Vec<Session> {
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir(root) else { return out };
    for entry in rd.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let meta = fs::read_to_string(dir.join("meta.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<SessionMeta>(&s).ok());
        let mut files = Vec::new();
        for kind in TrackKind::ALL {
            if let Ok(m) = fs::metadata(dir.join(kind.file_name())) {
                files.push((kind, m.len()));
            }
        }
        if meta.is_none() && files.is_empty() {
            continue; // not a session folder
        }
        out.push(Session { dir, name, meta, files });
    }
    out.sort_by(|a, b| b.name.cmp(&a.name)); // timestamp names sort chronologically
    out
}

pub fn fmt_bytes(bytes: u64) -> String {
    const MB: u64 = 1 << 20;
    const KB: u64 = 1 << 10;
    if bytes >= MB {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    } else {
        format!("{:.0} KB", bytes as f64 / KB as f64)
    }
}

pub fn fmt_duration(secs: f64) -> String {
    let s = secs.round() as u64;
    let (h, m, s) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m:02}:{s:02}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meta_roundtrip() {
        let meta = SessionMeta {
            app: "wettek 0.1.0".into(),
            started_at: "2026-12-04T14:00:00+01:00".into(),
            stopped_at: "2026-12-04T14:10:00+01:00".into(),
            paused_s: 3.5,
            title: Some("Weekly sync".into()),
            tracks: vec![
                (TrackKind::Mic, TrackMeta {
                    file: "mic.opus".into(),
                    device: "Mic".into(),
                    duration_s: 600.0,
                    bytes: 2_400_000,
                    sample_rate: 48_000,
                    bitrate_bps: 32_000,
                    dropped_chunks: 0,
                    start_offset_ms: 0,
                }),
            ],
        };
        let json = serde_json::to_string(&meta).unwrap();
        let back: SessionMeta = serde_json::from_str(&json).unwrap();
        assert_eq!(back.duration_s(), 600.0);
        assert_eq!(back.track(TrackKind::Mic).unwrap().bytes, 2_400_000);
        assert!(back.track(TrackKind::System).is_none());
    }

    #[test]
    fn fmt_helpers() {
        assert_eq!(fmt_duration(65.0), "01:05");
        assert_eq!(fmt_duration(3600.0 * 2.0 + 61.0), "2:01:01");
        assert_eq!(fmt_bytes(500), "0 KB");
        assert_eq!(fmt_bytes(2 * 1024 * 1024), "2.0 MB");
    }
}
