//! Action items extracted from summaries become tickable tasks, persisted
//! per session in tasks.json; done-state survives re-summaries by text match.

use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskItem {
    pub text: String,
    pub done: bool,
}

/// Bullets under "## Action Items" up to the next "## " heading; "none" and
/// empty bullets are ignored.
pub fn parse_action_items(summary: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut in_section = false;
    for line in summary.lines() {
        let t = line.trim();
        if t.starts_with('#') {
            in_section = t.trim_start_matches('#').trim().eq_ignore_ascii_case("action items");
            continue;
        }
        if in_section {
            if let Some(rest) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
                let item = rest
                    .trim()
                    .trim_start_matches("[ ]")
                    .trim_start_matches("[x]")
                    .trim();
                if !item.is_empty() && !item.eq_ignore_ascii_case("none") {
                    items.push(item.to_string());
                }
            }
        }
    }
    items
}

/// Freshly parsed items adopt the persisted done-state of matching texts.
pub fn sync(parsed: Vec<String>, existing: &[TaskItem]) -> Vec<TaskItem> {
    parsed
        .into_iter()
        .map(|text| {
            let done = existing.iter().any(|e| e.text == text && e.done);
            TaskItem { text, done }
        })
        .collect()
}

pub fn load(dir: &Path) -> Vec<TaskItem> {
    std::fs::read_to_string(dir.join("tasks.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save(dir: &Path, tasks: &[TaskItem]) -> std::io::Result<()> {
    let json = serde_json::to_string_pretty(tasks).unwrap_or_else(|_| "[]".into());
    std::fs::write(dir.join("tasks.json"), json)
}

/// Tasks for a session: parsed from summary.md, synced with persisted
/// done-state (and persisted back when the set changed). Empty without a
/// summary.
pub fn for_session(dir: &Path) -> Vec<TaskItem> {
    let Ok(summary) = std::fs::read_to_string(dir.join("summary.md")) else {
        return Vec::new();
    };
    let parsed = parse_action_items(&summary);
    let existing = load(dir);
    let synced = sync(parsed, &existing);
    if synced != existing {
        save(dir, &synced).ok();
    }
    synced
}

/// Summary split around the Action Items section so the UI can render the
/// items as checkboxes between the surrounding markdown.
pub fn split_around_action_items(summary: &str) -> (String, String) {
    let mut before = String::new();
    let mut after = String::new();
    let mut in_section = false;
    let mut seen = false;
    for line in summary.lines() {
        let t = line.trim_start();
        if t.starts_with('#') {
            if t.trim_start_matches('#').trim().eq_ignore_ascii_case("action items") {
                in_section = true;
                seen = true;
                continue;
            }
            in_section = false;
        }
        if in_section {
            continue;
        }
        if seen {
            after.push_str(line);
            after.push('\n');
        } else {
            before.push_str(line);
            before.push('\n');
        }
    }
    (before, after)
}

pub fn counts(tasks: &[TaskItem]) -> (usize, usize) {
    (tasks.iter().filter(|t| t.done).count(), tasks.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUMMARY: &str = "## Overview\nStuff happened.\n\n## Key Takeaways\n- fact one\n\n## Action Items\n- Ahmed: send the quote by Friday\n- [ ] Me: book the room\n- none\n\n## Decisions\n- go";

    #[test]
    fn parses_only_action_items() {
        let items = parse_action_items(SUMMARY);
        assert_eq!(items, vec!["Ahmed: send the quote by Friday", "Me: book the room"]);
    }

    #[test]
    fn none_and_empty_ignored() {
        assert!(parse_action_items("## Action Items\n- none\n").is_empty());
        assert!(parse_action_items("## Overview\n- bullet elsewhere\n").is_empty());
    }

    #[test]
    fn sync_preserves_done_by_text() {
        let existing = vec![
            TaskItem { text: "Me: book the room".into(), done: true },
            TaskItem { text: "old task".into(), done: true },
        ];
        let synced = sync(
            vec!["Ahmed: send the quote by Friday".into(), "Me: book the room".into()],
            &existing,
        );
        assert_eq!(synced.len(), 2);
        assert!(!synced[0].done);
        assert!(synced[1].done);
    }

    #[test]
    fn counts_done_vs_total() {
        let t = vec![
            TaskItem { text: "a".into(), done: true },
            TaskItem { text: "b".into(), done: false },
        ];
        assert_eq!(counts(&t), (1, 2));
        assert_eq!(counts(&[]), (0, 0));
    }

    #[test]
    fn split_excludes_action_items_keeps_rest() {
        let (before, after) = split_around_action_items(SUMMARY);
        assert!(before.contains("## Overview"));
        assert!(!before.contains("Action Items"));
        assert!(!before.contains("Ahmed"));
        assert!(after.contains("## Decisions"));
        assert!(!after.contains("Ahmed"));
        let (b2, a2) = split_around_action_items("## Overview
only");
        assert!(b2.contains("only"));
        assert!(a2.is_empty());
    }

    #[test]
    fn for_session_roundtrip() {
        let dir = std::env::temp_dir().join(format!("notes-tasks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("summary.md"), SUMMARY).unwrap();
        let tasks = for_session(&dir);
        assert_eq!(tasks.len(), 2);
        let mut tasks = tasks;
        tasks[0].done = true;
        save(&dir, &tasks).unwrap();
        let reloaded = for_session(&dir);
        assert!(reloaded[0].done);
        assert!(!reloaded[1].done);
        std::fs::remove_dir_all(&dir).ok();
    }
}
