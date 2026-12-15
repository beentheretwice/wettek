use std::time::Duration;

use crate::diarize::cluster::cosine_distance;
use crate::voices::VoiceStore;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MeetingApp {
    Teams,
    Zoom,
    Meet,
    Slack,
    Other(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum MeetingEvent {
    Started { app: MeetingApp, title: Option<String>, at_s: f64 },
    Ended { app: MeetingApp, at_s: f64 },
    Roster { app: MeetingApp, names: Vec<String> },
    ActiveSpeaker { name: String, at_s: f64 },
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RosterHint {
    pub name: String,
    pub active_windows: Vec<(f64, f64)>,
    pub muted_windows: Vec<(f64, f64)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpeakerCluster {
    pub id: u32,
    pub centroid: Vec<f32>,
    pub windows: Vec<(f64, f64)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameSource {
    Voiceprint,
    RosterFusion,
    WindowTiebreak,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClusterAssignment {
    pub cluster_id: u32,
    pub name: Option<String>,
    pub confidence: f32,
    pub source: Option<NameSource>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AssignConfig {
    pub min_voice_sim: f32,
    pub min_voice_margin: f32,
    pub min_roster_score: f32,
    pub min_roster_margin: f32,
}

impl Default for AssignConfig {
    fn default() -> Self {
        Self {
            min_voice_sim: 0.55,
            min_voice_margin: 0.08,
            min_roster_score: 0.35,
            min_roster_margin: 0.15,
        }
    }
}

pub fn union_duration(windows: &[(f64, f64)]) -> f64 {
    let mut sorted: Vec<(f64, f64)> = windows.iter().map(|&(s, e)| (s.min(e), s.max(e))).collect();
    sorted.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut total = 0.0;
    let mut cur: Option<(f64, f64)> = None;
    for (s, e) in sorted {
        if e <= s {
            continue;
        }
        match &mut cur {
            Some((_, ce)) if s <= *ce => *ce = (*ce).max(e),
            Some(_) => {
                if let Some((cs, ce)) = cur.take() {
                    total += ce - cs;
                }
                cur = Some((s, e));
            }
            None => cur = Some((s, e)),
        }
    }
    if let Some((cs, ce)) = cur {
        total += ce - cs;
    }
    total
}

pub fn window_overlap(a: &[(f64, f64)], b: &[(f64, f64)]) -> f64 {
    let mut total = 0.0;
    for &(s1, e1) in a {
        for &(s2, e2) in b {
            let s = s1.max(s2);
            let e = e1.min(e2);
            if e > s {
                total += e - s;
            }
        }
    }
    total
}

fn cosine_sim(a: &[f32], b: &[f32]) -> f32 {
    (1.0 - cosine_distance(a, b)) as f32
}

pub fn meeting_app_key(app: &MeetingApp) -> &'static str {
    match app {
        MeetingApp::Teams => "Teams",
        MeetingApp::Meet => "Google Meet",
        MeetingApp::Zoom => "Zoom",
        MeetingApp::Slack => "Slack",
        MeetingApp::Other(_) => "Meeting",
    }
}

pub fn extract_meeting_title(app: &MeetingApp, raw: &str) -> Option<String> {
    let mut s = raw.trim();
    if let Some(rest) = s.strip_prefix('(') {
        if let Some(end) = rest.find(") ") {
            if rest[..end].chars().all(|c| c.is_ascii_digit()) {
                s = rest[end + 2..].trim_start();
            }
        }
    }
    for suffix in [
        " - Microsoft Edge",
        " – Microsoft Edge",
        " - Google Chrome",
        " – Google Chrome",
        " - Mozilla Firefox",
    ] {
        if let Some(stripped) = s.strip_suffix(suffix) {
            s = stripped.trim_end();
            break;
        }
    }
    match app {
        MeetingApp::Teams => {
            if let Some(stripped) = s.strip_suffix(" | Microsoft Teams") {
                s = stripped.trim_end();
            }
            for prefix in [
                "Conversation | ",
                "Chat | ",
                "Réunion | ",
                "Meeting | ",
                "Appel | ",
                "Call | ",
            ] {
                if let Some(stripped) = s.strip_prefix(prefix) {
                    s = stripped.trim_start();
                    break;
                }
            }
            let s = s.trim_matches('|').trim();
            if s.is_empty() || s == "Microsoft Teams" { None } else { Some(s.to_string()) }
        }
        MeetingApp::Meet => None,
        MeetingApp::Zoom => {
            let s = s.strip_suffix(" - Zoom").unwrap_or(s).trim();
            if s.is_empty() || s == "Zoom Meeting" || s == "Zoom Workplace" {
                None
            } else {
                Some(s.to_string())
            }
        }
        MeetingApp::Slack | MeetingApp::Other(_) => {
            if s.is_empty() { None } else { Some(s.to_string()) }
        }
    }
}

pub fn meeting_app_name(app: &MeetingApp) -> String {
    match app {
        MeetingApp::Teams => "Microsoft Teams".to_string(),
        MeetingApp::Meet => "Google Meet".to_string(),
        MeetingApp::Zoom => "Zoom".to_string(),
        MeetingApp::Slack => "Slack".to_string(),
        MeetingApp::Other(n) => n.clone(),
    }
}

pub fn should_auto_record(
    auto_record: bool,
    detect_meetings: bool,
    already_recorded_this_call: bool,
    is_idle: bool,
) -> bool {
    auto_record && detect_meetings && !already_recorded_this_call && is_idle
}

pub const CALL_END_GRACE_SECS: u64 = 30;
pub const CALL_END_WARN_SECS: u64 = 15;
pub const HANGUP_REQUIRED_MISSES: u32 = 2;
pub const AUDIO_ACTIVE_PEAK: f32 = 0.0005;

pub fn peak_is_active(peak: f32) -> bool {
    peak.is_finite() && peak >= AUDIO_ACTIVE_PEAK
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AudioCallTracker {
    pub active_ticks: u32,
    pub silent_ticks: u32,
    pub in_call: bool,
}

impl AudioCallTracker {
    pub const START_TICKS: u32 = 2;
    pub const END_TICKS: u32 = 60;

    pub fn observe(&mut self, audio_active: bool) -> bool {
        if audio_active {
            self.silent_ticks = 0;
            if !self.in_call {
                self.active_ticks += 1;
                if self.active_ticks >= Self::START_TICKS {
                    self.in_call = true;
                    self.active_ticks = 0;
                    return true;
                }
            }
            false
        } else {
            self.active_ticks = 0;
            if self.in_call {
                self.silent_ticks += 1;
            }
            false
        }
    }

    pub fn take_silence_end(&mut self) -> bool {
        if self.in_call && self.silent_ticks >= Self::END_TICKS {
            *self = Self::default();
            return true;
        }
        false
    }
}

pub fn fallback_call_title(app: &MeetingApp, hms: &str) -> String {
    format!("{} call — {hms}", meeting_app_key(app))
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HangupDebounce {
    pub missed_checks: u32,
    pub ended: bool,
}

impl HangupDebounce {
    pub fn observe(&mut self, hangup_present: bool) -> bool {
        if hangup_present {
            self.missed_checks = 0;
            self.ended = false;
            return false;
        }
        if self.ended {
            return false;
        }
        self.missed_checks += 1;
        if self.missed_checks >= HANGUP_REQUIRED_MISSES {
            self.ended = true;
            return true;
        }
        false
    }
}

pub fn tightened_timeout(base: Duration, meeting_ended: bool) -> Duration {
    if meeting_ended {
        base.min(Duration::from_secs(
            CALL_END_GRACE_SECS - CALL_END_WARN_SECS,
        ))
    } else {
        base
    }
}

pub fn assign_names(
    clusters: &[SpeakerCluster],
    roster: &[RosterHint],
    voices: &VoiceStore,
    cfg: &AssignConfig,
) -> Vec<ClusterAssignment> {
    let mut out: Vec<ClusterAssignment> = clusters
        .iter()
        .map(|c| ClusterAssignment {
            cluster_id: c.id,
            name: None,
            confidence: 0.0,
            source: None,
        })
        .collect();

    let mut locked_names: Vec<String> = Vec::new();
    let mut voice_sims: Vec<Vec<(usize, f32)>> = Vec::with_capacity(clusters.len());
    for (ci, c) in clusters.iter().enumerate() {
        let mut sims: Vec<(usize, f32)> = voices
            .voices
            .iter()
            .enumerate()
            .map(|(vi, v)| (vi, cosine_sim(&c.centroid, &v.embedding)))
            .filter(|&(_, s)| s.is_finite())
            .collect();
        sims.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        voice_sims.push(sims);
        if let Some(&(vi, best)) = voice_sims[ci].first() {
            let second = voice_sims[ci].get(1).map(|&(_, s)| s).unwrap_or(0.0);
            if best >= cfg.min_voice_sim && best - second >= cfg.min_voice_margin {
                let name = voices.voices[vi].name.clone();
                out[ci].name = Some(name.clone());
                out[ci].confidence = best;
                out[ci].source = Some(NameSource::Voiceprint);
                locked_names.push(name);
            }
        }
    }

    let mut pairs: Vec<(f32, usize, usize)> = Vec::new();
    for (ci, c) in clusters.iter().enumerate() {
        if out[ci].name.is_some() {
            continue;
        }
        let total = union_duration(&c.windows);
        for (ri, r) in roster.iter().enumerate() {
            if locked_names.contains(&r.name) {
                continue;
            }
            if window_overlap(&c.windows, &r.muted_windows) > 0.5 * total.max(1e-9) {
                continue;
            }
            let active = union_duration(&r.active_windows);
            let overlap = window_overlap(&c.windows, &r.active_windows);
            let union = union_duration(
                &[c.windows.clone(), r.active_windows.clone()].concat(),
            );
            let iou = if union > 0.0 { overlap / union } else { 0.0 };
            let presence = if total > 0.0 { overlap / total } else { 0.0 };
            let active_share = if active > 0.0 { overlap / active } else { 0.0 };
            let mut voice_bonus = 0.0f32;
            if let Some(&(_, sim)) = voice_sims[ci]
                .iter()
                .find(|&&(vi, _)| voices.voices[vi].name == r.name)
                && sim >= cfg.min_voice_sim - 0.15
            {
                voice_bonus = (sim - (cfg.min_voice_sim - 0.15)) * 2.0;
            }
            let score = 0.55 * iou as f32 + 0.25 * presence as f32 + 0.20 * active_share as f32 + voice_bonus;
            if score > 0.0 {
                pairs.push((score, ci, ri));
            }
        }
    }
    pairs.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));

    let mut used_clusters = vec![false; clusters.len()];
    let mut used_roster = vec![false; roster.len()];
    for &(score, ci, ri) in &pairs {
        if used_clusters[ci] || used_roster[ri] || out[ci].name.is_some() {
            continue;
        }
        let runner_up_cluster = pairs
            .iter()
            .filter(|&&(_, c, r)| c == ci && !(c == ci && r == ri))
            .map(|&(s, _, _)| s)
            .fold(0.0f32, f32::max);
        let runner_up_roster = pairs
            .iter()
            .filter(|&&(_, c, r)| r == ri && !(c == ci && r == ri))
            .map(|&(s, _, _)| s)
            .fold(0.0f32, f32::max);
        let margin = (score - runner_up_cluster).min(score - runner_up_roster);
        if score >= cfg.min_roster_score && margin >= cfg.min_roster_margin {
            out[ci].name = Some(roster[ri].name.clone());
            out[ci].confidence = score;
            out[ci].source = Some(if voice_sims[ci].is_empty() {
                NameSource::WindowTiebreak
            } else {
                NameSource::RosterFusion
            });
            used_clusters[ci] = true;
            used_roster[ri] = true;
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn voice(name: &str, emb: &[f32]) -> crate::voices::EnrolledVoice {
        crate::voices::EnrolledVoice {
            name: name.into(),
            embedding: emb.to_vec(),
            samples: 1,
            created_at: String::new(),
        }
    }

    fn store(voices: Vec<crate::voices::EnrolledVoice>) -> VoiceStore {
        VoiceStore { voices }
    }

    fn cluster(id: u32, emb: &[f32], windows: &[(f64, f64)]) -> SpeakerCluster {
        SpeakerCluster {
            id,
            centroid: emb.to_vec(),
            windows: windows.to_vec(),
        }
    }

    fn hint(name: &str, active: &[(f64, f64)], muted: &[(f64, f64)]) -> RosterHint {
        RosterHint {
            name: name.into(),
            active_windows: active.to_vec(),
            muted_windows: muted.to_vec(),
        }
    }

    #[test]
    fn window_overlap_unions_intervals() {
        assert!((union_duration(&[(0.0, 5.0), (3.0, 8.0)]) - 8.0).abs() < 1e-9);
        assert!((window_overlap(&[(0.0, 10.0)], &[(2.0, 4.0), (6.0, 9.0)]) - 5.0).abs() < 1e-9);
    }

    #[test]
    fn voiceprint_beats_active_window_heuristic() {
        let voices = store(vec![voice("Ahmed", &[1.0, 0.0, 0.0])]);
        let clusters = [cluster(0, &[1.0, 0.0, 0.0], &[(0.0, 10.0)])];
        let roster = [hint("Sara", &[(0.0, 10.0)], &[])];
        let out = assign_names(&clusters, &roster, &voices, &AssignConfig::default());
        assert_eq!(out[0].name.as_deref(), Some("Ahmed"));
        assert_eq!(out[0].source, Some(NameSource::Voiceprint));
    }

    #[test]
    fn active_windows_break_close_voice_tie() {
        let voices = store(vec![
            voice("Ahmed", &[1.0, 0.0, 0.0]),
            voice("Sara", &[0.99, 0.02, 0.0]),
        ]);
        let clusters = [cluster(0, &[1.0, 0.0, 0.0], &[(10.0, 20.0)])];
        let roster = [
            hint("Ahmed", &[(10.0, 20.0)], &[(9.0, 25.0)]),
            hint("Sara", &[(10.0, 20.0)], &[]),
        ];
        let cfg = AssignConfig { min_voice_margin: 0.2, ..Default::default() };
        let out = assign_names(&clusters, &roster, &voices, &cfg);
        assert_eq!(out[0].name.as_deref(), Some("Sara"));
    }

    #[test]
    fn guest_never_forced_into_last_roster_slot() {
        let voices = store(vec![voice("Ahmed", &[1.0, 0.0, 0.0])]);
        let clusters = [
            cluster(0, &[1.0, 0.0, 0.0], &[(0.0, 10.0)]),
            cluster(1, &[0.0, 0.0, 1.0], &[(0.0, 10.0)]),
        ];
        let roster = [hint("Ahmed", &[(0.0, 10.0)], &[]), hint("Sara", &[(50.0, 60.0)], &[])];
        let out = assign_names(&clusters, &roster, &voices, &AssignConfig::default());
        assert_eq!(out[0].name.as_deref(), Some("Ahmed"));
        assert_eq!(out[1].name, None);
    }

    #[test]
    fn muted_participant_window_vetoes_match() {
        let voices = store(vec![]);
        let clusters = [cluster(0, &[1.0, 0.0, 0.0], &[(10.0, 20.0)])];
        let roster = [hint("Sara", &[(10.0, 20.0)], &[(9.0, 25.0)])];
        let out = assign_names(&clusters, &roster, &voices, &AssignConfig::default());
        assert_eq!(out[0].name, None);
    }

    #[test]
    fn listening_only_roster_does_not_force_k() {
        let voices = store(vec![
            voice("A", &[1.0, 0.0, 0.0]),
            voice("B", &[0.0, 1.0, 0.0]),
        ]);
        let clusters = [
            cluster(0, &[1.0, 0.0, 0.0], &[(0.0, 5.0)]),
            cluster(1, &[0.0, 1.0, 0.0], &[(5.0, 10.0)]),
        ];
        let roster = [
            hint("A", &[(0.0, 5.0)], &[]),
            hint("B", &[(5.0, 10.0)], &[]),
            hint("C", &[], &[]),
            hint("D", &[], &[]),
        ];
        let out = assign_names(&clusters, &roster, &voices, &AssignConfig::default());
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|a| a.name.is_some()));
    }

    #[test]
    fn extracts_teams_titles_across_locales_and_prefixes() {
        assert_eq!(
            extract_meeting_title(
                &MeetingApp::Teams,
                "Conversation | Save the date - OWI All hands in english | Microsoft Teams"
            ),
            Some("Save the date - OWI All hands in english".into())
        );
        assert_eq!(
            extract_meeting_title(
                &MeetingApp::Teams,
                "(2) Réunion | Point hebdo OWI | Microsoft Teams - Google Chrome"
            ),
            Some("Point hebdo OWI".into())
        );
        assert_eq!(
            extract_meeting_title(&MeetingApp::Teams, "General | OWI | Microsoft Teams"),
            Some("General | OWI".into())
        );
        assert_eq!(extract_meeting_title(&MeetingApp::Teams, "Microsoft Teams"), None);
    }

    #[test]
    fn meet_code_is_not_used_as_a_note_title() {
        assert_eq!(
            extract_meeting_title(&MeetingApp::Meet, "(3) Meet - abc-defg-hij - Microsoft Edge"),
            None
        );
        assert_eq!(
            extract_meeting_title(&MeetingApp::Zoom, "Zoom Meeting"),
            None
        );
        assert_eq!(
            extract_meeting_title(&MeetingApp::Zoom, "OWI Weekly Sync - Zoom"),
            Some("OWI Weekly Sync".into())
        );
    }

    #[test]
    fn exact_roster_tie_abstains() {
        let voices = store(vec![]);
        let clusters = [
            cluster(0, &[1.0, 0.0, 0.0], &[(10.0, 20.0)]),
            cluster(1, &[1.0, 0.0, 0.0], &[(10.0, 20.0)]),
        ];
        let roster = [hint("Sara", &[(10.0, 20.0)], &[])];
        let out = assign_names(&clusters, &roster, &voices, &AssignConfig::default());
        assert!(out.iter().all(|a| a.name.is_none()), "{out:?}");
    }

    #[test]
    fn auto_record_is_opt_in_and_deduped_per_call() {
        assert!(!should_auto_record(false, true, false, true));
        assert!(!should_auto_record(true, false, false, true));
        assert!(!should_auto_record(true, true, true, true));
        assert!(!should_auto_record(true, true, false, false));
        assert!(should_auto_record(true, true, false, true));
    }

    #[test]
    fn audio_trigger_debounces_start_and_tolerates_short_pauses() {
        let mut t = AudioCallTracker::default();
        assert!(!peak_is_active(0.0));
        assert!(peak_is_active(0.0005));
        assert!(!t.observe(true));
        assert!(!t.in_call);
        assert!(t.observe(true));
        assert!(t.in_call);
        for _ in 0..(AudioCallTracker::END_TICKS - 1) {
            t.observe(false);
            assert!(!t.take_silence_end());
        }
        t.observe(true);
        assert_eq!(t.silent_ticks, 0);
        for _ in 0..AudioCallTracker::END_TICKS {
            t.observe(false);
        }
        assert!(t.take_silence_end());
        assert!(!t.in_call);
        assert_eq!(fallback_call_title(&MeetingApp::Teams, "09:40"), "Teams call — 09:40");
    }

    #[test]
    fn hangup_debounce_requires_two_misses_and_rejoin_resets() {
        let mut d = HangupDebounce::default();
        assert!(!d.observe(true));
        assert!(!d.observe(false));
        assert_eq!(d.missed_checks, 1);
        assert!(!d.observe(true));
        assert_eq!(d.missed_checks, 0);
        assert!(!d.observe(false));
        assert!(d.observe(false));
        assert!(d.ended);
        assert!(!d.observe(false));
        assert!(!d.observe(true));
        assert!(!d.ended);
        assert_eq!(d.missed_checks, 0);
    }

    #[test]
    fn meeting_ended_grace_is_thirty_seconds_total() {
        let base = Duration::from_secs(300);
        assert_eq!(tightened_timeout(base, false), Duration::from_secs(300));
        assert_eq!(tightened_timeout(base, true), Duration::from_secs(15));
        assert_eq!(
            tightened_timeout(base, true) + Duration::from_secs(CALL_END_WARN_SECS),
            Duration::from_secs(30)
        );
        let t0 = std::time::Instant::now();
        let mut m = crate::silence::SilenceMonitor::new(0.01);
        m.reset(t0);
        let mut a = crate::silence::AutoStop::default();
        let timeout = tightened_timeout(base, true);
        assert!(matches!(
            a.update(&m, t0 + Duration::from_secs(16), timeout, CALL_END_WARN_SECS),
            crate::silence::AutoStopState::Warning { .. }
        ));
        assert!(matches!(
            a.update(&m, t0 + Duration::from_secs(31), timeout, CALL_END_WARN_SECS),
            crate::silence::AutoStopState::Expired
        ));
    }
}
