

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
    pub started_at: String,
    pub stopped_at: String,
    pub paused_s: f64,
    pub tracks: Vec<(TrackKind, TrackMeta)>,
    /// Human-friendly name (e.g. imported Vibe session names). None = show date.
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub meeting_app: Option<String>,
    #[serde(default)]
    pub continues_from: Option<String>,
    /// Raw meeting window title captured at record start (never overwritten by LLM titles).
    #[serde(default)]
    pub meeting_title: Option<String>,
    /// User-assigned labels for filtering and grouping notes.
    #[serde(default)]
    pub tags: Vec<String>,
    /// In-place transcript edits: merged-turn start (ms) -> edited text.
    /// The generated transcript.json/transcript.md stay untouched; the overlay
    /// is applied after merge_turns for display and for transcript.md rebuilds.
    #[serde(default)]
    pub transcript_edits: std::collections::BTreeMap<u64, String>,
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
    /// (done, total) action items from the session summary; (0, 0) = none.
    pub tasks: (usize, usize),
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

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct JobLock {
    pub kind: String,
    pub progress: f32,
    pub pid: u32,
}

pub fn write_job_lock(dir: &Path, kind: &str, progress: f32) {
    let lock = JobLock { kind: kind.to_string(), progress, pid: std::process::id() };
    if let Ok(json) = serde_json::to_string(&lock) {
        std::fs::write(dir.join("job.lock"), json).ok();
    }
}

pub fn clear_job_lock(dir: &Path) {
    std::fs::remove_file(dir.join("job.lock")).ok();
}

