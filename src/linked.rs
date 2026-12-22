use chrono::{DateTime, Local};

use crate::session::Session;
use crate::transcript::Utterance;

pub const REJOIN_WINDOW_MINUTES: i64 = 60;

#[derive(Debug, Clone, PartialEq)]
pub struct RejoinMatch {
    pub parent_name: String,
    pub part_number: usize,
    pub gap_s: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionChain {
    pub root_name: String,
    pub part_indices: Vec<usize>,
}

pub fn normalize_title(s: &str) -> String {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase())
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn find_rejoin_parent(
    sessions: &[Session],
    app: &str,
    title: &str,
    now: DateTime<Local>,
) -> Option<RejoinMatch> {
    let want_title = normalize_title(title);
    if app.trim().is_empty() || want_title.is_empty() {
        return None;
    }
    let chains = build_chains(sessions);
    let mut best: Option<(f64, RejoinMatch)> = None;
    for s in sessions {
        let Some(m) = &s.meta else { continue };
        if m.meeting_app.as_deref().map(str::to_ascii_lowercase).as_deref() != Some(&app.to_ascii_lowercase()) {
            continue;
        }
        let candidate = m.meeting_title.as_deref().or(m.title.as_deref());
        let Some(t) = candidate else { continue };
        if normalize_title(t) != want_title {
            continue;
        }
        let Ok(stopped) = DateTime::parse_from_rfc3339(&m.stopped_at) else { continue };
        let gap_s = (now - stopped.with_timezone(&Local)).num_milliseconds() as f64 / 1000.0;
        if !(0.0..=(REJOIN_WINDOW_MINUTES as f64 * 60.0)).contains(&gap_s) {
            continue;
        }
        let part_number = chains
            .iter()
            .find(|c| c.part_indices.contains(&sessions.iter().position(|x| x.name == s.name).unwrap_or(usize::MAX)))
            .map(|c| c.part_indices.len() + 1)
            .unwrap_or(2);
        if best.as_ref().map(|(g, _)| gap_s < *g).unwrap_or(true) {
            best = Some((
                gap_s,
                RejoinMatch {
                    parent_name: s.name.clone(),
                    part_number,
                    gap_s,
                },
            ));
        }
    }
    best.map(|(_, m)| m)
}

pub fn build_chains(sessions: &[Session]) -> Vec<SessionChain> {
    let name_to_idx: std::collections::HashMap<&str, usize> = sessions
        .iter()
        .enumerate()
        .map(|(i, s)| (s.name.as_str(), i))
        .collect();
    let mut has_parent = vec![false; sessions.len()];
    for (i, s) in sessions.iter().enumerate() {
        if let Some(parent) = s.meta.as_ref().and_then(|m| m.continues_from.as_deref()) {
            if name_to_idx.contains_key(parent) && parent != s.name {
                has_parent[i] = true;
            }
        }
    }
    let mut chains = Vec::new();
    for (root_idx, s) in sessions.iter().enumerate() {
        if has_parent[root_idx] {
            continue;
        }
        let mut part_indices = vec![root_idx];
        let mut cur = s.name.as_str();
        loop {
            let next = sessions.iter().enumerate().find(|(i, cand)| {
                !part_indices.contains(i)
                    && cand.meta.as_ref().and_then(|m| m.continues_from.as_deref()) == Some(cur)
            });
            match next {
                Some((idx, cand)) => {
                    part_indices.push(idx);
                    cur = cand.name.as_str();
                }
                None => break,
            }
        }
        chains.push(SessionChain {
            root_name: s.name.clone(),
            part_indices,
        });
    }
    chains
}

pub fn chain_for<'a>(chains: &'a [SessionChain], session_name: &str) -> Option<&'a SessionChain> {
    chains.iter().find(|c| c.root_name == session_name)
}

pub fn part_offsets(durations: &[f64]) -> Vec<f64> {
    let mut out = Vec::with_capacity(durations.len());
    let mut acc = 0.0f64;
    for &d in durations {
        out.push(acc);
        acc += d.max(0.0);
    }
    out
}

pub fn scrubber_ticks(durations: &[f64]) -> Vec<f32> {
    let total: f64 = durations.iter().map(|d| d.max(0.0)).sum();
    if total <= 0.0 {
        return Vec::new();
    }
    let offsets = part_offsets(durations);
    offsets
        .iter()
        .skip(1)
        .map(|o| (o / total).clamp(0.0, 1.0) as f32)
        .collect()
}

pub fn shift_utterances(utterances: &[Utterance], offset_s: f64) -> Vec<Utterance> {
    utterances
        .iter()
        .map(|u| {
            let mut u = u.clone();
            u.start += offset_s;
            u.end += offset_s;
            for w in &mut u.words {
                w.start += offset_s;
                w.end += offset_s;
            }
            u
        })
        .collect()
}

pub fn format_gap(gap_s: f64) -> String {
    let secs = gap_s.max(0.0).round() as u64;
    if secs < 60 {
        format!("{secs} s")
    } else if secs < 3600 {
        format!("{} min", (secs + 30) / 60)
    } else {
        format!("{} h {:02} min", secs / 3600, (secs % 3600 + 30) / 60)
    }
}

