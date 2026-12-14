//! Sentence-level citations: the summarizer appends [n] markers referencing
//! numbered transcript lines; we strip them from the stored summary and keep
//! a validated line -> transcript-refs map in citations.json.

use std::collections::HashMap;
use std::path::Path;

/// Extract trailing citation markers from one summary line. Returns the
/// cleaned line and the referenced 1-based transcript line ids. Accepts
/// `[3]`, `[3, 7]`, `[3][7]` at the end of the line.
pub fn strip_markers(line: &str) -> (String, Vec<u32>) {
    let mut refs = Vec::new();
    let mut text = line.trim_end().to_string();
    loop {
        let t = text.trim_end();
        if !t.ends_with(']') {
            break;
        }
        let Some(open) = t.rfind('[') else { break };
        let inner = &t[open + 1..t.len() - 1];
        let parsed: Option<Vec<u32>> = {
            let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
            if parts.is_empty() || parts.iter().any(|p| p.is_empty() || !p.chars().all(|c| c.is_ascii_digit())) {
                None
            } else {
                parts.iter().map(|p| p.parse::<u32>().ok()).collect()
            }
        };
        let Some(nums) = parsed else { break };
        let mut group = nums;
        group.append(&mut refs);
        refs = group;
        text = t[..open].trim_end().to_string();
    }
    let mut seen = std::collections::HashSet::new();
    refs.retain(|r| seen.insert(*r));
    (text, refs)
}

/// Strip markers from a whole summary; returns the clean markdown and a map
/// from 0-based clean-line index to validated transcript refs (1-based).
/// Trailing AND inline digit-bracket groups are collected; refs outside
/// `1..=max_line` are dropped (so a bracketed year like [2024] survives as
/// text); lines with no valid refs are absent from the map.
pub fn strip_summary(summary: &str, max_line: u32) -> (String, HashMap<usize, Vec<u32>>) {
    let mut clean = String::new();
    let mut map = HashMap::new();
    for (idx, line) in summary.lines().enumerate() {
        let (text, mut refs) = strip_markers(line);
        let text = strip_inline(&text, max_line, &mut refs);
        let valid: Vec<u32> = refs.into_iter().filter(|r| *r >= 1 && *r <= max_line).collect();
        if !valid.is_empty() {
            map.insert(idx, valid);
        }
        clean.push_str(&text);
        clean.push('\n');
    }
    (clean, map)
}

/// Remove digit-bracket groups anywhere in the line when every number is a
/// plausible transcript ref; groups with out-of-range numbers stay as text.
fn strip_inline(text: &str, max_line: u32, refs: &mut Vec<u32>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let Some(close_rel) = rest[open..].find(']') else { break };
        let close = open + close_rel;
        let inner = &rest[open + 1..close];
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        let nums: Option<Vec<u32>> = if parts.is_empty()
            || parts.iter().any(|p| p.is_empty() || !p.chars().all(|c| c.is_ascii_digit()))
        {
            None
        } else {
            parts.iter().map(|p| p.parse::<u32>().ok()).collect()
        };
        let plausible = nums
            .as_ref()
            .map(|v| !v.is_empty() && v.iter().all(|n| *n >= 1 && *n <= max_line))
            .unwrap_or(false);
        out.push_str(&rest[..open]);
        if plausible {
            refs.extend(nums.unwrap_or_default());
            while out.ends_with(' ') {
                out.pop();
            }
        } else {
            out.push_str(&rest[open..=close]);
        }
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    out.trim_end().to_string()
}

pub fn save(dir: &Path, map: &HashMap<usize, Vec<u32>>) -> std::io::Result<()> {
    let json = serde_json::to_string_pretty(map).unwrap_or_else(|_| "{}".into());
    std::fs::write(dir.join("citations.json"), json)
}

pub fn load(dir: &Path) -> HashMap<usize, Vec<u32>> {
    load_named(dir, "citations.json")
}

pub fn save_named(dir: &Path, file_name: &str, map: &HashMap<usize, Vec<u32>>) -> std::io::Result<()> {
    let json = serde_json::to_string_pretty(map).unwrap_or_else(|_| "{}".into());
    std::fs::write(dir.join(file_name), json)
}

pub fn load_named(dir: &Path, file_name: &str) -> HashMap<usize, Vec<u32>> {
    std::fs::read_to_string(dir.join(file_name))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Numbered transcript text for the prompt: `[n] [mm:ss] Speaker: text`.
pub fn numbered_transcript(lines: &[(String, String, f64)]) -> String {
    lines
        .iter()
        .enumerate()
        .map(|(i, (speaker, text, start))| {
            let secs = *start as u64;
            format!("[{}] [{:02}:{:02}] {}: {}", i + 1, secs / 60, secs % 60, speaker, text)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_single_and_multi() {
        assert_eq!(strip_markers("Revenue grew [3]"), ("Revenue grew".into(), vec![3]));
        assert_eq!(strip_markers("Two refs [3, 7]"), ("Two refs".into(), vec![3, 7]));
        assert_eq!(strip_markers("Chained [3][7]"), ("Chained".into(), vec![3, 7]));
        assert_eq!(strip_markers("No markers"), ("No markers".into(), vec![]));
        assert_eq!(strip_markers("Bracket [not-a-ref]"), ("Bracket [not-a-ref]".into(), vec![]));
        assert_eq!(strip_markers("- bullet [12]"), ("- bullet".into(), vec![12]));
    }

    #[test]
    fn summary_map_validates_range() {
        let summary = "Overview [1]\n- point [2, 99]\n- other [0]\nplain";
        let (clean, map) = strip_summary(summary, 2);
        assert!(clean.contains("Overview\n"));
        assert!(clean.contains("- point\n"));
        assert_eq!(map.get(&0), Some(&vec![1]));
        assert_eq!(map.get(&1), Some(&vec![2]));
        assert!(!map.contains_key(&2));
        assert!(!map.contains_key(&3));
    }

    #[test]
    fn inline_markers_stripped_when_plausible() {
        let (clean, map) = strip_summary("Revenue [2] grew fast [1].", 10);
        assert!(!clean.contains("[2]"));
        assert!(clean.contains("Revenue"));
        assert_eq!(map.get(&0), Some(&vec![2, 1]));
        let (clean2, _) = strip_summary("Year [2024] noted [1].", 10);
        assert!(clean2.contains("[2024]"));
        assert!(!clean2.contains("[1]"));
    }

    #[test]
    fn out_of_range_everywhere_means_no_entry() {
        let (clean, map) = strip_summary("Claim [55].\nOther [0].", 10);
        assert!(clean.contains("[55]"));
        assert!(clean.contains("[0]"));
        assert!(map.is_empty());
    }

    #[test]
    fn numbered_transcript_format() {
        let lines = vec![
            ("Me".to_string(), "hello".to_string(), 65.0),
            ("Them".to_string(), "hi".to_string(), 130.0),
        ];
        let t = numbered_transcript(&lines);
        assert_eq!(t, "[1] [01:05] Me: hello\n[2] [02:10] Them: hi");
    }
}