/// Sessions with a job.lock at startup: their worker died with a previous
/// instance (single-instance guarantees no live owner).
pub fn find_stale_locks(root: &Path) -> Vec<(PathBuf, String, f32)> {
    let mut out = Vec::new();
    for session in scan_sessions(root) {
        if let Ok(raw) = std::fs::read_to_string(session.dir.join("job.lock")) {
            if let Ok(lock) = serde_json::from_str::<JobLock>(&raw) {
                out.push((session.dir.clone(), lock.kind, lock.progress));
            }
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteChoice {
    Summary,
    SummaryTranscript,
    All,
}

/// Files removed for a delete choice; `All` removes the whole session dir.
pub fn delete_targets(dir: &Path, choice: DeleteChoice) -> Vec<PathBuf> {
    let mut v = vec![dir.join("summary.md"), dir.join("tasks.json"), dir.join("citations.json")];
    if matches!(choice, DeleteChoice::SummaryTranscript | DeleteChoice::All) {
        v.push(dir.join("transcript.md"));
        v.push(dir.join("transcript.json"));
        v.push(dir.join("spans.json"));
    }
    v
}

pub fn execute_delete(dir: &Path, choice: DeleteChoice) -> std::io::Result<()> {
    if choice == DeleteChoice::All {
        return std::fs::remove_dir_all(dir);
    }
    for f in delete_targets(dir, choice) {
        if f.is_file() {
            std::fs::remove_file(f)?;
        }
    }
    Ok(())
}


pub const GENERATED_SUMMARY: &str = "summary.generated.md";
pub const GENERATED_CITATIONS: &str = "citations.generated.json";

pub use crate::transcript::turn_key;

/// Read-modify-write meta.json; no-op when meta.json is missing or corrupt.
pub fn update_meta(dir: &Path, f: impl FnOnce(&mut SessionMeta)) -> Result<()> {
    let raw = match fs::read_to_string(dir.join("meta.json")) {
        Ok(r) => r,
        Err(_) => return Ok(()),
    };
    let mut meta: SessionMeta = match serde_json::from_str(&raw) {
        Ok(m) => m,
        Err(_) => return Ok(()),
    };
    f(&mut meta);
    write_meta(dir, &meta)
}

/// Immutable snapshots of the generated summary + citations, written once at
/// generation time. Line-indexed per-item revert restores from these files.
pub fn write_generation_snapshot(
    dir: &Path,
    summary: &str,
    citations: &std::collections::HashMap<usize, Vec<u32>>,
) {
    std::fs::write(dir.join(GENERATED_SUMMARY), summary).ok();
    crate::citations::save_named(dir, GENERATED_CITATIONS, citations).ok();
}

/// Backfill snapshots for sessions generated before snapshotting existed:
/// treat the current summary/citations as the generated baseline. No-op when
/// summary.md is missing or snapshots already exist.
pub fn snapshot_summary_files(dir: &Path) {
    let src = dir.join("summary.md");
    if !src.is_file() {
        return;
    }
    let gen_path = dir.join(GENERATED_SUMMARY);
    if !gen_path.is_file() {
        if let Ok(text) = std::fs::read_to_string(&src) {
            std::fs::write(&gen_path, text).ok();
        }
    }
    let gcit = dir.join(GENERATED_CITATIONS);
    if !gcit.is_file() {
        if let Ok(bytes) = std::fs::read(dir.join("citations.json")) {
            std::fs::write(&gcit, bytes).ok();
        }
    }
}

/// Raw line idx of `summary.md` (same indexing as `str::lines()`).
pub fn line_at(text: &str, idx: usize) -> Option<&str> {
    text.lines().nth(idx)
}

/// Replace one raw line (0-based, `lines()` indexing), preserving every other
/// line and the trailing-newline shape. Out-of-range idx returns `text` as-is.
pub fn replace_summary_line(text: &str, idx: usize, new_line: &str) -> String {
    let mut out = String::with_capacity(text.len() + new_line.len());
    let mut replaced = false;
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        if i == idx {
            out.push_str(new_line);
            replaced = true;
        } else {
            out.push_str(line);
        }
    }
    if !replaced {
        return text.to_string();
    }
    out
}

/// Raw line indices of Action-Items task bullets, in display order. Mirrors
/// `tasks::parse_action_items` section tracking exactly.
pub fn task_line_indices(summary: &str) -> Vec<usize> {
    let mut out = Vec::new();
    let mut in_section = false;
    for (idx, line) in summary.lines().enumerate() {
        let t = line.trim();
        if t.starts_with('#') {
            in_section = t.trim_start_matches('#').trim().eq_ignore_ascii_case("action items");
            continue;
        }
        if in_section
            && t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")).is_some()
        {
            out.push(idx);
        }
    }
    out
}

/// Write `meta.json` atomically: tmp file + rename.
pub fn normalize_tags(raw: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in raw {
        for part in item.split(',') {
            let clean = part.split_whitespace().collect::<Vec<_>>().join(" ");
            let clean: String = clean.chars().take(32).collect();
            if clean.is_empty() {
                continue;
            }
            if !out.iter().any(|t| t.eq_ignore_ascii_case(&clean)) {
                out.push(clean);
            }
            if out.len() >= 12 {
                return out;
            }
        }
    }
    out
}

pub fn set_tags(dir: &Path, tags: &[String]) -> Result<()> {
    let raw = fs::read_to_string(dir.join("meta.json"))?;
    let mut meta: SessionMeta = serde_json::from_str(&raw)
        .map_err(|e| crate::error::Error::Device(format!("corrupt meta.json: {e}")))?;
    meta.tags = normalize_tags(tags);
    write_meta(dir, &meta)
}

pub fn write_meta(dir: &Path, meta: &SessionMeta) -> Result<()> {
    let json = serde_json::to_string_pretty(meta)
        .map_err(|e| crate::error::Error::Device(format!("meta serialize: {e}")))?;
    let tmp = dir.join("meta.json.tmp");
    let dst = dir.join("meta.json");
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(json.as_bytes())?;
        f.sync_all().ok();
    }
    fs::rename(&tmp, &dst)?;
    Ok(())
}

pub fn set_continues_from(dir: &Path, parent: Option<String>) -> Result<()> {
    let raw = fs::read_to_string(dir.join("meta.json"))?;
    let mut meta: SessionMeta = serde_json::from_str(&raw).map_err(|e| crate::error::Error::Device(format!("meta parse: {e}")))?;
    meta.continues_from = parent;
    write_meta(dir, &meta)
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
            continue;
        }
        let tasks = crate::tasks::counts(&crate::tasks::for_session(&dir));
        out.push(Session { dir, name, meta, files, tasks });
    }
    out.sort_by(|a, b| b.name.cmp(&a.name));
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

    #[test]
    fn turn_key_is_ms_and_stable() {
        assert_eq!(turn_key(0.0), 0);
        assert_eq!(turn_key(12.3456), 12_346);
        assert_eq!(turn_key(-3.0), 0);
    }

    #[test]
    fn replace_summary_line_keeps_shape() {
        let s = "## Decisions\n- alpha\n- beta\n\nplain line\n";
        let r = replace_summary_line(s, 1, "- alpha EDITED");
        assert_eq!(r, "## Decisions\n- alpha EDITED\n- beta\n\nplain line\n");
        assert!(r.ends_with('\n'));
        assert_eq!(replace_summary_line(s, 99, "x"), s);
        let no_nl = "## Decisions\n- alpha";
        assert_eq!(replace_summary_line(no_nl, 0, "# H"), "# H\n- alpha");
    }

    #[test]
    fn line_at_indexes_lines() {
        let s = "a\n\nb\n";
        assert_eq!(line_at(s, 0), Some("a"));
        assert_eq!(line_at(s, 1), Some(""));
        assert_eq!(line_at(s, 2), Some("b"));
        assert_eq!(line_at(s, 3), None);
    }

    #[test]
    fn task_line_indices_match_parse_action_items() {
        let summary = "## Summary\nsome text\n## Action Items\n- [ ] first task\n- [x] second task\n- none\n## Next\n- not a task\n";
        let idxs = task_line_indices(summary);
        assert_eq!(idxs, vec![3, 4, 5]);
        let mut item_lines: Vec<String> = Vec::new();
        for &i in &idxs {
            let line = line_at(summary, i).unwrap().trim();
            let rest = line.strip_prefix("- ").unwrap();
            let item = rest.trim().trim_start_matches("[ ]").trim_start_matches("[x]").trim();
            if !item.is_empty() && !item.eq_ignore_ascii_case("none") {
                item_lines.push(item.to_string());
            }
        }
        assert_eq!(item_lines, crate::tasks::parse_action_items(summary));
    }

    #[test]
    fn snapshot_backfill_and_update_meta_roundtrip() {
        let base = std::env::temp_dir().join(format!("wettek-edit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let dir = base.join("sess");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("summary.md"), "## S\n- a\n").unwrap();
        std::fs::write(dir.join("citations.json"), "{\"1\":[2]}").unwrap();
        snapshot_summary_files(&dir);
        assert_eq!(std::fs::read_to_string(dir.join(GENERATED_SUMMARY)).unwrap(), "## S\n- a\n");
        assert!(dir.join(GENERATED_CITATIONS).is_file());
        std::fs::write(dir.join(GENERATED_SUMMARY), "MUTATED").unwrap();
        snapshot_summary_files(&dir);
        assert_eq!(std::fs::read_to_string(dir.join(GENERATED_SUMMARY)).unwrap(), "MUTATED");

        let meta = SessionMeta {
            app: "test".into(),
            started_at: "2026-01-01T00:00:00Z".into(),
            stopped_at: "2026-01-01T01:00:00Z".into(),
            paused_s: 0.0,
            tracks: vec![],
            title: None,
            meeting_app: None,
            continues_from: None,
            meeting_title: None,
            tags: vec![],
            transcript_edits: Default::default(),
        };
        write_meta(&dir, &meta).unwrap();
        update_meta(&dir, |m| {
            m.transcript_edits.insert(12_000, "edited".into());
        })
        .unwrap();
        let raw = std::fs::read_to_string(dir.join("meta.json")).unwrap();
        let back: SessionMeta = serde_json::from_str(&raw).unwrap();
        assert_eq!(back.transcript_edits.get(&12_000).map(String::as_str), Some("edited"));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn meta_json_without_transcript_edits_deserializes() {
        let json = r#"{"app":"a","started_at":"s","stopped_at":"s","paused_s":0.0,"tracks":[],"title":null,"meeting_app":null,"continues_from":null,"meeting_title":null,"tags":[]}"#;
        let m: SessionMeta = serde_json::from_str(json).unwrap();
        assert!(m.transcript_edits.is_empty());
    }

    #[test]
    fn normalize_tags_trims_dedupes_and_caps() {
        let tags = vec![
            " budget ".to_string(),
            "Budget".to_string(),
            "   ".to_string(),
            "client   call".to_string(),
        ];
        assert_eq!(normalize_tags(&tags), vec!["budget", "client call"]);
    }

    #[test]
    fn tags_backward_compat_and_set_tags_roundtrip() {
        let dir = std::env::temp_dir().join(format!("notes-tags-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("meta.json"), r#"{"app":"t","started_at":"2026-12-18T10:00:00+01:00","stopped_at":"2026-12-18T10:01:00+01:00","paused_s":0.0,"tracks":[]}"#).unwrap();
        let raw = std::fs::read_to_string(dir.join("meta.json")).unwrap();
        let meta: SessionMeta = serde_json::from_str(&raw).unwrap();
        assert!(meta.tags.is_empty());
        set_tags(&dir, &["client".into(), "budget".into()]).unwrap();
        let back = scan_sessions(&dir.parent().unwrap());
        let _ = back;
        let reloaded: SessionMeta = serde_json::from_str(&std::fs::read_to_string(dir.join("meta.json")).unwrap()).unwrap();
        assert_eq!(reloaded.tags, vec!["client", "budget"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    use super::*;

    #[test]
    fn job_lock_roundtrip_and_stale_scan() {
        let root = std::env::temp_dir().join(format!("notes-lock-{}", std::process::id()));
        let dir = root.join("2026-01-01_10-00-00");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("meta.json"), "{}").unwrap();
        std::fs::write(dir.join("mic.opus"), b"x").unwrap();
        write_job_lock(&dir, "transcribe", 0.45);
        let stale = find_stale_locks(&root);
        assert_eq!(stale.len(), 1);
        assert_eq!(stale[0].1, "transcribe");
        assert!((stale[0].2 - 0.45).abs() < 1e-6);
        write_job_lock(&dir, "transcribe", 0.9);
        let stale = find_stale_locks(&root);
        assert!((stale[0].2 - 0.9).abs() < 1e-6);
        clear_job_lock(&dir);
        assert!(find_stale_locks(&root).is_empty());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn delete_targets_by_choice() {
        let dir = Path::new("rec/session1");
        let summary = delete_targets(dir, DeleteChoice::Summary);
        assert_eq!(summary, vec![dir.join("summary.md"), dir.join("tasks.json"), dir.join("citations.json")]);
        let st = delete_targets(dir, DeleteChoice::SummaryTranscript);
        assert!(st.contains(&dir.join("summary.md")));
        assert!(st.contains(&dir.join("transcript.md")));
        assert!(st.contains(&dir.join("transcript.json")));
        assert!(st.contains(&dir.join("spans.json")));
        assert_eq!(delete_targets(dir, DeleteChoice::All).len(), 6);
    }

    #[test]
    fn execute_delete_removes_only_chosen() {
        let dir = std::env::temp_dir().join(format!("notes-del-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["summary.md", "transcript.md", "transcript.json", "meta.json"] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        execute_delete(&dir, DeleteChoice::SummaryTranscript).unwrap();
        assert!(!dir.join("summary.md").exists());
        assert!(!dir.join("transcript.md").exists());
        assert!(dir.join("meta.json").exists());
        execute_delete(&dir, DeleteChoice::All).unwrap();
        assert!(!dir.exists());
    }

    #[test]
    fn meta_roundtrip() {
        let meta = SessionMeta {
            app: "wettek 0.1.0".into(),
            started_at: "2026-12-04T14:00:00+01:00".into(),
            stopped_at: "2026-12-04T14:10:00+01:00".into(),
            paused_s: 3.5,
            title: Some("Weekly sync".into()),
            meeting_app: Some("Teams".into()),
            continues_from: None,
            meeting_title: None,
            tags: Vec::new(),
            transcript_edits: Default::default(),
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
        assert_eq!(back.meeting_app.as_deref(), Some("Teams"));
        let mut legacy: serde_json::Value = serde_json::from_str(&json).unwrap();
        legacy.as_object_mut().unwrap().remove("meeting_app");
        let old: SessionMeta = serde_json::from_value(legacy).unwrap();
        assert_eq!(old.meeting_app, None);
    }

    #[test]
    fn fmt_helpers() {
        assert_eq!(fmt_duration(65.0), "01:05");
        assert_eq!(fmt_duration(3600.0 * 2.0 + 61.0), "2:01:01");
        assert_eq!(fmt_bytes(500), "0 KB");
        assert_eq!(fmt_bytes(2 * 1024 * 1024), "2.0 MB");
    }
}
