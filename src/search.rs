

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