pub fn combined_numbered_transcript(
    parts: &[(String, Vec<(String, String, f64)>)],
) -> (String, usize) {
    let mut lines = Vec::new();
    let mut out = String::new();
    for (label, triples) in parts {
        out.push_str(&format!("\n=== {label} ===\n"));
        for (speaker, text, start) in triples {
            lines.push((speaker.clone(), text.clone(), *start));
            out.push_str(&format!(
                "[{}] {}: {}\n",
                crate::session::fmt_duration(*start),
                speaker,
                text
            ));
        }
    }
    (out, lines.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::{Session, SessionMeta, TrackKind, TrackMeta};
    use crate::transcript::Word;
    use std::path::PathBuf;

    fn sess(name: &str, app: &str, title: Option<&str>, stopped: &str, cont: Option<&str>) -> Session {
        sess_with_raw(name, app, title, None, stopped, cont)
    }

    fn sess_with_raw(name: &str, app: &str, title: Option<&str>, raw: Option<&str>, stopped: &str, cont: Option<&str>) -> Session {
        Session {
            dir: PathBuf::from(name),
            name: name.into(),
            files: vec![],
            tasks: (0, 0),
            meta: Some(SessionMeta {
                app: "wettek".into(),
                started_at: stopped.into(),
                stopped_at: stopped.into(),
                paused_s: 0.0,
                title: title.map(str::to_string),
                meeting_app: Some(app.into()),
                meeting_title: raw.map(str::to_string),
                tags: Vec::new(),
                transcript_edits: Default::default(),
                continues_from: cont.map(str::to_string),
                tracks: vec![(TrackKind::Mic, TrackMeta {
                    file: "mic.opus".into(),
                    device: "Mic".into(),
                    duration_s: 60.0,
                    bytes: 100,
                    sample_rate: 48_000,
                    bitrate_bps: 32_000,
                    dropped_chunks: 0,
                    start_offset_ms: 0,
                })],
            }),
        }
    }

    fn now() -> DateTime<Local> {
        DateTime::parse_from_rfc3339("2026-12-14T16:00:00+00:00")
            .unwrap()
            .with_timezone(&Local)
    }

    #[test]
    fn normalize_title_ignores_case_and_punctuation() {
        assert_eq!(
            normalize_title("Save the date - OWI All hands!"),
            normalize_title("save the date  owi all hands")
        );
    }

    #[test]
    fn llm_renamed_title_preserves_raw_rejoin_match() {
        let sessions = vec![sess_with_raw(
            "p1",
            "Teams",
            Some("Quarterly Budget Review"),
            Some("Acme Cloud Commercials"),
            "2026-12-14T15:52:00+00:00",
            None,
        )];
        let now = DateTime::parse_from_rfc3339("2026-12-14T16:20:00+00:00")
            .unwrap()
            .with_timezone(&Local);
        assert!(find_rejoin_parent(&sessions, "Teams", "Acme Cloud Commercials", now).is_some());
        assert!(find_rejoin_parent(&sessions, "Teams", "Quarterly Budget Review", now).is_none());
    }

    #[test]
    fn legacy_session_without_raw_title_falls_back_to_title() {
        let sessions = vec![sess("p1", "Teams", Some("OWI All Hands"), "2026-12-14T15:52:00+00:00", None)];
        let now = DateTime::parse_from_rfc3339("2026-12-14T16:20:00+00:00")
            .unwrap()
            .with_timezone(&Local);
        assert!(find_rejoin_parent(&sessions, "Teams", "OWI All Hands", now).is_some());
    }

    #[test]
    fn rejoin_window_is_sixty_minutes() {
        let sessions = vec![sess("p1", "Teams", Some("OWI All Hands"), "2026-12-14T15:00:00+00:00", None)];
        assert!(find_rejoin_parent(&sessions, "Teams", "owi all hands", now()).is_some());
        let old = vec![sess("p1", "Teams", Some("OWI All Hands"), "2026-12-14T14:59:00+00:00", None)];
        assert!(find_rejoin_parent(&old, "Teams", "OWI All Hands", now()).is_none());
        assert!(find_rejoin_parent(&sessions, "Zoom", "OWI All Hands", now()).is_none());
        assert!(find_rejoin_parent(&sessions, "Teams", "Other Meeting", now()).is_none());
        assert!(find_rejoin_parent(&sessions, "Teams", "", now()).is_none());
    }

    #[test]
    fn three_part_chain_orders_and_counts_next_part() {
        let sessions = vec![
            sess("p3", "Teams", Some("OWI"), "2026-12-14T15:50:00+00:00", Some("p2")),
            sess("p1", "Teams", Some("OWI"), "2026-12-14T15:00:00+00:00", None),
            sess("p2", "Teams", Some("OWI"), "2026-12-14T15:30:00+00:00", Some("p1")),
        ];
        let chains = build_chains(&sessions);
        assert_eq!(chains.len(), 1);
        assert_eq!(chains[0].part_indices, vec![1, 2, 0]);
        let m = find_rejoin_parent(&sessions, "Teams", "OWI", now()).unwrap();
        assert_eq!(m.parent_name, "p3");
        assert_eq!(m.part_number, 4);
    }

    #[test]
    fn offsets_ticks_and_shift_skip_gap() {
        let durs = [100.0, 50.0, 50.0];
        assert_eq!(part_offsets(&durs), vec![0.0, 100.0, 150.0]);
        let ticks = scrubber_ticks(&durs);
        assert!((ticks[0] - 0.5).abs() < 1e-6);
        assert!((ticks[1] - 0.75).abs() < 1e-6);
        let utts = vec![Utterance {
            start: 1.0,
            end: 2.0,
            speaker: "Speaker 1".into(),
            text: "hi".into(),
            words: vec![Word { start: 1.0, end: 1.5, word: "hi".into(), prob: 1.0 }],
        }];
        let shifted = shift_utterances(&utts, 100.0);
        assert_eq!(shifted[0].start, 101.0);
        assert_eq!(shifted[0].words[0].end, 101.5);
        assert_eq!(utts[0].start, 1.0);
    }

    #[test]
    fn gap_labels() {
        assert_eq!(format_gap(45.0), "45 s");
        assert_eq!(format_gap(250.0), "4 min");
        assert_eq!(format_gap(3900.0), "1 h 05 min");
    }
}
