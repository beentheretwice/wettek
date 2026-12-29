

use std::collections::HashMap;
use std::path::PathBuf;

use crate::session::{Session, SessionMeta};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Filters {
    pub transcribed: bool,
    pub summarized: bool,
    pub todo: bool,
}

impl Filters {
    pub fn is_empty(&self) -> bool {
        !self.transcribed && !self.summarized && !self.todo
    }
}

/// Does a session pass the filter chips? Empty filters pass everything.
pub fn matches_filters(
    _meta: Option<&SessionMeta>,
    has_transcript: bool,
    has_summary: bool,
    tasks: (usize, usize),
    f: &Filters,
) -> bool {
    if f.transcribed && !has_transcript {
        return false;
    }
    if f.summarized && !has_summary {
        return false;
    }
    if f.todo && !(tasks.1 > 0 && tasks.0 < tasks.1) {
        return false;
    }
    true
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DateFilter {
    #[default]
    All,
    Week1,
    Weeks2,
    Month1,
    Months3,
    Months6,
}

impl DateFilter {
    pub const ALL: [DateFilter; 6] = [
        DateFilter::All,
        DateFilter::Week1,
        DateFilter::Weeks2,
        DateFilter::Month1,
        DateFilter::Months3,
        DateFilter::Months6,
    ];

    pub fn from_code(code: &str) -> Self {
        match code {
            "1w" => DateFilter::Week1,
            "2w" => DateFilter::Weeks2,
            "1m" => DateFilter::Month1,
            "3m" => DateFilter::Months3,
            "6m" => DateFilter::Months6,
            _ => DateFilter::All,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            DateFilter::All => "all",
            DateFilter::Week1 => "1w",
            DateFilter::Weeks2 => "2w",
            DateFilter::Month1 => "1m",
            DateFilter::Months3 => "3m",
            DateFilter::Months6 => "6m",
        }
    }

    pub fn i18n_key(self) -> crate::i18n::T {
        match self {
            DateFilter::All => crate::i18n::T::FilterDateAll,
            DateFilter::Week1 => crate::i18n::T::FilterDate1w,
            DateFilter::Weeks2 => crate::i18n::T::FilterDate2w,
            DateFilter::Month1 => crate::i18n::T::FilterDate1m,
            DateFilter::Months3 => crate::i18n::T::FilterDate3m,
            DateFilter::Months6 => crate::i18n::T::FilterDate6m,
        }
    }

    fn cutoff(self, now: chrono::DateTime<chrono::Local>) -> Option<chrono::DateTime<chrono::Local>> {
        match self {
            DateFilter::All => None,
            DateFilter::Week1 => Some(now - chrono::Duration::days(7)),
            DateFilter::Weeks2 => Some(now - chrono::Duration::days(14)),
            DateFilter::Month1 => now.checked_sub_months(chrono::Months::new(1)),
            DateFilter::Months3 => now.checked_sub_months(chrono::Months::new(3)),
            DateFilter::Months6 => now.checked_sub_months(chrono::Months::new(6)),
        }
    }

    pub fn contains(
        self,
        started_at: &str,
        folder_name: &str,
        now: chrono::DateTime<chrono::Local>,
    ) -> bool {
        let Some(cutoff) = self.cutoff(now) else { return true };
        if let Ok(ts) = chrono::DateTime::parse_from_rfc3339(started_at) {
            return ts.with_timezone(&chrono::Local) >= cutoff;
        }
        if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(folder_name, "%Y-%m-%d_%H-%M-%S")
            && let Some(local) = naive.and_local_timezone(chrono::Local).single()
        {
            return local >= cutoff;
        }
        true
    }
}

#[cfg(test)]
mod date_filter_tests {
    #[test]
    fn tag_matching_and_collection() {
        let tags = vec!["Client".to_string(), "budget".to_string()];
        assert!(super::tag_matches(&tags, None));
        assert!(super::tag_matches(&tags, Some("CLIENT")));
        assert!(!super::tag_matches(&tags, Some("internal")));
        assert!(super::tag_matches(&[], None));
        assert!(!super::tag_matches(&[], Some("client")));
    }

    use super::DateFilter;
    use chrono::{Local, TimeZone};

    fn now() -> chrono::DateTime<Local> {
        Local.with_ymd_and_hms(2026, 12, 15, 14, 0, 0).single().expect("valid date")
    }

    fn rfc(y: i32, m: u32, d: u32, h: u32, min: u32) -> String {
        Local.with_ymd_and_hms(y, m, d, h, min, 0).single().expect("valid date").to_rfc3339()
    }

    #[test]
    fn all_passes_everything_including_unparseable() {
        assert!(DateFilter::All.contains("", "not-a-date", now()));
        assert!(DateFilter::All.contains("2020-01-01T00:00:00+01:00", "2020-01-01_00-00-00", now()));
    }

    #[test]
    fn week_and_two_weeks_boundaries() {
        assert!(DateFilter::Week1.contains(&rfc(2026, 12, 8, 14, 0), "", now()));
        assert!(!DateFilter::Week1.contains(&rfc(2026, 12, 8, 13, 59), "", now()));
        assert!(DateFilter::Weeks2.contains(&rfc(2026, 12, 1, 14, 0), "", now()));
        assert!(!DateFilter::Weeks2.contains(&rfc(2026, 11, 30, 14, 0), "", now()));
    }

    #[test]
    fn calendar_months_clamp_month_end() {
        let mar31 = Local.with_ymd_and_hms(2026, 3, 31, 12, 0, 0).single().expect("valid");
        assert!(DateFilter::Month1.contains(&rfc(2026, 2, 28, 12, 0), "", mar31));
        assert!(!DateFilter::Month1.contains(&rfc(2026, 2, 27, 12, 0), "", mar31));
        assert!(DateFilter::Months3.contains(&rfc(2026, 9, 15, 14, 0), "", now()));
        assert!(!DateFilter::Months3.contains(&rfc(2026, 9, 14, 14, 0), "", now()));
        assert!(DateFilter::Months6.contains(&rfc(2026, 6, 15, 14, 0), "", now()));
        assert!(!DateFilter::Months6.contains(&rfc(2026, 6, 15, 13, 59), "", now()));
    }

    #[test]
    fn falls_back_to_folder_timestamp() {
        assert!(DateFilter::Week1.contains("", "2026-12-14_09-30-00", now()));
        assert!(!DateFilter::Week1.contains("", "2026-11-20_09-30-00", now()));
    }
}

pub fn tag_matches(tags: &[String], selected: Option<&str>) -> bool {
    match selected.map(str::trim).filter(|s| !s.is_empty()) {
        None => true,
        Some(sel) => tags.iter().any(|t| t.eq_ignore_ascii_case(sel)),
    }
}

pub fn collect_tags(sessions: &[Session]) -> Vec<(String, usize)> {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for s in sessions {
        let Some(meta) = &s.meta else { continue };
        for tag in &meta.tags {
            if let Some(entry) = counts.iter_mut().find(|(t, _)| t.eq_ignore_ascii_case(tag)) {
                entry.1 += 1;
            } else {
                counts.push((tag.clone(), 1));
            }
        }
    }
    counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    counts
}

/// Split a query into AND-terms ("roaming + eSIM" -> ["roaming", "esim"]).
pub fn split_terms(query: &str) -> Vec<String> {
    query
        .split('+')
        .map(|t| t.trim().to_lowercase())
        .filter(|t| !t.is_empty())
        .collect()
}

/// Case-insensitive AND match: every term must appear.
pub fn text_matches(haystack_lower: &str, terms: &[String]) -> bool {
    terms.iter().all(|t| haystack_lower.contains(t.as_str()))
}

/// Title/name search for the library list.
pub fn title_matches(session: &Session, terms: &[String]) -> bool {
    if terms.is_empty() {
        return true;
    }
    let name = session.name.to_lowercase();
    let title = session.meta.as_ref().and_then(|m| m.title.clone()).unwrap_or_default().to_lowercase();
    let device = session
        .meta
        .as_ref()
        .map(|m| {
            m.tracks
                .iter()
                .map(|(_, t)| t.device.to_lowercase())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default();
    let hay = format!("{name} {title} {device}");
    terms.iter().all(|t| hay.contains(t.as_str()))
}

/// Content index: session dir -> lowercased transcript text.
pub type ContentIndex = HashMap<PathBuf, String>;

/// Search the index; returns (session dir, match count) sorted by count desc.
pub fn search_content(index: &ContentIndex, terms: &[String]) -> Vec<(PathBuf, usize)> {
    if terms.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<(PathBuf, usize)> = index
        .iter()
        .filter(|(_, text)| text_matches(text, terms))
        .map(|(dir, text)| (dir.clone(), count_matches(text, terms)))
        .collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

/// Rough relevance: number of term occurrences (for the count badge).
fn count_matches(haystack_lower: &str, terms: &[String]) -> usize {
    terms
        .iter()
        .map(|t| haystack_lower.matches(t.as_str()).count())
        .sum()
}

/// Find-in-transcript: utterance indices matching all terms (order kept).
pub fn find_utterance_matches(lines: &[(String, String)], terms: &[String]) -> Vec<usize> {
    if terms.is_empty() {
        return Vec::new();
    }
    lines
        .iter()
        .enumerate()
        .filter(|(_, (speaker, text))| {
            let hay = format!("{speaker} {text}").to_lowercase();
            terms.iter().all(|t| hay.contains(t.as_str()))
        })
        .map(|(i, _)| i)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terms(q: &str) -> Vec<String> {
        split_terms(q)
    }

    #[test]
    fn split_terms_handles_plus_and_case() {
        assert_eq!(terms("Roaming + esim"), vec!["roaming", "esim"]);
        assert_eq!(terms("  single "), vec!["single"]);
        assert!(terms(" +  ").is_empty());
    }

    #[test]
    fn and_matching_requires_all_terms() {
        let t = terms("roaming + esim");
        assert!(text_matches("we discussed roaming over esim today", &t));
        assert!(!text_matches("we discussed roaming only", &t));
        assert!(text_matches("anything", &[]));
    }

    #[test]
    fn filters_compose() {
        let meta = SessionMeta {
            app: "vibe-import".into(),
            started_at: "x".into(),
            stopped_at: "x".into(),
            paused_s: 0.0,
            tracks: vec![],
            title: None,
            meeting_app: None,
            continues_from: None,
            meeting_title: None,
                tags: Vec::new(),
            transcript_edits: Default::default(),
        };

        assert!(!matches_filters(Some(&meta), false, false, (0, 0), &Filters { transcribed: true, ..Default::default() }));
        assert!(matches_filters(Some(&meta), true, false, (0, 0), &Filters { transcribed: true, ..Default::default() }));

        assert!(matches_filters(Some(&meta), true, true, (0, 0), &Filters { summarized: true, ..Default::default() }));
        assert!(!matches_filters(Some(&meta), true, false, (0, 0), &Filters { summarized: true, ..Default::default() }));

        let native = SessionMeta { app: "wettek 0.1.0".into(), ..meta.clone() };

        assert!(!matches_filters(Some(&meta), true, false, (0, 0), &Filters { transcribed: true, summarized: true, ..Default::default() }));

        assert!(matches_filters(None, false, false, (0, 0), &Filters::default()));
    }

    #[test]
    fn content_search_counts_and_sorts() {
        let mut idx = ContentIndex::new();
        idx.insert(PathBuf::from("a"), "roaming esim roaming".into());
        idx.insert(PathBuf::from("b"), "roaming only".into());
        idx.insert(PathBuf::from("c"), "unrelated".into());
        let hits = search_content(&idx, &terms("roaming"));
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].0, PathBuf::from("a"));
        assert_eq!(hits[0].1, 2);
        let hits = search_content(&idx, &terms("roaming + esim"));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0, PathBuf::from("a"));
    }

    #[test]
    fn find_in_lines_returns_matching_indices() {
        let lines: Vec<(String, String)> = vec![
            ("Me".into(), "Hello team".into()),
            ("Speaker 1".into(), "Let's talk about roaming".into()),
            ("Me".into(), "Roaming over eSIM".into()),
        ];
        let m = find_utterance_matches(&lines, &terms("roaming"));
        assert_eq!(m, vec![1, 2]);
        let m = find_utterance_matches(&lines, &terms("roaming + esim"));
        assert_eq!(m, vec![2]);
        assert!(find_utterance_matches(&lines, &[]).is_empty());
    }
}
