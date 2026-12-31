

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use eframe::egui::{self, Align, ComboBox, Layout, RichText, ScrollArea, Vec2};
use native_theme_egui::NativeThemeUiExt;

fn input_scoped<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.native_scope(native_theme_egui::Role::Input, Default::default(), add).inner
}

fn check_scoped<R>(ui: &mut egui::Ui, checked: bool, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let variant = if checked {
        native_theme_egui::RoleVariant::Selected
    } else {
        native_theme_egui::RoleVariant::Normal
    };
    ui.native_scope(native_theme_egui::Role::Checkbox, variant, add).inner
}

const BUBBLE_PAD: f32 = 10.0;

use crate::audio::DeviceInfo;
use crate::recorder::{Event, Recorder, State};
use crate::session::{Session, SessionMeta, TrackKind, fmt_bytes, fmt_duration, scan_sessions};
use crate::transcribe::TranscribeProgress;
use crate::transcript::Utterance;
use crate::ui_theme::{self as theme};

const MAX_PARALLEL: usize = 2;

struct Job {
    cancel: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    cancelling: bool,
    state: JobState,
}

enum JobState {
    Queued,
    Running { base_s: f64, cur_s: f64, total_s: f64, paused: bool, stage: Option<String> },
}

impl Job {
    fn fraction(&self) -> Option<f32> {
        match &self.state {
            JobState::Running { base_s, cur_s, total_s, .. } if *total_s > 0.0 => {
                Some(((base_s + cur_s) / total_s).clamp(0.0, 1.0) as f32)
            }
            _ => None,
        }
    }
}

/// Which screen is showing. List = recorder + sessions; Detail = one session.
enum View {
    List,
    Detail(Box<DetailData>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EditTarget {
    SummaryLine(usize),
    Turn(u64),
}

struct BlockEditor {
    target: EditTarget,
    buffer: String,
}

struct DetailPart {
    dir: PathBuf,
    meta: crate::session::SessionMeta,
    utterances: Vec<Utterance>,
    offset_s: f64,
    gap_before_s: f64,
}

struct ProfileDraft {
    original_name: Option<String>,
    profile: crate::settings::LlmProfile,
}

struct DetailData {
    dir: PathBuf,
    title: String,
    subtitle: String,
    tags: Vec<String>,
    summary: Option<String>,
    utterances: Vec<Utterance>,
    tasks: Vec<crate::tasks::TaskItem>,
    has_transcript: bool,
    citations: std::collections::HashMap<usize, Vec<u32>>,
    parts: Vec<DetailPart>,
    part_summary: Option<String>,
    part_citations: std::collections::HashMap<usize, Vec<u32>>,
    combined_summary: Option<String>,
    combined_citations: std::collections::HashMap<usize, Vec<u32>>,
    combined_utterances: Vec<Utterance>,
    /// Immutable generated summary (summary.generated.md) for per-line revert.
    gen_summary: Option<String>,
    /// Immutable generated citations (citations.generated.json).
    gen_citations: std::collections::HashMap<usize, Vec<u32>>,
    /// Applied transcript turn edits (turn start-ms -> text).
    turn_edits: std::collections::BTreeMap<u64, String>,
    /// Original merged-turn texts (turn start-ms -> text) before user edits.
    orig_turn_texts: std::collections::BTreeMap<u64, String>,
}

pub struct WettekApp {
    recorder: Recorder,
    root: PathBuf,
    prewarmed_asr: Arc<std::sync::Mutex<Option<crate::asr::LiveAsrHandle>>>,

    mics: Vec<DeviceInfo>,
    systems: Vec<DeviceInfo>,
    sel_mic: Option<String>,
    sel_sys: Option<String>,

    levels: HashMap<TrackKind, f32>,
    levels_smooth: HashMap<TrackKind, f32>,
    progress: HashMap<TrackKind, (f64, u64)>,
    active_devices: HashMap<TrackKind, String>,
    track_errors: HashMap<TrackKind, String>,

    sessions: Vec<Session>,
    banner: Option<(String, bool)>,
    banner_seen: Option<String>,
    banner_since: Option<std::time::Instant>,
    silence_warning: Option<(u64, std::time::Instant)>,
    tray: Option<crate::tray::TrayHandles>,
    tray_rx: std::sync::mpsc::Receiver<crate::tray::TrayCommand>,
    really_quit: bool,
    quit_when_stopped: bool,
    meeting_auto_recorded: bool,
    pending_ctx: Option<crate::recorder::SessionContext>,
    last_tray_sync: Option<(State, bool, bool, crate::i18n::Lang)>,
    recording_active: Arc<AtomicBool>,
    settings_just_opened: bool,
    player: Option<crate::player::Player>,
    player_dir: Option<String>,
    rejoin_offer: Option<crate::linked::RejoinMatch>,
    expanded_chains: std::collections::HashSet<String>,
    view_full_meeting: bool,
    combined_sum_rx: Option<std::sync::mpsc::Receiver<(PathBuf, std::result::Result<PathBuf, String>)>>,
    player_failed: bool,
    is_scrubbing: bool,
    scrub_pos_s: f64,
    follow_playback: bool,
    last_active_turn: Option<usize>,
    scroll_anim: Option<(f32, f32, std::time::Instant)>,
    block_editor: Option<BlockEditor>,
    editor_rect: Option<egui::Rect>,
    editor_caret: Option<usize>,
    editor_intent: Option<EditTarget>,
    editor_commit: bool,
    editor_cancel: bool,
    editor_revert_line: Option<usize>,
    editor_revert_turn: Option<u64>,

    jobs: HashMap<PathBuf, Job>,
    job_queue: Vec<PathBuf>,
    job_progress_rx: std::sync::mpsc::Receiver<(PathBuf, TranscribeProgress)>,
    job_progress_tx: std::sync::mpsc::Sender<(PathBuf, TranscribeProgress)>,
    transcribe_done_rx:
        std::sync::mpsc::Receiver<(PathBuf, Result<std::path::PathBuf, String>)>,
    transcribe_done_tx:
        std::sync::mpsc::Sender<(PathBuf, Result<std::path::PathBuf, String>)>,

    window_clamped: bool,
    install_status: crate::install::Status,
    lang: crate::i18n::Lang,
    silence: crate::silence::SilenceMonitor,
    ctx: egui::Context,
    auto_stop: crate::silence::AutoStop,
    meeting_rx: std::sync::mpsc::Receiver<crate::meeting::MeetingEvent>,
    active_meeting: Option<crate::meeting::MeetingApp>,
    meeting_roster: Vec<String>,
    meeting_ended: bool,
    meeting_prompt_dismissed: bool,
    copy_dialog: bool,
    cite_dialog: Option<usize>,
    live_partial: (Option<std::time::Instant>, Vec<(String, String, f64)>),
    turns_shown: usize,
    row_stride: f32,
    lock_steps: std::collections::HashMap<(&'static str, PathBuf), u32>,
    delete_target: Option<PathBuf>,
    delete_choice: crate::session::DeleteChoice,
    setup_rx: Option<std::sync::mpsc::Receiver<(Option<String>, crate::setup::Probes)>>,
    setup: Option<SetupUi>,
    tune_rx: Option<std::sync::mpsc::Receiver<Result<(crate::tune::TuneCandidate, f64), String>>>,
    tune_prog_rx: Option<std::sync::mpsc::Receiver<String>>,
    tune_status: Option<String>,
    hide_frames_remaining: u8,
    install_rx: Option<std::sync::mpsc::Receiver<Result<crate::install::Outcome, String>>>,
    quit_after_install: bool,
    view: View,
    detail_fade_dir: Option<PathBuf>,
    /// Last time something was copied to the clipboard (drives "copied" hint).
    copied_at: Option<std::time::Instant>,

    settings: crate::settings::Settings,
    show_settings: bool,

    query: String,
    filters: crate::search::Filters,
    date_filter: crate::search::DateFilter,
    selected_tag: Option<String>,
    tag_editor_open: bool,
    tag_draft: String,
    profile_editor: Option<ProfileDraft>,
    content_index: Option<std::sync::Arc<crate::search::ContentIndex>>,
    content_hits: Vec<(PathBuf, usize)>,
    index_building: bool,
    index_rx: std::sync::mpsc::Receiver<std::sync::Arc<crate::search::ContentIndex>>,
    index_tx: std::sync::mpsc::Sender<std::sync::Arc<crate::search::ContentIndex>>,
    find_query: String,
    /// Ordinal of the current find-match (drives prev/next + scroll-to).
    find_sel: usize,
    /// Turn rects from the previous detail frame (parallel to filtered order).
    detail_turn_rects: Vec<egui::Rect>,
    sum_status: HashMap<PathBuf, String>,
    sum_done_rx: std::sync::mpsc::Receiver<(PathBuf, Result<std::path::PathBuf, String>)>,
    sum_done_tx: std::sync::mpsc::Sender<(PathBuf, Result<std::path::PathBuf, String>)>,

}

impl WettekApp {
    pub fn new(root: PathBuf, ctx: egui::Context, start_hidden: bool) -> Self {
        let test_instance = crate::settings::instance_suffix().is_some();
        let start_hidden = start_hidden && !test_instance;
        let mut settings = crate::settings::Settings::load();
        if test_instance {
            settings.detect_meetings = false;
            settings.auto_record_meetings = false;
            settings.auto_stop_silence = false;
        }
        let library_filter = settings.library_filter.clone();
        let library_tag = settings.library_tag.clone();
        let prewarmed_asr = Arc::new(std::sync::Mutex::new(None));
        let prewarm_ready = (settings.asr_engine == "nemotron" && crate::asr::models_present())
            || (settings.asr_engine == "tinyasr" && crate::tiny_asr::models_present());
        if !test_instance && prewarm_ready {
            spawn_prewarm_asr(
                prewarmed_asr.clone(),
                settings.asr_engine.clone(),
                tiny_live_hint(&settings),
            );
        }
        let recording_active = Arc::new(AtomicBool::new(false));
        let recorder = Recorder::new();
        recorder.scan_devices_async();
        if !test_instance {
            settings.launch_at_startup = crate::autostart::is_enabled();
        }
        let (tray_tx, tray_rx) = std::sync::mpsc::channel();
        let lang = crate::i18n::resolve(&settings.language);
        let tray = if test_instance {
            None
        } else {
            crate::tray::build(
            tray_tx,
            ctx.clone(),
            &crate::tray::TraySnapshot {
                recording: false,
                paused: false,
                auto_record: settings.auto_record_meetings,
                autostart: settings.launch_at_startup,
                lang,
            },
        )
        .ok()
        };
        let hide_frames_remaining = if start_hidden && tray.is_some() { 3 } else { 0 };
        if start_hidden && tray.is_none() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        }
        let sessions = scan_sessions(&root);
        let (dtx, drx) = std::sync::mpsc::channel();
        let (ptx, prx) = std::sync::mpsc::channel();
        let (stx, srx) = std::sync::mpsc::channel();
        let (itx2, irx2) = std::sync::mpsc::channel();
        let mut app = Self {
            recorder,
            prewarmed_asr,
            root,
            mics: Vec::new(),
            systems: Vec::new(),
            sel_mic: None,
            sel_sys: None,
            levels: HashMap::new(),
            levels_smooth: HashMap::new(),
            progress: HashMap::new(),
            active_devices: HashMap::new(),
            track_errors: HashMap::new(),
            sessions,
            banner: None,
            banner_seen: None,
            banner_since: None,
            silence_warning: None,
            tray,
            tray_rx,
            really_quit: false,
            quit_when_stopped: false,
            meeting_auto_recorded: false,
            pending_ctx: None,
            last_tray_sync: None,
            jobs: HashMap::new(),
            job_queue: Vec::new(),
            job_progress_rx: prx,
            job_progress_tx: ptx,
            transcribe_done_rx: drx,
            transcribe_done_tx: dtx,
            window_clamped: false,
            install_status: install_status_now(),
            silence: crate::silence::SilenceMonitor::new(crate::silence::DEFAULT_THRESHOLD),
            ctx,
            auto_stop: crate::silence::AutoStop::default(),
            meeting_rx: {
                let (mtx, mrx) = std::sync::mpsc::channel();
                if settings.detect_meetings && !test_instance {
                    crate::observers::spawn_observer(mtx, recording_active.clone());
                }
                mrx
            },
            recording_active,
            settings_just_opened: false,
            player: None,
            player_dir: None,
            rejoin_offer: None,
            expanded_chains: std::collections::HashSet::new(),
            view_full_meeting: false,
            combined_sum_rx: None,
            player_failed: false,
            is_scrubbing: false,
            scrub_pos_s: 0.0,
            follow_playback: true,
            last_active_turn: None,
            scroll_anim: None,
            block_editor: None,
            editor_rect: None,
            editor_caret: None,
            editor_intent: None,
            editor_commit: false,
            editor_cancel: false,
            editor_revert_line: None,
            editor_revert_turn: None,
            active_meeting: None,
            meeting_roster: Vec::new(),
            meeting_ended: false,
            meeting_prompt_dismissed: false,
            copy_dialog: false,
            cite_dialog: None,
            live_partial: (None, Vec::new()),
            turns_shown: 60,
            row_stride: row_stride(),
            lock_steps: std::collections::HashMap::new(),
            delete_target: None,
            delete_choice: crate::session::DeleteChoice::Summary,
            setup_rx: if test_instance { None } else { Some(spawn_setup_probe()) },
            setup: None,
            tune_rx: None,
            tune_prog_rx: None,
            tune_status: None,
            hide_frames_remaining,
            install_rx: None,
            quit_after_install: false,
            view: View::List,
            detail_fade_dir: None,
            copied_at: None,
            lang: crate::i18n::resolve(&settings.language),
            settings,
            show_settings: false,
            query: String::new(),
            date_filter: crate::search::DateFilter::from_code(&library_filter),
            selected_tag: if library_tag.trim().is_empty() { None } else { Some(library_tag) },
            tag_editor_open: false,
            tag_draft: String::new(),
            profile_editor: None,
            filters: crate::search::Filters::default(),
            content_index: None,
            content_hits: Vec::new(),
            index_building: false,
            index_rx: irx2,
            index_tx: itx2,
            find_query: String::new(),
            find_sel: 0,
            detail_turn_rects: Vec::new(),
            sum_status: HashMap::new(),
            sum_done_rx: srx,
            sum_done_tx: stx,
        };
        let stale = crate::session::find_stale_locks(&app.root);
        let mut resumed = 0usize;
        for (dir, kind, _progress) in stale {
            if kind == "summarize" {
                app.start_summarize(dir);
            } else {
                app.start_transcribe(dir);
            }
            resumed += 1;
        }
        if resumed > 0 {
            app.banner = Some((
                crate::i18n::tr(app.lang, crate::i18n::T::JobsResumed)
                    .replace("{n}", &resumed.to_string()),
                true,
            ));
        }
        app
    }

    fn start_summarize(&mut self, dir: PathBuf) {
        if self.sum_status.contains_key(&dir) {
            return;
        }
        self.sum_status.insert(dir.clone(), "summarizing…".into());
        crate::session::write_job_lock(&dir, "summarize", 0.0);
        let tx = self.sum_done_tx.clone();
        let settings = self.settings.clone();
        std::thread::spawn(move || {
            let mut log = |_l: String| {};
            let res = crate::summarize::summarize_session(&dir, &settings, &mut log)
                .map_err(|e| e.to_string());
            let _ = tx.send((dir, res));
        });
    }

    fn open_detail(&mut self, dir: PathBuf) {
        self.stop_player();
        let meta: Option<SessionMeta> = std::fs::read_to_string(dir.join("meta.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok());
        let title = meta
            .as_ref()
            .and_then(|m| m.title.clone())
            .unwrap_or_else(|| {
                pretty_name(&dir.file_name().unwrap_or_default().to_string_lossy())
            });
        let subtitle = match &meta {
            Some(m) => {
                let devices = m
                    .tracks
                    .iter()
                    .map(|(_, t)| t.device.clone())
                    .collect::<Vec<_>>()
                    .join(" · ");
                format!(
                    "{}{} · {}{}",
                    crate::humantime::relative_title(self.lang, &m.started_at, crate::humantime::now_local()),
                    m.meeting_app.as_ref().map(|a| format!(" · {a}")).unwrap_or_default(),
                    crate::humantime::human_duration(m.duration_s()),
                    if devices.is_empty() { String::new() } else { format!(" · {devices}") }
                )
            }
            None => String::new(),
        };
        let summary = std::fs::read_to_string(dir.join("summary.md")).ok();
        let utterances = std::fs::read_to_string(dir.join("transcript.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
            .and_then(|v| {
                serde_json::from_value::<Vec<Utterance>>(v.get("utterances")?.clone()).ok()
            })
            .unwrap_or_default();
        self.copy_dialog = false;
        self.view_full_meeting = false;
        self.turns_shown = 60;
        self.block_editor = None;
        self.editor_rect = None;
        self.editor_caret = None;
        self.editor_intent = None;
        self.editor_commit = false;
        self.editor_cancel = false;
        self.editor_revert_line = None;
        self.editor_revert_turn = None;
        crate::session::snapshot_summary_files(&dir);
        let gen_summary = std::fs::read_to_string(dir.join(crate::session::GENERATED_SUMMARY)).ok();
        let gen_citations = crate::citations::load_named(&dir, crate::session::GENERATED_CITATIONS);
        let turn_edits = meta
            .as_ref()
            .map(|m| m.transcript_edits.clone())
            .unwrap_or_default();
        let orig_turn_texts: std::collections::BTreeMap<u64, String> =
            crate::transcript::merge_turns(&utterances, 2.0)
                .iter()
                .map(|t| (crate::session::turn_key(t.start), t.text.clone()))
                .collect();
        let tasks = crate::tasks::for_session(&dir);
        let has_transcript = dir.join("transcript.md").is_file();
        let citations = crate::citations::load(&dir);
        let chains = crate::linked::build_chains(&self.sessions);
        let mut parts: Vec<DetailPart> = Vec::new();
        if let Some(chain) = self
            .sessions
            .iter()
            .position(|x| x.dir == dir)
            .and_then(|idx| chains.iter().find(|c| c.part_indices.contains(&idx)))
        {
            let mut prev_stopped: Option<chrono::DateTime<chrono::Local>> = None;
            for &pi in &chain.part_indices {
                let ps = &self.sessions[pi];
                let Some(pm) = ps.meta.clone() else { continue };
                let gap_before_s = prev_stopped
                    .as_ref()
                    .and_then(|prev| chrono::DateTime::parse_from_rfc3339(&pm.started_at).ok().map(|st| (st.with_timezone(&chrono::Local) - *prev).num_milliseconds() as f64 / 1000.0))
                    .unwrap_or(0.0)
                    .max(0.0);
                if let Ok(st) = chrono::DateTime::parse_from_rfc3339(&pm.stopped_at) {
                    prev_stopped = Some(st.with_timezone(&chrono::Local));
                }
                let p_utts = std::fs::read_to_string(ps.dir.join("transcript.json"))
                    .ok()
                    .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                    .and_then(|v| serde_json::from_value::<Vec<Utterance>>(v.get("utterances")?.clone()).ok())
                    .unwrap_or_default();
                parts.push(DetailPart {
                    dir: ps.dir.clone(),
                    meta: pm,
                    utterances: p_utts,
                    offset_s: 0.0,
                    gap_before_s,
                });
            }
        }
        let durs: Vec<f64> = parts.iter().map(|p| p.meta.duration_s()).collect();
        let offsets = crate::linked::part_offsets(&durs);
        let mut combined_utterances = Vec::new();
        for (p, off) in parts.iter_mut().zip(offsets) {
            p.offset_s = off;
            combined_utterances.extend(crate::linked::shift_utterances(&p.utterances, off));
        }
        let combined_summary = if parts.len() > 1 {
            parts.last().and_then(|p| std::fs::read_to_string(p.dir.join("summary.combined.md")).ok())
        } else {
            None
        };
        let combined_citations = if parts.len() > 1 {
            parts.last().map(|p| crate::citations::load_named(&p.dir, "citations.combined.json")).unwrap_or_default()
        } else {
            std::collections::HashMap::new()
        };
        let part_summary = summary.clone();
        let part_citations = citations.clone();
        let part_utterances = utterances.clone();
        let detail_tags = meta.as_ref().map(|m| m.tags.clone()).unwrap_or_default();
        self.tag_editor_open = false;
        self.tag_draft.clear();
        self.view = View::Detail(Box::new(DetailData {
            dir,
            title,
            subtitle,
            tags: detail_tags,
            summary,
            utterances,
            tasks,
            has_transcript,
            citations,
            parts,
            part_summary,
            part_citations,
            combined_summary,
            combined_citations,
            combined_utterances,
            gen_summary,
            gen_citations,
            turn_edits,
            orig_turn_texts,
        }));
        let _ = part_utterances;
    }

    fn start_setup_install(&mut self) {
        let Some(setup) = &mut self.setup else { return };
        if setup.running {
            return;
        }
        let missing = setup.missing.clone();
        let needs_whisper = self.settings.asr_engine == "whisper";
        let install_python = needs_whisper && missing.contains(&crate::setup::Missing::Python);
        let pip = install_python || (needs_whisper && missing.contains(&crate::setup::Missing::FasterWhisper));
        if install_python && !setup.winget {
            return;
        }
        let plan = crate::setup::SetupPlan {
            python_bin: setup.python_bin.clone(),
            install_python,
            pip,
            runtime: missing.contains(&crate::setup::Missing::Runtime),
            legacy_models: missing.contains(&crate::setup::Missing::Models),
            native_asr: missing.contains(&crate::setup::Missing::NativeAsr),
            tiny_asr: missing.contains(&crate::setup::Missing::TinyAsr),
            sortformer: missing.contains(&crate::setup::Missing::Sortformer),
        };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || crate::setup::run_setup(plan, tx));
        setup.events = Some(rx);
        setup.running = true;
        setup.failed = None;
        setup.log.clear();
        setup.pct = None;
    }

    fn live_asr_setup(&self) -> Option<crate::asr::LiveAsrSetup> {
        let bias = crate::transcribe::load_vocab_bias(
            self.settings.vocab_prompt.as_str(),
            &self.settings.user_name,
            &self.settings.user_name_pronunciation,
        );
        match self.settings.asr_engine.as_str() {
            "nemotron" if crate::asr::models_present() => {
                let handle = match self.prewarmed_asr.lock() {
                    Ok(g) => g.clone(),
                    Err(e) => e.into_inner().clone(),
                }?;
                match handle {
                    crate::asr::LiveAsrHandle::Nemotron(h) => Some(crate::asr::LiveAsrSetup {
                        handle: crate::asr::LiveAsrHandle::Nemotron(h),
                        language: Some(self.settings.language_target.clone()),
                        bias,
                    }),
                    _ => None,
                }
            }
            "tinyasr" => {
                let hint = tiny_live_hint(&self.settings);
                if !crate::tiny_asr::ready_for(hint.as_deref()) {
                    return None;
                }
                let want = crate::tiny_asr::hint_code(hint.as_deref());
                let prewarmed = match self.prewarmed_asr.lock() {
                    Ok(g) => g.clone(),
                    Err(e) => e.into_inner().clone(),
                };
                let live = match prewarmed {
                    Some(crate::asr::LiveAsrHandle::TinyAsr(live))
                        if tiny_live_matches(&live, want.as_deref()) =>
                    {
                        live
                    }
                    _ => crate::tiny_asr::load_live(hint.as_deref(), 2).ok()?,
                };
                Some(crate::asr::LiveAsrSetup {
                    handle: crate::asr::LiveAsrHandle::TinyAsr(live),
                    language: None,
                    bias,
                })
            }
            _ => None,
        }
    }

    fn prewarm_asr(&self) {
        match self.prewarmed_asr.lock() {
            Ok(mut g) => *g = None,
            Err(e) => *e.into_inner() = None,
        }
        if matches!(self.settings.asr_engine.as_str(), "nemotron" | "tinyasr") {
            spawn_prewarm_asr(
                self.prewarmed_asr.clone(),
                self.settings.asr_engine.clone(),
                tiny_live_hint(&self.settings),
            );
        }
    }

    fn recheck_setup(&mut self) {
        self.setup = None;
        self.setup_rx = Some(spawn_setup_probe());
    }

    fn render_live_partial(&mut self, ui: &mut egui::Ui, data: &DetailData) {
        let stale = self
            .live_partial
            .0
            .map(|t| t.elapsed().as_millis() > 900)
            .unwrap_or(true);
        if stale {
            let mut items: Vec<(String, String, f64)> = Vec::new();
            for (file, speaker) in [("mic.partial.jsonl", "Me"), ("system.partial.jsonl", "Them")] {
                let spans_file = file.replace(".partial.jsonl", ".spans.partial.jsonl");
                let active_speaker = std::fs::read_to_string(data.dir.join(&spans_file))
                    .ok()
                    .and_then(|c| {
                        let mut last = None;
                        for line in c.lines() {
                            let v: serde_json::Value = serde_json::from_str(line).ok()?;
                            let s = v.get("speaker")?.as_u64()? as u32;
                            last = Some(s);
                        }
                        last.map(|s| format!("Speaker {}", s + 1))
                    });
                let speaker = active_speaker.as_deref().unwrap_or(speaker);
                if let Ok(content) = std::fs::read_to_string(data.dir.join(file)) {
                    for line in content.lines() {
                        if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
                let text = v.get("text").and_then(|t| t.as_str()).unwrap_or("").trim();
                let start = v.get("start").and_then(|t| t.as_f64()).unwrap_or(0.0);
                if !text.is_empty() {
                    items.push((speaker.to_string(), text.to_string(), start));
                }
                        }
                    }
                }
            }
            items.sort_by(|a, b| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal));
            self.live_partial = (Some(std::time::Instant::now()), items);
        }
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(crate::i18n::tr(self.lang, crate::i18n::T::TranscribingLive))
                    .small()
                    .color(theme::cur().amber),
            );
            let phase = (std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() / 500)
                .unwrap_or(0)
                % 3) as usize;
            let dots = "•".repeat(1 + phase);
            ui.label(RichText::new(dots).small().color(theme::cur().amber));
        });
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
        let user_name = self.settings.user_name.trim().to_string();
        let view_right = ui.clip_rect().right();
        let row_left = ui.cursor().min.x;
        let row_w = (view_right - row_left).max(100.0);
        let bubble_w = (row_w * 0.618).max(200.0).min(row_w);
        let pane_bottom = ui.ctx().content_rect().bottom() + 2000.0;
        let items = self.live_partial.1.clone();
        let mut grouped: Vec<(String, String, f64)> = Vec::new();
        for (speaker, text, start) in items {
            if let Some(last) = grouped.last_mut() {
                if last.0 == speaker {
                    last.1 = format!("{} {}", last.1, text);
                    continue;
                }
            }
            grouped.push((speaker, text, start));
        }
        for (speaker, text, start) in grouped {
            let is_user = speaker == "Me";
            let display = if is_user && !user_name.is_empty() { user_name.clone() } else { speaker.clone() };
            let col_left = if is_user { view_right - bubble_w } else { row_left };
            ui.scope_builder(
                egui::UiBuilder::new().max_rect(egui::Rect::from_min_max(
                    egui::pos2(col_left, ui.cursor().min.y),
                    egui::pos2(col_left + bubble_w, pane_bottom),
                )),
                |ui| {
                    ui.set_width(bubble_w);
                    ui.label(
                        RichText::new(format!("{} · {}", display, crate::session::fmt_duration(start)))
                .small()
                .color(theme::cur().label_secondary),
                    );
                    let content_max = (bubble_w - 2.0 * BUBBLE_PAD).max(80.0);
                    let text_w = text_width_px(ui, &text, &egui::TextStyle::Body.resolve(ui.style())).min(content_max);
                    let frame_w = (text_w + 2.0 * BUBBLE_PAD).min(bubble_w);
                    let frame_left = if is_user { col_left + bubble_w - frame_w } else { col_left };
                    ui.scope_builder(
                        egui::UiBuilder::new().max_rect(egui::Rect::from_min_max(
                            egui::pos2(frame_left, ui.cursor().min.y),
                            egui::pos2(frame_left + frame_w, pane_bottom),
                        )),
                        |ui| {
                            bubble_frame(
                                ui,
                                frame_w,
                                if is_user { theme::cur().user_bubble_bg } else { theme::cur().bg_card },
                                egui::Stroke::NONE,
                                |ui| {
                                    let col = if is_user { theme::cur().user_bubble_fg } else { theme::cur().label };
                                    ui.label(RichText::new(text).color(col));
                                },
                            );
                        },
                    );
                },
            );
            if is_user {
            }
        }
    }

    fn profile_editor_modal(&mut self, ui: &mut egui::Ui) {
        use crate::i18n::T;
        let Some(mut draft) = self.profile_editor.take() else { return };
        let lang = self.lang;
        let is_new = draft.original_name.is_none();
        let title = if is_new {
            crate::i18n::tr(lang, T::NewProfileTitle)
        } else {
            crate::i18n::tr(lang, T::EditProfileTitle)
        };
        let mut keep_open = true;
        egui::Modal::new(egui::Id::new("llm-profile-editor-modal"))
            .frame(ui.native_frame(native_theme_egui::Surface::Dialog))
            .backdrop_color(egui::Color32::from_black_alpha(90))
            .show(ui.ctx(), |ui| {
                ui.native_set_style(native_theme_egui::Role::Dialog, Default::default());
                ui.set_width(capped_width(ui.available_width(), 400.0));
                ui.label(RichText::new(title).text_style(egui::TextStyle::Heading).color(theme::cur().label).strong());
                ui.add_space(8.0);
                field_label(ui, crate::i18n::tr(lang, T::ProfileNameLabel));
                input_scoped(ui, |ui| ui.add(
                    egui::TextEdit::singleline(&mut draft.profile.name)
                        .desired_width(f32::INFINITY)
                        .margin(egui::Margin::symmetric(10, 12))
                        .hint_text("kimi / local-granite"),
                ));
                field_label(ui, crate::i18n::tr(lang, T::ApiFormatLabel));
                let cur_fmt = draft.profile.api_format.clone();
                input_scoped(ui, |ui| {
                    egui::ComboBox::from_id_salt("profile-editor-format")
                        .width(ui.available_width())
                        .selected_text(if cur_fmt == "anthropic" { "Anthropic (Messages API)" } else { "OpenAI-compatible" })
                        .show_ui(ui, |ui| {
                            for (code, label) in [("openai", "OpenAI-compatible"), ("anthropic", "Anthropic (Messages API)")] {
                                if ui.selectable_label(cur_fmt == code, label).clicked() {
                                    draft.profile.api_format = code.to_string();
                                }
                            }
                        });
                });
                field_label(ui, crate::i18n::tr(lang, T::BaseUrl));
                input_scoped(ui, |ui| ui.add(
                    egui::TextEdit::singleline(&mut draft.profile.base_url)
                        .desired_width(f32::INFINITY)
                        .margin(egui::Margin::symmetric(10, 12))
                        .hint_text(if cur_fmt == "anthropic" { "https://api.anthropic.com" } else { "https://api.kimi.com/coding/v1" }),
                ));
                field_label(ui, crate::i18n::tr(lang, T::Model));
                input_scoped(ui, |ui| ui.add(
                    egui::TextEdit::singleline(&mut draft.profile.model)
                        .desired_width(f32::INFINITY)
                        .margin(egui::Margin::symmetric(10, 12))
                        .hint_text(if cur_fmt == "anthropic" { "claude-sonnet-4-5" } else { "kimi-for-coding" }),
                ));
                field_label(ui, crate::i18n::tr(lang, T::ApiKey));
                input_scoped(ui, |ui| ui.add(
                    egui::TextEdit::singleline(&mut draft.profile.api_key)
                        .password(true)
                        .desired_width(f32::INFINITY)
                        .margin(egui::Margin::symmetric(10, 12))
                        .hint_text("sk-…"),
                ));
                ui.add_space(12.0);
                let valid = !draft.profile.name.trim().is_empty()
                    && !draft.profile.base_url.trim().is_empty()
                    && !draft.profile.model.trim().is_empty();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(crate::i18n::tr(lang, T::Cancel))
                                .min_size(egui::vec2(crate::ui_theme::MODAL_BTN_MIN_W, ui.spacing().interact_size.y)),
                        )
                        .clicked()
                    {
                        keep_open = false;
                    }
                    let submit_label = if is_new {
                        crate::i18n::tr(lang, T::CreateBtn)
                    } else {
                        crate::i18n::tr(lang, T::Save)
                    };
                    if ui
                        .add_enabled(
                            valid,
                            egui::Button::new(RichText::new(submit_label).color(egui::Color32::WHITE).strong())
                                .fill(theme::cur().accent)
                                .min_size(egui::vec2(crate::ui_theme::MODAL_BTN_PRIMARY_W, ui.spacing().interact_size.y)),
                        )
                        .clicked()
                    {
                        if self.settings.upsert_llm_profile(draft.original_name.as_deref(), draft.profile.clone()) {
                            let _ = self.settings.save();
                            keep_open = false;
                        }
                    }
                });
            });
        if keep_open {
            self.profile_editor = Some(draft);
        }
    }

    fn delete_dialog(&mut self, ui: &mut egui::Ui) {
        use crate::i18n::T;
        use crate::session::DeleteChoice;
        let Some(dir) = self.delete_target.clone() else { return };
        let lang = self.lang;
        let (mut confirm, mut cancel) = (false, false);
        let meta_line = self
            .sessions
            .iter()
            .find(|s| s.dir == dir)
            .and_then(|s| s.meta.as_ref())
            .map(|m| {
                format!(
                    "{} · {}",
                    crate::humantime::relative_title(lang, &m.started_at, crate::humantime::now_local()),
                    crate::humantime::human_duration(m.duration_s())
                )
            })
            .unwrap_or_else(|| pretty_name(&dir.file_name().unwrap_or_default().to_string_lossy()));
        egui::Modal::new(egui::Id::new("delete-recording-modal"))
            .frame(ui.native_frame(native_theme_egui::Surface::Dialog))
            .backdrop_color(egui::Color32::from_black_alpha(90))
            .show(ui.ctx(), |ui| {
                ui.native_set_style(native_theme_egui::Role::Dialog, Default::default());
                ui.set_width(capped_width(ui.available_width(), 380.0));
                ui.label(
                    RichText::new(crate::i18n::tr(lang, T::DeleteTitle))
                        .text_style(egui::TextStyle::Heading)
                        .color(theme::cur().label)
                        .strong(),
                );
                ui.add_space(2.0);
                ui.label(RichText::new(meta_line).small().color(theme::cur().label_secondary));
                ui.add_space(8.0);
                check_scoped(ui, false, |ui| {
                    ui.spacing_mut().icon_width = 16.0;
                    ui.spacing_mut().icon_width_inner = 8.0;
                    ui.spacing_mut().item_spacing.y = 6.0;
                    let label_col = theme::cur().label;
                    let accent = theme::cur().accent;
                    let widgets = &mut ui.visuals_mut().widgets;
                    widgets.inactive.bg_stroke = egui::Stroke::new(1.5, label_col);
                    widgets.hovered.bg_stroke = egui::Stroke::new(1.6, label_col);
                    widgets.active.bg_stroke = egui::Stroke::new(1.6, accent);
                    widgets.active.fg_stroke = egui::Stroke::new(1.0, accent);
                    ui.radio_value(&mut self.delete_choice, DeleteChoice::Summary, crate::i18n::tr(lang, T::DeleteChoiceSummary));
                    ui.radio_value(&mut self.delete_choice, DeleteChoice::SummaryTranscript, crate::i18n::tr(lang, T::DeleteChoiceSummaryTranscript));
                    ui.radio_value(&mut self.delete_choice, DeleteChoice::All, crate::i18n::tr(lang, T::DeleteChoiceAll));
                });
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(crate::i18n::tr(lang, T::Cancel))
                                .min_size(egui::vec2(crate::ui_theme::MODAL_BTN_MIN_W, ui.spacing().interact_size.y)),
                        )
                        .clicked()
                    {
                        cancel = true;
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(crate::i18n::tr(lang, T::Delete))
                                    .color(egui::Color32::WHITE)
                                    .strong(),
                            )
                            .fill(theme::cur().danger_button_bg)
                            .min_size(egui::vec2(crate::ui_theme::MODAL_BTN_PRIMARY_W, ui.spacing().interact_size.y)),
                        )
                        .clicked()
                    {
                        confirm = true;
                    }
                });
            });
        if confirm {
            match crate::session::execute_delete(&dir, self.delete_choice) {
                Ok(()) => {
                    self.banner = Some((
                        format!(
                            "{}: {}",
                            crate::i18n::tr(lang, T::DeletedBanner),
                            pretty_name(&dir.file_name().unwrap_or_default().to_string_lossy())
                        ),
                        true,
                    ));
                    if matches!(&self.view, View::Detail(d) if d.dir == dir) {
                        self.view = View::List;
                    }
                    self.sessions = crate::session::scan_sessions(&self.root);
                    self.invalidate_index();
                }
                Err(e) => {
                    self.banner = Some((format!("{}: {e}", crate::i18n::tr(lang, T::DeleteTitle)), false));
                }
            }
            self.delete_target = None;
        }
        if cancel {
            self.delete_target = None;
        }
    }

    fn setup_dialog(&mut self, ui: &mut egui::Ui) {
        if self.setup.is_none() {
            return;
        }
        use crate::i18n::T;
        use crate::setup::Missing;
        let lang = self.lang;
        let (mut install, mut recheck, mut close, mut open_python) = (false, false, false, false);
        egui::Window::new(crate::i18n::tr(lang, T::SetupTitle))
                    .order(egui::Order::Foreground)
                    .frame(ui.native_frame(native_theme_egui::Surface::Dialog))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .constrain_to(ui.ctx().content_rect())
            .show(ui.ctx(), |ui| {
                ui.native_set_style(native_theme_egui::Role::Dialog, Default::default());
                let Some(setup) = self.setup.as_mut() else { return };
                ui.set_width(capped_width(ui.available_width(), crate::ui_theme::DIALOG_MAX_WIDTH));
                ui.label(crate::i18n::tr(lang, T::SetupIntro));
                for m in &setup.missing {
                    let key = match m {
                        Missing::Python => T::SetupMissingPython,
                        Missing::FasterWhisper => T::SetupMissingPip,
                        Missing::Runtime => T::SetupMissingRuntime,
                        Missing::Models => T::SetupMissingModels,
                        Missing::NativeAsr => T::SetupMissingNativeAsr,
                        Missing::TinyAsr => T::SetupMissingTinyAsr,
                        Missing::Sortformer => T::SetupMissingSortformer,
                    };
                    ui.label(format!("• {}", crate::i18n::tr(lang, key)));
                }
                let python_blocked = self.settings.asr_engine == "whisper"
                    && setup.missing.contains(&Missing::Python)
                    && !setup.winget;
                if python_blocked {
                    ui.label(
                        RichText::new(crate::i18n::tr(lang, T::SetupPythonManual)).color(theme::cur().amber),
                    );
                    if ui.button("python.org").clicked() {
                        open_python = true;
                    }
                }
                if setup.running {
                    match setup.pct {
                        Some(p) => {
                            ui.add(
                                egui::ProgressBar::new(p as f32 / 100.0).show_percentage(),
                            );
                        }
                        None => {
                            ui.add(egui::ProgressBar::new(1.0).animate(true));
                        }
                    }
                }
                for line in &setup.log {
                    ui.label(RichText::new(line).small().color(theme::cur().label_secondary));
                }
                if let Some(e) = &setup.failed {
                    ui.label(
                        RichText::new(format!(
                            "{}: {e}",
                            crate::i18n::tr(lang, T::SetupFailedPrefix)
                        ))
                        .color(theme::cur().text_danger),
                    );
                }
                ui.horizontal_wrapped(|ui| {
                    let label = if setup.failed.is_some() {
                        crate::i18n::tr(lang, T::SetupRetry)
                    } else {
                        crate::i18n::tr(lang, T::SetupInstall)
                    };
                    if capped_button(
                        ui,
                        !setup.running && !python_blocked,
                        egui::Button::new(label), crate::ui_theme::DIALOG_BUTTON_MAX_WIDTH)
                    .clicked()
                    {
                        install = true;
                    }
                    if capped_button(
                        ui,
                        !setup.running,
                        egui::Button::new(crate::i18n::tr(lang, T::SetupRecheck)), crate::ui_theme::DIALOG_BUTTON_MAX_WIDTH)
                    .clicked()
                    {
                        recheck = true;
                    }
                    if capped_button(
                        ui,
                        !setup.running,
                        egui::Button::new(crate::i18n::tr(lang, T::SetupClose)), crate::ui_theme::DIALOG_BUTTON_MAX_WIDTH)
                    .clicked()
                    {
                        close = true;
                    }
                });
            });
        if install {
            self.start_setup_install();
        }
        if recheck {
            self.recheck_setup();
        }
        if close {
            self.setup = None;
        }
        if open_python {
            open_path(std::path::Path::new("https://www.python.org/downloads/"));
        }
    }

    fn start_install_toggle(&mut self) {
        let Some(layout) = crate::install::layout_from_env() else {
            self.banner = Some((crate::i18n::tr(self.lang, crate::i18n::T::InstallEnvMissing).into(), false));
            return;
        };
        let detected = crate::install::detect(&layout);
        let steps = match crate::install::status(&layout, &detected) {
            crate::install::Status::NotInstalled => crate::install::plan_install(&layout, &detected),
            crate::install::Status::Installed { running_from_install } => {
                crate::install::plan_uninstall(&layout, running_from_install)
            }
        };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(crate::install::run(steps).map_err(|e| e.to_string()));
        });
        self.install_rx = Some(rx);
        self.banner = Some((crate::i18n::tr(self.lang, crate::i18n::T::Working).into(), true));
    }

    fn handle_events(&mut self) {
        while let Ok(ev) = self.meeting_rx.try_recv() {
            use crate::meeting::MeetingEvent;
            match ev {
                MeetingEvent::Started { app, title, .. } => {
                    let app_key = crate::meeting::meeting_app_key(&app);
                    let rejoin = title
                        .as_deref()
                        .and_then(|t| crate::linked::find_rejoin_parent(&self.sessions, app_key, t, chrono::Local::now()));
                    let mut meeting_ctx = crate::recorder::SessionContext {
                        title: title.clone().filter(|t| !t.trim().is_empty()),
                        meeting_app: Some(app_key.to_string()),
                        continues_from: None,
                        meeting_title: title.clone().filter(|t| !t.trim().is_empty()),
                    };
                    let auto = crate::meeting::should_auto_record(
                        self.settings.auto_record_meetings,
                        self.settings.detect_meetings,
                        self.meeting_auto_recorded,
                        self.recorder.state() == State::Idle,
                    );
                    if auto {
                        self.meeting_auto_recorded = true;
                        let app_name = crate::meeting::meeting_app_name(&app);
                        if let Some(m) = &rejoin {
                            meeting_ctx.continues_from = Some(m.parent_name.clone());
                        }
                        self.pending_ctx = Some(meeting_ctx);
                        self.start_recording();
                        let msg = if let Some(m) = &rejoin {
                            crate::i18n::tr(self.lang, crate::i18n::T::LinkedAsPartBanner)
                                .replace("{n}", &m.part_number.to_string())
                                .replace("{title}", title.as_deref().unwrap_or(""))
                        } else {
                            crate::i18n::tr(self.lang, crate::i18n::T::AutoRecordedFmt)
                                .replace("{app}", &app_name)
                        };
                        self.set_banner(msg, true);
                    } else {
                        self.pending_ctx = Some(meeting_ctx);
                        self.rejoin_offer = rejoin;
                    }
                    self.active_meeting = Some(app);
                    self.meeting_ended = false;
                    if self.recorder.state() != State::Idle {
                        self.auto_stop.warned_at = None;
                        self.silence_warning = None;
                        let msg = crate::i18n::tr(self.lang, crate::i18n::T::MeetingRejoined).to_string();
                        self.set_banner(msg, true);
                    }
                    self.meeting_prompt_dismissed = false;
                    self.meeting_roster.clear();
                    self.ctx.request_repaint();
                }
                MeetingEvent::Roster { names, .. } => {
                    self.meeting_roster = names;
                }
                MeetingEvent::ActiveSpeaker { .. } => {}
                MeetingEvent::Ended { .. } => {
                    self.meeting_ended = true;
                    self.meeting_auto_recorded = false;
                    if self.recorder.state() == State::Idle {
                        self.active_meeting = None;
                    }
                }
            }
        }
        if let Some(rx) = &self.setup_rx {
            if let Ok((python_bin, probes)) = rx.try_recv() {
                self.setup_rx = None;
                let missing = crate::setup::missing(&probes);
                if missing.is_empty() {
                    if self.settings.python_path.trim().is_empty() {
                        if let Some(bin) = python_bin.filter(|b| b != "python") {
                            self.settings.python_path = bin;
                            let _ = self.settings.save();
                        }
                    }
                } else {
                    self.setup = Some(SetupUi::new(missing, python_bin));
                }
            }
        }
        if let Some(setup) = &mut self.setup {
            let mut done = false;
            if let Some(rx) = &setup.events {
                loop {
                    let ev = match rx.try_recv() {
                        Ok(ev) => ev,
                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            setup.running = false;
                            if setup.failed.is_none() {
                                setup.failed = Some("setup worker stopped unexpectedly".into());
                            }
                            break;
                        }
                    };
                    {
                    match ev {
                        crate::setup::SetupEvent::Step(msg) => {
                            setup.pct = None;
                            setup.log.push(setup_msg_text(self.lang, &msg));
                        }
                        crate::setup::SetupEvent::DownloadPct { name, pct } => {
                            setup.pct = pct;
                            setup.log.push(match pct {
                                Some(p) => format!("{name}: {p}%"),
                                None => format!("{name}: …"),
                            });
                        }
                        crate::setup::SetupEvent::Done => done = true,
                        crate::setup::SetupEvent::Failed(e) => {
                            setup.running = false;
                            setup.failed = Some(e);
                        }
                    }
                    }
                }
                let overflow = setup.log.len().saturating_sub(5);
                if overflow > 0 {
                    setup.log.drain(..overflow);
                }
            }
            if done {
                self.setup = None;
                self.setup_rx = Some(spawn_setup_probe());
                self.banner = Some((crate::i18n::tr(self.lang, crate::i18n::T::SetupDone).to_string(), true));
            }
        }
        if let Some(rx) = &self.install_rx {
            if let Ok(res) = rx.try_recv() {
                self.install_rx = None;
                match res {
                    Ok(out) => {
                        self.banner = Some((
                            match out.kind {
                                crate::install::OutcomeKind::Installed => {
                                    crate::i18n::tr(self.lang, crate::i18n::T::InstalledOk)
                                }
                                crate::install::OutcomeKind::Uninstalled => {
                                    crate::i18n::tr(self.lang, crate::i18n::T::UninstalledOk)
                                }
                            }
                            .to_string(),
                            true,
                        ));
                        self.install_status = install_status_now();
                        self.quit_after_install = out.quit;
                    }
                    Err(e) => {
                        self.banner = Some((
                            format!("{}: {e}", crate::i18n::tr(self.lang, crate::i18n::T::InstallFailed)),
                            false,
                        ))
                    }
                }
            }
        }
        while let Ok(index) = self.index_rx.try_recv() {
            self.index_building = false;
            self.content_index = Some(index);
            self.refresh_content_hits();
        }
        while let Ok((dir, result)) = self.sum_done_rx.try_recv() {
            self.sum_status.remove(&dir);
            crate::session::clear_job_lock(&dir);
            match result {
                Ok(_) => {
                    self.sessions = crate::session::scan_sessions(&self.root);
                    if matches!(&self.view, View::Detail(d) if d.dir == dir) {
                        self.open_detail(dir.clone());
                    }
                    self.invalidate_index();
                }
                Err(e) => {
                    self.banner = Some((
                        format!("{}: {e}", crate::i18n::tr(self.lang, crate::i18n::T::SummarizeFailed)),
                        false,
                    ))
                }
            }
        }
        while let Ok((dir, msg)) = self.job_progress_rx.try_recv() {
            if let Some(job) = self.jobs.get_mut(&dir) {
                if let JobState::Running { base_s, cur_s, stage, .. } = &mut job.state {
                    match msg {
                        TranscribeProgress::TrackStart => {
                            *base_s += *cur_s;
                            *cur_s = 0.0;
                            *stage = None;
                        }
                        TranscribeProgress::AsrProgress { secs } => *cur_s = secs,
                        TranscribeProgress::Stage(s) => *stage = Some(s.clone()),
                    }
                }
            }
            let pct = self.jobs.get(&dir).and_then(|j| j.fraction()).unwrap_or(0.0);
            let step = (pct * 20.0) as u32;
            let key = ("joblock-step", dir.clone());
            let last = self.lock_steps.get(&key).copied().unwrap_or(u32::MAX);
            if last != step {
                self.lock_steps.insert(key, step);
                crate::session::write_job_lock(&dir, "transcribe", pct);
            }
        }
        while let Ok((dir, result)) = self.transcribe_done_rx.try_recv() {
            self.jobs.remove(&dir);
            match result {
                Ok(_) => {
                    crate::session::clear_job_lock(&dir);
                    self.lock_steps.remove(&("joblock-step", dir.clone()));
                    let _ = crate::session::update_meta(&dir, |m| m.transcript_edits.clear());
                    if matches!(&self.view, View::Detail(d) if d.dir == dir) {
                        self.open_detail(dir.clone());
                    }
                    if self.settings.auto_notes {
                        self.start_summarize(dir.clone());
                    }
                }
                Err(e) if e.contains("cancelled") => {
                    crate::session::clear_job_lock(&dir);
                    self.lock_steps.remove(&("joblock-step", dir.clone()));
                }
                Err(e) => {
                    crate::session::clear_job_lock(&dir);
                    self.lock_steps.remove(&("joblock-step", dir.clone()));
                    self.banner = Some((
                        format!("{}: {e}", crate::i18n::tr(self.lang, crate::i18n::T::TranscribeFailed)),
                        false,
                    ))
                }
            }
            self.pump_queue();
        }
        for ev in self.recorder.poll() {
            match ev {
                Event::DevicesScanned { mics, systems } => {
                    self.mics = mics;
                    self.systems = systems;
                }
                Event::TrackStarted(kind, device) => {
                    self.active_devices.insert(kind, device);
                    self.track_errors.remove(&kind);
                }
                Event::TrackError(kind, msg) => {
                    self.track_errors.insert(kind, msg);
                }
                Event::Level(kind, peak) => {
                    self.levels.insert(kind, peak);
                }
                Event::Progress(kind, secs, bytes) => {
                    self.progress.insert(kind, (secs, bytes));
                }
                Event::TrackFinished(..) => {}
                Event::Error(msg) => {
                    self.banner = Some((msg, false));
                    if self.quit_when_stopped {
                        self.finish_quit();
                    }
                }
                Event::Stopped => {
                    if self.quit_when_stopped {
                        self.finish_quit();
                    }
                    self.levels.clear();
                    self.progress.clear();
                    self.active_devices.clear();
                    self.sessions = scan_sessions(&self.root);
                    self.invalidate_index();
                    if self.settings.auto_notes {
                        let newest = self
                            .sessions
                            .first()
                            .filter(|s| {
                                s.meta.is_some() && !s.dir.join("transcript.md").is_file()
                            })
                            .map(|s| s.dir.clone());
                        if let Some(dir) = newest {
                            self.start_transcribe(dir);
                        }
                    }
                }
            }
        }
    }

    /// Queue a transcription; at most MAX_PARALLEL run at once.
    fn start_tune(&mut self) {
        use crate::i18n::T;
        if self.tune_rx.is_some() {
            return;
        }
        if !self.jobs.is_empty() {
            self.set_banner(crate::i18n::tr(self.lang, T::TuneBusy).to_string(), false);
            return;
        }
        let python = {
            let p = self.settings.python_path.trim().to_string();
            if p.is_empty() { "python".to_string() } else { p }
        };
        let script = match crate::transcribe::find_tune_script() {
            Ok(s) => s,
            Err(e) => {
                self.set_banner(e.to_string(), false);
                return;
            }
        };
        let model = self.settings.whisper_model.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let (ptx, prx) = std::sync::mpsc::channel();
        self.tune_rx = Some(rx);
        self.tune_prog_rx = Some(prx);
        self.tune_status = Some(crate::i18n::tr(self.lang, T::TuneRunning).replace("{label}", &model));
        std::thread::spawn(move || {
            use std::process::Stdio;
            let mut cmd = std::process::Command::new(&python);
            crate::proc::hide_console(&mut cmd);
            cmd.arg(&script).arg("--model").arg(&model)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            let res = (|| -> Result<(crate::tune::TuneCandidate, f64), String> {
                let mut child = cmd.spawn().map_err(|e| format!("{e}"))?;
                if let Some(err) = child.stderr.take() {
                    std::thread::spawn(move || {
                        crate::transcribe::read_pipe_lines(err, |l| {
                            if let Some(js) = l.strip_prefix("TUNE ") {
                                if let Ok(v) = serde_json::from_str::<serde_json::Value>(js) {
                                    if let Some(label) = v.get("label").and_then(|x| x.as_str()) {
                                        let _ = ptx.send(label.to_string());
                                    }
                                }
                            }
                        });
                    });
                }
                let mut result_line = None;
                if let Some(out) = child.stdout.take() {
                    crate::transcribe::read_pipe_lines(out, |l| {
                        if l.starts_with("RESULT ") {
                            result_line = Some(l);
                        }
                    });
                }
                let status = child.wait().map_err(|e| format!("{e}"))?;
                let Some(line) = result_line else {
                    return Err(format!("exit {status}"));
                };
                let v: serde_json::Value = serde_json::from_str(line.trim_start_matches("RESULT ")).map_err(|e| format!("{e}"))?;
                let get_u = |k: &str| v.get(k).and_then(|x| x.as_u64()).unwrap_or(0) as u32;
                let get_f = |k: &str| v.get(k).and_then(|x| x.as_f64()).unwrap_or(0.0);
                let cand = crate::tune::TuneCandidate {
                    cpu_threads: get_u("cpu_threads"),
                    beam_size: get_u("beam_size"),
                    batch_size: get_u("batch_size"),
                };
                Ok((cand, get_f("speedup")))
            })();
            let _ = tx.send(res);
        });
    }

    fn pump_tune(&mut self, ctx: &egui::Context) {
        if let Some(prx) = &self.tune_prog_rx {
            if let Ok(label) = prx.try_recv() {
                let lang = self.lang;
                self.tune_status = Some(crate::i18n::tr(lang, crate::i18n::T::TuneRunning).replace("{label}", &label));
                ctx.request_repaint();
            }
        }
        let done = self.tune_rx.as_ref().and_then(|rx| rx.try_recv().ok());
        if let Some(res) = done {
            self.tune_rx = None;
            self.tune_prog_rx = None;
            match res {
                Ok((cand, speedup)) => {
                    self.settings.whisper_cpu_threads = cand.cpu_threads;
                    self.settings.whisper_beam_size = cand.beam_size;
                    self.settings.whisper_batch_size = cand.batch_size;
                    let msg = crate::i18n::tr(self.lang, crate::i18n::T::TuneDoneFmt)
                        .replace("{threads}", &cand.cpu_threads.to_string())
                        .replace("{beam}", &cand.beam_size.to_string())
                        .replace("{batch}", &cand.batch_size.to_string())
                        .replace("{speedup}", &format!("{speedup:.2}"));
                    self.tune_status = Some(msg.clone());
                    self.set_banner(msg, true);
                }
                Err(e) => {
                    let msg = format!("{}: {e}", crate::i18n::tr(self.lang, crate::i18n::T::TuneFailed));
                    self.tune_status = Some(msg.clone());
                    self.set_banner(msg, false);
                }
            }
        }
    }

    fn start_transcribe(&mut self, dir: PathBuf) {
        if self.jobs.contains_key(&dir) {
            return;
        }
        let job = Job {
            cancel: Arc::new(AtomicBool::new(false)),
            pause: Arc::new(AtomicBool::new(false)),
            cancelling: false,
            state: JobState::Queued,
        };
        crate::session::write_job_lock(&dir, "transcribe", 0.0);
        self.jobs.insert(dir.clone(), job);
        if self.running_count() < MAX_PARALLEL {
            self.spawn_job(dir);
        } else {
            self.job_queue.push(dir);
        }
    }

    fn running_count(&self) -> usize {
        self.jobs.values().filter(|j| matches!(j.state, JobState::Running { .. })).count()
    }

    fn spawn_job(&mut self, dir: PathBuf) {
        let total_s = std::fs::read_to_string(dir.join("meta.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<SessionMeta>(&s).ok())
            .map(|m| m.tracks.iter().map(|(_, t)| t.duration_s).sum::<f64>())
            .unwrap_or(0.0);
        let Some(job) = self.jobs.get_mut(&dir) else { return };
        job.state = JobState::Running { base_s: 0.0, cur_s: 0.0, total_s, paused: false, stage: None };
        let cancel = job.cancel.clone();
        let pause = job.pause.clone();
        let tx = self.transcribe_done_tx.clone();
        let ptx = self.job_progress_tx.clone();
        let vocab_override = {
            let v = self.settings.vocab_prompt.trim().to_string();
            if v.is_empty() { None } else { Some(v) }
        };
        let user_name = {
            let n = self.settings.user_name.trim().to_string();
            if n.is_empty() {
                None
            } else {
                Some((n, self.settings.user_name_pronunciation.trim().to_string()))
            }
        };
        let python = {
            let p = self.settings.python_path.trim().to_string();
            if p.is_empty() { None } else { Some(p) }
        };
        let asr_engine = self.settings.asr_engine.clone();
        let language = if self.settings.language_target == "auto" {
            None
        } else {
            Some(self.settings.language_target.clone())
        };
        let model = self.settings.whisper_model.clone();
        let cpu_threads = self.settings.whisper_cpu_threads;
        let beam_size = self.settings.whisper_beam_size;
        let batch_size = self.settings.whisper_batch_size;
        std::thread::spawn(move || {
            let opts = crate::transcribe::TranscribeOptions {
                cancel: Some(cancel),
                pause: Some(pause),
                progress: Some(ptx),
                vocab_text: vocab_override,
                user_name,
                python,
                asr_engine,
                language,
                model,
                cpu_threads,
                beam_size,
                batch_size,
            };
            let mut log = |_line: String| {};
            let res = crate::transcribe::transcribe_session_auto(&dir, &opts, true, &mut log)
                .map(|(md, _)| md)
                .map_err(|e| e.to_string());
            let _ = tx.send((dir, res));
        });
    }

    fn pump_queue(&mut self) {
        while self.running_count() < MAX_PARALLEL {
            let Some(next) = self.job_queue.first().cloned() else { break };
            self.job_queue.retain(|d| d != &next);
            if self.jobs.contains_key(&next) {
                self.spawn_job(next);
            }
        }
    }

    fn start_recording(&mut self) {
        self.silence.reset(std::time::Instant::now());
        self.auto_stop.warned_at = None;
        self.track_errors.clear();
        self.levels.clear();
        self.progress.clear();
        if let Err(e) = self
            .recorder
            .start(
                &self.root,
                self.sel_mic.clone(),
                self.sel_sys.clone(),
                self.live_asr_setup(),
                self.pending_ctx.take(),
            )
        {
            self.banner = Some((format!("could not start recording: {e}"), false));
        }
    }

    fn record_card(&mut self, ui: &mut egui::Ui) {
        let state = self.recorder.state();
        let panel_w = capped_width(ui.available_width(), crate::ui_theme::RECORD_PANEL_MAX_WIDTH);
        let origin = ui.cursor().min;
        ui.scope_builder(
            egui::UiBuilder::new().max_rect(egui::Rect::from_min_max(
                origin,
                egui::pos2(origin.x + panel_w, ui.ctx().content_rect().bottom()),
            )),
            |ui| {
        egui::Frame::group(ui.style())
            .fill(theme::cur().bg_card)
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if state == State::Idle
                    && !self.meeting_prompt_dismissed
                    && let Some(app) = self.active_meeting.clone()
                {
                    let app_name = match app {
                        crate::meeting::MeetingApp::Teams => "Microsoft Teams".to_string(),
                        crate::meeting::MeetingApp::Meet => "Google Meet".to_string(),
                        crate::meeting::MeetingApp::Zoom => "Zoom".to_string(),
                        crate::meeting::MeetingApp::Slack => "Slack".to_string(),
                        crate::meeting::MeetingApp::Other(n) => n,
                    };
                    let offer = self.rejoin_offer.clone();
                    let prompt = if let Some(m) = &offer {
                        crate::i18n::tr(self.lang, crate::i18n::T::RejoinPromptFmt)
                            .replace("{title}", self.pending_ctx.as_ref().and_then(|c| c.title.as_deref()).unwrap_or(&app_name))
                            .replace("{gap}", &crate::linked::format_gap(m.gap_s))
                            .replace("{n}", &m.part_number.to_string())
                    } else {
                        crate::i18n::tr(self.lang, crate::i18n::T::MeetingStartPrompt)
                            .replace("{app}", &app_name)
                    };
                    ui.label(prompt);
                    ui.horizontal_wrapped(|ui| {
                        let primary_label = if let Some(m) = &offer {
                            crate::i18n::tr(self.lang, crate::i18n::T::LinkAsPartBtn)
                                .replace("{n}", &m.part_number.to_string())
                        } else {
                            crate::i18n::tr(self.lang, crate::i18n::T::MeetingStartBtn).to_string()
                        };
                        if ui.button(primary_label).clicked() {
                            self.meeting_prompt_dismissed = true;
                            if let (Some(m), Some(ctx)) = (&offer, &mut self.pending_ctx) {
                                ctx.continues_from = Some(m.parent_name.clone());
                            }
                            self.rejoin_offer = None;
                            self.start_recording();
                        }
                        if offer.is_some() {
                            if ui.button(crate::i18n::tr(self.lang, crate::i18n::T::RecordSeparatelyBtn)).clicked() {
                                self.meeting_prompt_dismissed = true;
                                if let Some(ctx) = &mut self.pending_ctx {
                                    ctx.continues_from = None;
                                }
                                self.rejoin_offer = None;
                                self.start_recording();
                            }
                        }
                        if ui.button(crate::i18n::tr(self.lang, crate::i18n::T::MeetingDismissBtn)).clicked() {
                            self.meeting_prompt_dismissed = true;
                            self.rejoin_offer = None;
                            self.pending_ctx = None;
                        }
                    });
                    ui.add_space(4.0);
                }
                match state {
                    State::Idle => self.idle_controls(ui),
                    State::Recording { paused } => self.recording_controls(ui, paused),
                    State::Stopping => {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new());
                            ui.label(RichText::new(crate::i18n::tr(self.lang, crate::i18n::T::FinalizingFiles)).color(theme::cur().label_secondary));
                        });
                    }
                }
            });
            },
        );
    }

    fn idle_controls(&mut self, ui: &mut egui::Ui) {
        let no_devices = self.mics.is_empty() && self.systems.is_empty();

        let open = collapse_header(
            ui,
            "record-panel-open",
            crate::i18n::tr(self.lang, crate::i18n::T::RecordingSection),
            crate::i18n::tr(self.lang, crate::i18n::T::TipCollapse),
            |_| {},
        );
        if open {
            egui::Grid::new("devices").num_columns(2).spacing([8.0, 8.0]).show(ui, |ui| {
                device_picker(ui, crate::i18n::tr(self.lang, crate::i18n::T::Microphone), &self.mics, &mut self.sel_mic, self.lang);
                device_picker(ui, crate::i18n::tr(self.lang, crate::i18n::T::SystemAudio), &self.systems, &mut self.sel_sys, self.lang);
            });
            let gap = ui.spacing().item_spacing.x;
            let half = ((ui.available_width() - gap) / 2.0).max(1.0);
            ui.horizontal(|ui| {
                let start_label = crate::i18n::tr(self.lang, crate::i18n::T::StartRecording);
                if capped_button(
                    ui,
                    !no_devices,
                    egui::Button::new(
                        RichText::new(start_label)
                            .text_style(egui::TextStyle::Heading)
                            .color(theme::cur().red),
                    ),
                    half,
                )
                .on_hover_text(crate::i18n::tr(self.lang, crate::i18n::T::TipStart))
                .clicked()
                {
                    self.start_recording();
                }
                if refresh_button(ui, half, crate::i18n::tr(self.lang, crate::i18n::T::MenuRefreshDevices).to_string()) {
                    self.recorder.scan_devices_async();
                }
            });
            if no_devices {
                ui.label(RichText::new(crate::i18n::tr(self.lang, crate::i18n::T::LookingForDevices)).small().color(theme::cur().label_secondary));
            }
        }
    }

    fn app_header(&mut self, ui: &mut egui::Ui) {

        ui.horizontal(|ui| {
            ui.label(RichText::new("Notes").text_style(egui::TextStyle::Heading).color(theme::cur().label).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {

                let menu_btn = ui.menu_button(RichText::new("•••"), |ui| {
                    menu_spacing(ui);
                    if ui.button(crate::i18n::tr(self.lang, crate::i18n::T::MenuOpenFolder)).clicked() {
                        open_path(&self.root);
                        ui.close();
                    }
                    ui.separator();
                    if ui.button(crate::i18n::tr(self.lang, crate::i18n::T::MenuSettings)).clicked() {
                        self.show_settings = true;
                        self.settings_just_opened = true;
                        ui.close();
                    }
                    ui.separator();
                    if ui
                        .add_enabled(
                            self.install_rx.is_none(),
                            egui::Button::new(crate::i18n::tr(
                                self.lang,
                                crate::install::entry_key(self.install_status),
                            )),
                        )
                        .clicked()
                    {
                        self.start_install_toggle();
                        ui.close();
                    }
                });
                menu_btn.response.on_hover_text(crate::i18n::tr(self.lang, crate::i18n::T::MenuHover));
            });
        });
        ui.add_space(8.0);
        if self.show_settings {
            let mut open = self.show_settings;
            egui::Window::new(crate::i18n::tr(self.lang, crate::i18n::T::SettingsTitle))
                .order(egui::Order::Foreground)
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .constrain_to(ui.ctx().content_rect())
                .frame(ui.native_frame(native_theme_egui::Surface::Window))
                .title_frame(ui.native_frame(native_theme_egui::Surface::WindowTitleBar))
                .show(ui.ctx(), |ui| {
                    ui.native_set_style(native_theme_egui::Role::Dialog, Default::default());
                    let lang = self.lang;
                    let mut scroll = egui::ScrollArea::vertical()
                        .max_height((ui.ctx().content_rect().height() - 220.0).max(280.0))
                        .auto_shrink([false, true])
                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded);
                    if self.settings_just_opened {
                        scroll = scroll.vertical_scroll_offset(0.0);
                        self.settings_just_opened = false;
                        ui.ctx().memory_mut(|m| m.stop_text_input());
                    }
                    scroll.show(ui, |ui| {
                            ui.set_width(547.2);
                            settings_header(ui, crate::i18n::tr(lang, crate::i18n::T::SettingsSectionApp));
                            ui.indent("settings-sec-app", |ui| {
                                    field_label(ui, crate::i18n::tr(lang, crate::i18n::T::ThemeLabel));
                                    let cur_theme_name = self.settings.theme.clone();
                                    let theme_label = match cur_theme_name.as_str() {
                                        "dark" => crate::i18n::tr(lang, crate::i18n::T::ThemeDark),
                                        "system" => crate::i18n::tr(lang, crate::i18n::T::ThemeSystem),
                                        "win11" => crate::i18n::tr(lang, crate::i18n::T::ThemeWin11Light),
                                        _ => crate::i18n::tr(lang, crate::i18n::T::ThemeDefault),
                                    };
                                    input_scoped(ui, |ui| {
                                        egui::ComboBox::from_id_salt("settings-theme")
                                        .selected_text(theme_label)
                                        .show_ui(ui, |ui| {
                                            for (code, key) in [
                                                ("system", crate::i18n::T::ThemeSystem),
                                                ("win11", crate::i18n::T::ThemeWin11Light),
                                                ("default", crate::i18n::T::ThemeDefault),
                                                ("dark", crate::i18n::T::ThemeDark),
                                            ] {
                                                if ui
                                                    .selectable_label(cur_theme_name == code, crate::i18n::tr(lang, key))
                                                    .clicked()
                                                {
                                                    self.settings.theme = code.to_string();
                                                    let _ = self.settings.save();
                                                    crate::native_ui::apply(
                                                        ui.ctx(),
                                                        crate::ui_theme::UiTheme::from_name(code),
                                                    );
                                                }
                                            }
                                        });
                                    });
                                    field_label(ui, crate::i18n::tr(lang, crate::i18n::T::LanguageLabel));
                                    let cur = self.settings.language.clone();
                                    let current_label = match cur.as_str() {
                                        "en" => "English",
                                        "fr" => "Français",
                                        _ => crate::i18n::tr(lang, crate::i18n::T::LangAuto),
                                    };
                                    input_scoped(ui, |ui| {
                                        egui::ComboBox::from_id_salt("settings-language")
                                        .selected_text(current_label)
                                        .show_ui(ui, |ui| {
                                            for (code, label) in [
                                                ("auto", crate::i18n::tr(lang, crate::i18n::T::LangAuto)),
                                                ("en", "English"),
                                                ("fr", "Français"),
                                            ] {
                                                if ui.selectable_label(cur == code, label).clicked() {
                                                    self.settings.language = code.to_string();
                                                    let _ = self.settings.save();
                                                    self.lang = crate::i18n::resolve(&self.settings.language);
                                                }
                                            }
                                        });
                                    });
                                    ui.add_space(6.0);
                                    let mut autostart_val = self.settings.launch_at_startup;
                                    let changed = check_scoped(ui, autostart_val, |ui| {
                                        ui.checkbox(
                                            &mut autostart_val,
                                            crate::i18n::tr(lang, crate::i18n::T::LaunchAtStartupLabel),
                                        )
                                        .changed()
                                    });
                                    if changed {
                                        self.apply_autostart(autostart_val);
                                    }
                            });
settings_header(ui, crate::i18n::tr(lang, crate::i18n::T::SettingsSectionYou));
                            ui.indent("settings-sec-you", |ui| {
                                    field_label(ui, crate::i18n::tr(lang, crate::i18n::T::UserNameLabel));
                                    input_scoped(ui, |ui| ui.add(
                                        egui::TextEdit::singleline(&mut self.settings.user_name)
                                            .desired_width(f32::INFINITY)
                                            .margin(egui::Margin::symmetric(10, 12))
                                            .hint_text(crate::i18n::tr(lang, crate::i18n::T::NamePlaceholder)),
                                    ));
                                    if !self.settings.user_name.trim().is_empty() {
                                        ui.indent("pron-indent", |ui| {
                                            field_label(ui, crate::i18n::tr(lang, crate::i18n::T::UserPronLabel));
                                            input_scoped(ui, |ui| ui.add(
                                                egui::TextEdit::singleline(&mut self.settings.user_name_pronunciation)
                                                    .desired_width(f32::INFINITY)
                                                    .margin(egui::Margin::symmetric(10, 12))
                                                    .hint_text(crate::i18n::tr(lang, crate::i18n::T::PronPlaceholder)),
                                            ));
                                        });
                                    }
                            });
settings_header(ui, crate::i18n::tr(lang, crate::i18n::T::RecordingSection));
                            ui.indent("settings-sec-recording", |ui| {
                                    check_scoped(ui, self.settings.auto_stop_silence, |ui| ui.checkbox(
                                        &mut self.settings.auto_stop_silence,
                                        crate::i18n::tr(lang, crate::i18n::T::AutoStopLabel),
                                    ));
                                    check_scoped(ui, self.settings.detect_meetings, |ui| ui.checkbox(
                                        &mut self.settings.detect_meetings,
                                        crate::i18n::tr(lang, crate::i18n::T::DetectMeetingsLabel),
                                    ));
                                    if self.settings.detect_meetings {
                                        ui.indent("autorec-indent", |ui| {
                                            check_scoped(ui, self.settings.auto_record_meetings, |ui| ui.checkbox(
                                                &mut self.settings.auto_record_meetings,
                                                crate::i18n::tr(lang, crate::i18n::T::AutoRecordMeetingsLabel),
                                            ));
                                        });
                                    }
                                    if self.settings.auto_stop_silence {
                                        ui.indent("silence-indent", |ui| {
                                            field_label(ui, crate::i18n::tr(lang, crate::i18n::T::AutoStopMinutes));
                                            input_scoped(ui, |ui| ui.add(
                                                egui::DragValue::new(&mut self.settings.silence_minutes)
                                                    .range(1..=30)
                                                    .speed(0.2),
                                            ));
                                        });
                                    }
                            });
settings_header(ui, crate::i18n::tr(lang, crate::i18n::T::SettingsSectionTranscription));
                            ui.indent("settings-sec-transcription", |ui| {
                                    field_label(ui, crate::i18n::tr(lang, crate::i18n::T::AsrEngineLabel));
                                    let cur_engine = self.settings.asr_engine.clone();
                                    let engine_label = if cur_engine == "whisper" {
                                        crate::i18n::tr(lang, crate::i18n::T::AsrEngineWhisper)
                                    } else if cur_engine == "tinyasr" {
                                        crate::i18n::tr(lang, crate::i18n::T::AsrEngineTinyAsr)
                                    } else {
                                        crate::i18n::tr(lang, crate::i18n::T::AsrEngineNemotron)
                                    };
                                    input_scoped(ui, |ui| {
                                        egui::ComboBox::from_id_salt("settings-asr-engine")
                                            .width(ui.available_width())
                                            .selected_text(engine_label)
                                            .show_ui(ui, |ui| {
                                                for (code, key) in [
                                                    ("nemotron", crate::i18n::T::AsrEngineNemotron),
                                                    ("tinyasr", crate::i18n::T::AsrEngineTinyAsr),
                                                    ("whisper", crate::i18n::T::AsrEngineWhisper),
                                                ] {
                                                    if ui.selectable_label(cur_engine == code, crate::i18n::tr(lang, key)).clicked() {
                                                        self.settings.asr_engine = code.to_string();
                                                        if code == "nemotron" || code == "tinyasr" {
                                                            self.prewarm_asr();
                                                        }
                                                    }
                                                }
                                            });
                                    });
                                    if self.settings.asr_engine == "whisper" {
                                        field_label(ui, crate::i18n::tr(lang, crate::i18n::T::WhisperModelLabel));
                                        input_scoped(ui, |ui| {
                                            egui::ComboBox::from_id_salt("settings-whisper-model")
                                                .width(ui.available_width())
                                                .selected_text(&self.settings.whisper_model)
                                                .show_ui(ui, |ui| {
                                                    for m in ["tiny", "base", "small", "medium", "large-v3-turbo", "distil-small.en", "distil-medium.en"] {
                                                        ui.selectable_value(&mut self.settings.whisper_model, m.to_string(), m);
                                                    }
                                                });
                                        });
                                        egui::Grid::new("whisper-tuning-grid").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                                            ui.label(crate::i18n::tr(lang, crate::i18n::T::WhisperThreadsLabel));
                                            input_scoped(ui, |ui| ui.add(egui::DragValue::new(&mut self.settings.whisper_cpu_threads).range(0..=16)));
                                            ui.end_row();
                                            ui.label(crate::i18n::tr(lang, crate::i18n::T::WhisperBeamLabel));
                                            input_scoped(ui, |ui| ui.add(egui::DragValue::new(&mut self.settings.whisper_beam_size).range(1..=10)));
                                            ui.end_row();
                                            ui.label(crate::i18n::tr(lang, crate::i18n::T::WhisperBatchLabel));
                                            input_scoped(ui, |ui| ui.add(egui::DragValue::new(&mut self.settings.whisper_batch_size).range(1..=16)));
                                            ui.end_row();
                                        });
                                        ui.add_space(4.0);
                                        let tuning = self.tune_rx.is_some();
                                        let busy = tuning || !self.jobs.is_empty();
                                        let btn_label = if tuning {
                                            crate::i18n::tr(lang, crate::i18n::T::Transcribing)
                                        } else {
                                            crate::i18n::tr(lang, crate::i18n::T::TuneButton)
                                        };
                                        if capped_button(ui, !busy, egui::Button::new(btn_label), crate::ui_theme::DIALOG_BUTTON_MAX_WIDTH)
                                            .on_hover_text(if !self.jobs.is_empty() {
                                                crate::i18n::tr(lang, crate::i18n::T::TuneBusy)
                                            } else {
                                                crate::i18n::tr(lang, crate::i18n::T::TuneButton)
                                            })
                                            .clicked()
                                        {
                                            self.start_tune();
                                        }
                                        if let Some(st) = &self.tune_status {
                                            ui.label(RichText::new(st).small().color(theme::cur().label_secondary));
                                        }
                                    }
                                    field_label(ui, crate::i18n::tr(lang, crate::i18n::T::VocabLabel));
                                    input_scoped(ui, |ui| ui.add(
                                        egui::TextEdit::multiline(&mut self.settings.vocab_prompt)
                                            .desired_rows(3)
                                            .desired_width(f32::INFINITY)
                                            .hint_text(crate::i18n::tr(lang, crate::i18n::T::VocabPlaceholder)),
                                    ));
                            });
settings_header(ui, crate::i18n::tr(lang, crate::i18n::T::SummariesHeader));
                            ui.indent("settings-sec-summaries", |ui| {
                                    field_label(ui, crate::i18n::tr(lang, crate::i18n::T::LlmProfileLabel));
                                    let active_name = self.settings.active_llm_profile.clone();
                                    ui.horizontal(|ui| {
                                        let profile_names: Vec<String> = self.settings.llm_profiles.iter().map(|p| p.name.clone()).collect();
                                        input_scoped(ui, |ui| {
                                            egui::ComboBox::from_id_salt("settings-llm-profile")
                                                .selected_text(&active_name)
                                                .show_ui(ui, |ui| {
                                                    for name in &profile_names {
                                                        if ui.selectable_label(*name == active_name, name).clicked() {
                                                            self.settings.active_llm_profile = name.clone();
                                                            self.settings.sync_active_llm_fields();
                                                            let _ = self.settings.save();
                                                            ui.close();
                                                        }
                                                    }
                                                });
                                        });
                                        if ui.button(crate::i18n::tr(lang, crate::i18n::T::EditProfileBtn)).clicked() {
                                            let p = self.settings.llm_profiles[self.settings.active_llm_index()].clone();
                                            self.profile_editor = Some(ProfileDraft {
                                                original_name: Some(p.name.clone()),
                                                profile: p,
                                            });
                                        }
                                        if ui
                                            .add_enabled(
                                                self.settings.llm_profiles.len() > 1,
                                                egui::Button::new(crate::i18n::tr(lang, crate::i18n::T::RemoveProfileBtn)),
                                            )
                                            .clicked()
                                        {
                                            self.settings.remove_active_llm_profile();
                                            let _ = self.settings.save();
                                        }
                                        if ui.button(crate::i18n::tr(lang, crate::i18n::T::AddProfileBtn)).clicked() {
                                            let mut p = self.settings.llm_profiles[self.settings.active_llm_index()].clone();
                                            p.name = String::new();
                                            self.profile_editor = Some(ProfileDraft {
                                                original_name: None,
                                                profile: p,
                                            });
                                        }
                                    });
                                    ui.add_space(4.0);
                                    let active = self.settings.llm_profiles[self.settings.active_llm_index()].clone();
                                    egui::Frame::group(ui.style())
                                        .fill(theme::cur().bg_card)
                                        .stroke(egui::Stroke::new(1.0, theme::cur().separator))
                                        .corner_radius(crate::ui_theme::CARD_RADIUS)
                                        .inner_margin(egui::Margin::symmetric(12, 8))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.horizontal(|ui| {
                                                ui.label(RichText::new(&active.name).strong().color(theme::cur().label));
                                                ui.label(
                                                    RichText::new(if active.api_format == "anthropic" { "Anthropic" } else { "OpenAI-compatible" })
                                                        .small()
                                                        .color(theme::cur().accent_text),
                                                );
                                            });
                                            ui.label(RichText::new(format!("{}: {}", crate::i18n::tr(lang, crate::i18n::T::EndpointLabel), active.base_url)).small().color(theme::cur().label_secondary));
                                            ui.label(RichText::new(format!("{}: {}", crate::i18n::tr(lang, crate::i18n::T::Model), active.model)).small().color(theme::cur().label_secondary));
                                            let key_state = if active.api_key.trim().is_empty() {
                                                crate::i18n::tr(lang, crate::i18n::T::KeyFromAuth)
                                            } else {
                                                crate::i18n::tr(lang, crate::i18n::T::KeyConfigured)
                                            };
                                            ui.label(RichText::new(format!("{}: {key_state}", crate::i18n::tr(lang, crate::i18n::T::ApiKey))).small().color(theme::cur().label_secondary));
                                        });
                                    field_label(ui, crate::i18n::tr(lang, crate::i18n::T::MaxChars));
                                    input_scoped(ui, |ui| ui.add(egui::DragValue::new(&mut self.settings.max_transcript_chars).range(10_000..=1_000_000)));
                                    field_label(ui, crate::i18n::tr(lang, crate::i18n::T::SummaryLangLabel));
                                    input_scoped(ui, |ui| ui.add(
                                        egui::TextEdit::singleline(&mut self.settings.summary_language)
                                            .desired_width(f32::INFINITY)
                                            .margin(egui::Margin::symmetric(10, 12))
                                            .hint_text(crate::i18n::tr(lang, crate::i18n::T::SummaryLangPlaceholder)),
                                    ));
                                    field_label(ui, crate::i18n::tr(lang, crate::i18n::T::SummaryExtraLabel));
                                    input_scoped(ui, |ui| ui.add(
                                        egui::TextEdit::multiline(&mut self.settings.summary_extra)
                                            .desired_rows(3)
                                            .desired_width(f32::INFINITY)
                                            .hint_text(crate::i18n::tr(lang, crate::i18n::T::SummaryExtraPlaceholder)),
                                    ));
                                    check_scoped(ui, self.settings.auto_notes, |ui| ui.checkbox(
                                        &mut self.settings.auto_notes,
                                        crate::i18n::tr(lang, crate::i18n::T::SettingsAutoSummarize),
                                    ));
                            });
                        });
                    ui.separator();
                    if ui
                        .add(egui::Button::new(crate::i18n::tr(lang, crate::i18n::T::Save))
                            .min_size(Vec2::new(ui.available_width(), ui.spacing().interact_size.y)))
                        .clicked()
                    {
                        self.settings.sync_active_llm_fields();
                        match self.settings.save() {
                            Ok(()) => {
                                self.banner = Some((
                                    crate::i18n::tr(self.lang, crate::i18n::T::SettingsSaved).into(),
                                    true,
                                ));
                                self.show_settings = false;
                            }
                            Err(e) => {
                                self.banner = Some((
                                    format!("{}: {e}", crate::i18n::tr(self.lang, crate::i18n::T::SettingsSaveFailed)),
                                    false,
                                ))
                            }
                        }
                    }
                });
            self.show_settings = open;
        }
    }

    fn detail_placeholder(&mut self, ui: &mut egui::Ui) {
        let rect = ui.available_rect_before_wrap();
        let center = rect.center();
        let col = theme::cur().label_secondary;
        paint_notes_logo(
            ui.painter(),
            egui::pos2(center.x, center.y - crate::ui_theme::LOGO_TEXT_GAP),
            crate::ui_theme::LOGO_TILE_SIZE,
        );
        ui.scope_builder(
            egui::UiBuilder::new().max_rect(egui::Rect::from_center_size(
                egui::pos2(center.x, center.y + crate::ui_theme::LOGO_TEXT_GAP * 0.5),
                egui::vec2(crate::ui_theme::PLACEHOLDER_TEXT_WIDTH, 90.0),
            )),
            |ui| {
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new(crate::i18n::tr(self.lang, crate::i18n::T::SelectRecordingTitle))
                            .text_style(egui::TextStyle::Heading)
                            .color(theme::cur().label)
                            .strong(),
                    );
                    ui.add_space(4.0);
                    ui.label(RichText::new(crate::i18n::tr(self.lang, crate::i18n::T::SelectRecordingHint)).color(col));
                });
            },
        );
    }

    fn tray_snapshot(&self) -> crate::tray::TraySnapshot {
        let state = self.recorder.state();
        crate::tray::TraySnapshot {
            recording: state == State::Recording { paused: false } || state == State::Recording { paused: true },
            paused: state == State::Recording { paused: true },
            auto_record: self.settings.auto_record_meetings,
            autostart: self.settings.launch_at_startup,
            lang: self.lang,
        }
    }

    fn apply_autostart(&mut self, enabled: bool) {
        match crate::autostart::set_enabled(enabled) {
            Ok(()) => {
                self.settings.launch_at_startup = enabled;
                let _ = self.settings.save();
            }
            Err(e) => {
                self.set_banner(e.to_string(), false);
            }
        }
    }

    fn request_quit(&mut self) {
        self.really_quit = true;
        if self.recorder.state() == State::Idle {
            self.finish_quit();
        } else {
            self.quit_when_stopped = true;
            self.recorder.stop();
        }
    }

    fn finish_quit(&mut self) -> ! {
        self.tray.take();
        std::process::exit(0);
    }

    fn handle_tray(&mut self, ctx: &egui::Context) {
        while let Ok(cmd) = self.tray_rx.try_recv() {
            use crate::tray::TrayCommand;
            match cmd {
                TrayCommand::Open => crate::tray::restore_window(ctx),
                TrayCommand::ToggleRecord => match self.recorder.state() {
                    State::Idle => self.start_recording(),
                    State::Recording { .. } => self.recorder.stop(),
                    State::Stopping => {}
                },
                TrayCommand::PauseResume => {
                    if let State::Recording { paused } = self.recorder.state() {
                        self.recorder.set_paused(!paused);
                    }
                }
                TrayCommand::Stop => {
                    if self.recorder.state() != State::Idle {
                        self.recorder.stop();
                    }
                }
                TrayCommand::ToggleAutoRecord => {
                    self.settings.auto_record_meetings = !self.settings.auto_record_meetings;
                    if self.settings.auto_record_meetings {
                        self.settings.detect_meetings = true;
                    }
                    let _ = self.settings.save();
                }
                TrayCommand::ToggleAutostart => {
                    self.apply_autostart(!self.settings.launch_at_startup);
                }
                TrayCommand::Quit => self.request_quit(),
            }
        }
        let snap = self.tray_snapshot();
        let key = (
            self.recorder.state(),
            snap.auto_record,
            snap.autostart,
            snap.lang,
        );
        if self.last_tray_sync != Some(key) {
            if let Some(tray) = &self.tray {
                tray.sync(&snap);
            }
            self.last_tray_sync = Some(key);
        }
    }

    fn set_banner(&mut self, msg: impl Into<String>, ok: bool) {
        self.banner = Some((msg.into(), ok));
    }

    fn update_silence_watchdog(&mut self, ctx: &egui::Context) {
        let cur_banner = self.banner.as_ref().map(|(m, _)| m.clone());
        if cur_banner != self.banner_seen {
            self.banner_seen = cur_banner;
            self.banner_since = self.banner.as_ref().and(Some(std::time::Instant::now()));
        } else if self.banner.as_ref().map(|(_, ok)| *ok).unwrap_or(false)
            && self.banner_since.map(|t| t.elapsed() > std::time::Duration::from_secs(4)).unwrap_or(false)
        {
            self.banner = None;
            self.banner_seen = None;
            self.banner_since = None;
        }
        let State::Recording { paused } = self.recorder.state() else {
            self.silence_warning = None;
            self.auto_stop.warned_at = None;
            return;
        };
        if !self.settings.auto_stop_silence || paused {
            self.silence_warning = None;
            self.auto_stop.warned_at = None;
            return;
        }
        let now = std::time::Instant::now();
        let peak = self.levels.values().copied().fold(0.0f32, f32::max);
        self.silence.update(peak, now);
        match self.auto_stop.update(
            &self.silence,
            now,
            crate::meeting::tightened_timeout(
                std::time::Duration::from_secs(u64::from(self.settings.silence_minutes) * 60),
                self.meeting_ended,
            ),
            if self.meeting_ended { crate::meeting::CALL_END_WARN_SECS } else { 60 },
        ) {
            crate::silence::AutoStopState::Active => self.silence_warning = None,
            crate::silence::AutoStopState::Warning { remaining } => {
                self.silence_warning = Some((remaining.as_secs().max(1), now));
                ctx.request_repaint_after(std::time::Duration::from_secs(1));
            }
            crate::silence::AutoStopState::Expired => {
                self.silence_warning = None;
                self.auto_stop.keep_recording(&mut self.silence, now);
                self.recorder.stop();
                let msg = crate::i18n::tr(self.lang, crate::i18n::T::AutoStoppedBanner).to_string();
                self.set_banner(msg, true);
            }
        }
    }

    fn top_infobar(&mut self, ui: &mut egui::Ui) {
        let silence = self.silence_warning;
        let banner = self.banner.clone();
        if silence.is_none() && banner.is_none() {
            return;
        }
        egui::Panel::top("top-infobar")
            .frame(
                egui::Frame::new()
                    .fill(theme::cur().bg_window)
                    .inner_margin(egui::Margin { left: 12, right: 12, top: 8, bottom: 4 }),
            )
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if let Some((secs, now)) = silence {
                    egui::Frame::new()
                        .fill(theme::cur().bg_info)
                        .stroke(egui::Stroke::new(1.0, theme::cur().border_info))
                        .inner_margin(egui::Margin::symmetric(12, 10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let (bar_rect, _) = ui.allocate_exact_size(
                                    egui::vec2(ui.spacing().interact_size.y / 8.0, ui.spacing().interact_size.y * 1.6),
                                    egui::Sense::hover(),
                                );
                                ui.painter().rect_filled(bar_rect, 1.0, theme::cur().border_info);
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new(crate::i18n::tr(self.lang, crate::i18n::T::SilenceWarningTitle))
                                            .color(theme::cur().text_info)
                                            .strong(),
                                    );
                                    let warn_key = if self.meeting_ended {
                                        crate::i18n::T::SilenceWarningEnded
                                    } else {
                                        crate::i18n::T::SilenceWarning
                                    };
                                    ui.label(
                                        RichText::new(
                                            crate::i18n::tr(self.lang, warn_key)
                                                .replace("{s}", &secs.to_string()),
                                        )
                                        .color(theme::cur().text_info),
                                    );
                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                        let primary = egui::Button::new(
                                            RichText::new(crate::i18n::tr(self.lang, crate::i18n::T::KeepRecording))
                                                .color(egui::Color32::WHITE)
                                                .strong(),
                                        )
                                        .fill(theme::cur().accent)
                                        .wrap_mode(egui::TextWrapMode::Truncate);
                                        if capped_button(ui, true, primary, crate::ui_theme::DIALOG_BUTTON_MAX_WIDTH).clicked() {
                                            self.auto_stop.keep_recording(&mut self.silence, now);
                                            self.silence_warning = None;
                                        }
                                        if capped_button(
                                            ui,
                                            true,
                                            egui::Button::new(crate::i18n::tr(self.lang, crate::i18n::T::StopNow)), crate::ui_theme::DIALOG_BUTTON_MAX_WIDTH)
                                            .clicked()
                                        {
                                            self.silence_warning = None;
                                            self.auto_stop.keep_recording(&mut self.silence, now);
                                            self.recorder.stop();
                                            let msg = crate::i18n::tr(self.lang, crate::i18n::T::AutoStoppedBanner).to_string();
                                            self.set_banner(msg, true);
                                        }
                                    });
                                });
                            });
                        });
                } else if let Some((msg, ok)) = banner {
                    let shown: String = msg.chars().take(160).collect();
                    let clipped = shown.len() < msg.len();
                    let (bg, fg) = if ok {
                        (theme::cur().bg_success, theme::cur().text_success)
                    } else {
                        (theme::cur().bg_danger, theme::cur().text_danger)
                    };
                    egui::Frame::new()
                        .fill(bg)
                        .stroke(egui::Stroke::new(1.0, fg.gamma_multiply(0.35)))
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let text_w = (ui.available_width() - ui.spacing().interact_size.y).max(80.0);
                                let resp = ui.add_sized(
                                    [text_w, 0.0],
                                    egui::Label::new(RichText::new(shown).color(fg)).wrap().halign(Align::Min),
                                );
                                if clipped {
                                    resp.on_hover_text(msg);
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui.button("×").clicked() {
                                        self.banner = None;
                                    }
                                });
                            });
                        });
                }
            });
    }

    fn recording_controls(&mut self, ui: &mut egui::Ui, paused: bool) {

        if !ui.ctx().egui_wants_keyboard_input()
            && !self.show_settings
            && ui.input(|i| i.key_pressed(egui::Key::Space))
        {
            self.recorder.set_paused(!paused);
        }

        let elapsed = self
            .progress
            .values()
            .map(|(s, _)| *s)
            .fold(0.0_f64, f64::max);

        let (chip_text, chip_color) = if paused {
            (crate::i18n::tr(self.lang, crate::i18n::T::PausedChip), theme::cur().amber)
        } else {
            ("REC", theme::cur().red)
        };
        let open = collapse_header(
            ui,
            "record-panel-open",
            crate::i18n::tr(self.lang, crate::i18n::T::RecordingSection),
            crate::i18n::tr(self.lang, crate::i18n::T::TipCollapse),
            |ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
                let alpha = if !paused && crate::motion::animations_enabled() {
                    let time = ui.input(|i| i.time) as f32;
                    0.55 + 0.45 * (0.5 + 0.5 * (time * std::f32::consts::TAU / 1.6).sin())
                } else {
                    1.0
                };
                ui.painter().circle_filled(rect.center(), 4.5, chip_color.gamma_multiply(alpha));
                ui.label(RichText::new(chip_text).color(chip_color).strong());
                ui.label(
                    RichText::new(fmt_duration(elapsed))
                        .text_style(egui::TextStyle::Heading)
                        .monospace()
                        .strong(),
                );
            },
        );
        if !open {
            return;
        }

        ui.add_space(6.0);

        for kind in TrackKind::ALL {
            if let Some(err) = self.track_errors.get(&kind) {
                track_row(ui, kind, None, 0, Some(err.clone()), self.lang);
                continue;
            }
            if let Some(dev) = self.active_devices.get(&kind) {
                let instant = self.levels.get(&kind).copied().unwrap_or(0.0);
                let level = if crate::motion::animations_enabled() {
                    let s = crate::motion::meter_step(
                        self.levels_smooth.get(&kind).copied().unwrap_or(0.0),
                        instant,
                    );
                    self.levels_smooth.insert(kind, s);
                    s
                } else {
                    instant
                };
                let bytes = self.progress.get(&kind).map(|(_, b)| *b).unwrap_or(0);
                track_row(ui, kind, Some((dev.clone(), level)), bytes, None, self.lang);
            }
        }

        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let pause_label = if paused {
                crate::i18n::tr(self.lang, crate::i18n::T::Resume)
            } else {
                crate::i18n::tr(self.lang, crate::i18n::T::Pause)
            };
            let gap = ui.spacing().item_spacing.x;
            let half = ((ui.available_width() - gap) / 2.0).max(1.0);
            if capped_button(
                ui,
                true,
                egui::Button::new(format!("{pause_label} ({})", crate::i18n::tr(self.lang, crate::i18n::T::SpaceKey))),
                half,
            )
            .on_hover_text(crate::i18n::tr(self.lang, crate::i18n::T::TipPauseRec))
            .clicked()
            {
                self.recorder.set_paused(!paused);
            }
            let remaining = (ui.available_width() - gap).max(1.0);
            if capped_button(
                ui,
                true,
                egui::Button::new(
                    RichText::new(crate::i18n::tr(self.lang, crate::i18n::T::Stop))
                        .text_style(egui::TextStyle::Heading)
                        .color(theme::cur().red),
                ),
                remaining,
            )
            .on_hover_text(crate::i18n::tr(self.lang, crate::i18n::T::TipStop))
            .clicked()
            {
                self.recorder.stop();
            }
        });
    }

    /// Session detail: summary + transcript, in-app (returns true on back).
    fn detail_view(&mut self, ui: &mut egui::Ui, data: &mut DetailData, show_back: bool) -> bool {
        let mut back = false;
        if data.parts.len() > 1 {
            if self.view_full_meeting {
                data.summary = data.combined_summary.clone();
                data.citations = data.combined_citations.clone();
                if let Some(sum) = &data.combined_summary {
                    data.tasks = crate::tasks::sync(crate::tasks::parse_action_items(sum), &data.tasks);
                } else {
                    data.tasks = Vec::new();
                }
            } else {
                data.summary = data.part_summary.clone();
                data.citations = data.part_citations.clone();
            }
        }
        self.ensure_player_for(data);
        if self.player_dir.is_some() {
            egui::Panel::bottom("detail-player")
                .frame(egui::Frame::new().fill(theme::cur().bg_window))
                .show(ui, |ui| self.player_bar(ui));
        }

        if show_back
            && !ui.ctx().egui_wants_keyboard_input()
            && !self.show_settings
            && ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            back = true;
        }
        ui.horizontal_wrapped(|ui| {
            if show_back
                && ui
                    .add(
                        egui::Button::new(
                            RichText::new(crate::i18n::tr(self.lang, crate::i18n::T::Back)).color(theme::cur().accent_text),
                        )
                        .min_size(egui::Vec2::new(0.0, ui.spacing().interact_size.y)),
                    )
                    .on_hover_text(crate::i18n::tr(self.lang, crate::i18n::T::TipBack))
                    .clicked()
            {
                back = true;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(
                        egui::Button::new(crate::i18n::tr(self.lang, crate::i18n::T::OpenFolderLower))
                            .min_size(egui::Vec2::new(0.0, ui.spacing().interact_size.y)),
                    )
                    .on_hover_text(crate::i18n::tr(self.lang, crate::i18n::T::MenuOpenFolder))
                    .clicked()
                {
                    open_path(&data.dir);
                }
                if let Some(job) = self.jobs.get(&data.dir) {
                    let label = match &job.state {
                        JobState::Queued => crate::i18n::tr(self.lang, crate::i18n::T::Queued).to_string(),
                        JobState::Running { paused: true, .. } => {
                            crate::i18n::tr(self.lang, crate::i18n::T::JobPaused).to_string()
                        }
                        JobState::Running { .. } => match job.fraction() {
                            Some(f) => format!("{}%", (f * 100.0) as u32),
                            None => crate::i18n::tr(self.lang, crate::i18n::T::Transcribing).to_string(),
                        },
                    };
                    ui.label(RichText::new(label).small().color(theme::cur().amber));
                } else {
                    let key = if data.has_transcript {
                        crate::i18n::T::Retranscribe
                    } else {
                        crate::i18n::T::Transcribe
                    };
                    let tip = if data.has_transcript {
                        crate::i18n::tr(self.lang, crate::i18n::T::TipRetranscribe)
                    } else {
                        crate::i18n::tr(self.lang, crate::i18n::T::TipTranscribe)
                    };
                    if ui
                        .add(
                            egui::Button::new(crate::i18n::tr(self.lang, key))
                                .min_size(egui::Vec2::new(0.0, ui.spacing().interact_size.y)),
                        )
                        .on_hover_text(tip)
                        .clicked()
                    {
                        self.start_transcribe(data.dir.clone());
                    }
                }
                if ui
                    .add(
                        egui::Button::new(crate::i18n::tr(self.lang, crate::i18n::T::Delete))
                            .min_size(egui::Vec2::new(0.0, ui.spacing().interact_size.y)),
                    )
                    .on_hover_text(crate::i18n::tr(self.lang, crate::i18n::T::TipDelete))
                    .clicked()
                {
                    self.delete_target = Some(data.dir.clone());
                    self.delete_choice = crate::session::DeleteChoice::Summary;
                }
                if (data.summary.is_some() || !data.utterances.is_empty())
                    && ui
                        .add(
                            egui::Button::new(crate::i18n::tr(self.lang, crate::i18n::T::CopyTranscript))
                                .min_size(egui::Vec2::new(0.0, ui.spacing().interact_size.y)),
                        )
                        .on_hover_text(crate::i18n::tr(self.lang, crate::i18n::T::TipCopy))
                        .clicked()
                {
                    self.copy_dialog = true;
                }
                if data.summary.is_some() || !data.utterances.is_empty() {
                    if self.sum_status.contains_key(&data.dir) {
                        ui.label(
                            RichText::new(crate::i18n::tr(self.lang, crate::i18n::T::SummarizingStatus))
                                .small()
                                .color(theme::cur().amber),
                        );
                    } else {
                        let label = if data.summary.is_some() {
                crate::i18n::tr(self.lang, crate::i18n::T::ReSummarize)
            } else {
                crate::i18n::tr(self.lang, crate::i18n::T::Summarize)
            };
                        let tip = if data.summary.is_some() {
                            crate::i18n::tr(self.lang, crate::i18n::T::TipReSummarize)
                        } else {
                            crate::i18n::tr(self.lang, crate::i18n::T::TipSummarize)
                        };
                        if ui
                            .add(egui::Button::new(label).min_size(egui::Vec2::new(0.0, ui.spacing().interact_size.y)))
                            .on_hover_text(tip)
                            .clicked()
                        {
                            self.start_summarize(data.dir.clone());
                        }
                    }
                }
                if self.copied_at.map(|t| t.elapsed().as_secs_f32() < 1.5).unwrap_or(false) {
                    ui.label(RichText::new(crate::i18n::tr(self.lang, crate::i18n::T::Copied)).small().color(theme::cur().green));
                    ui.ctx().request_repaint_after(Duration::from_millis(200));
                }
            });
        });
        ui.add_space(4.0);
        let title_display =
            crate::humantime::relative_title(self.lang, &data.title, crate::humantime::now_local());
        row_title(ui, &title_display, 120.0);
        if !data.subtitle.is_empty() {
            ui.label(RichText::new(&data.subtitle).color(theme::cur().label_secondary));
        }
        let lang = self.lang;
        ui.horizontal_wrapped(|ui| {
            let mut remove_idx: Option<usize> = None;
            for (i, tag) in data.tags.iter().enumerate() {
                egui::Frame::default()
                    .fill(crate::ui_theme::tint_over(theme::cur().accent, theme::cur().bg_card, 18))
                    .inner_margin(egui::Margin::symmetric(8, 3))
                    .corner_radius(crate::ui_theme::CARD_RADIUS)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            ui.label(RichText::new(format!("# {tag}")).small().color(theme::cur().accent_text));
                            if ui
                                .add(egui::Button::new(RichText::new("×").small().color(theme::cur().accent_text)).frame(false))
                                .on_hover_text(crate::i18n::tr(lang, crate::i18n::T::RemoveTagTip))
                                .clicked()
                            {
                                remove_idx = Some(i);
                            }
                        });
                    });
            }
            if let Some(i) = remove_idx {
                let mut next = data.tags.clone();
                next.remove(i);
                if crate::session::set_tags(&data.dir, &next).is_ok() {
                    data.tags = crate::session::normalize_tags(&next);
                    self.sessions = scan_sessions(&self.root);
                }
            }
            if !self.tag_editor_open {
                if ui.small_button(crate::i18n::tr(lang, crate::i18n::T::AddTagBtn)).clicked() {
                    self.tag_editor_open = true;
                    self.tag_draft.clear();
                }
            } else {
                let resp = input_scoped(ui, |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.tag_draft)
                            .desired_width(220.0)
                            .hint_text(crate::i18n::tr(lang, crate::i18n::T::TagInputHint)),
                    )
                });
                let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (ui.small_button(crate::i18n::tr(lang, crate::i18n::T::AddBtn)).clicked() || enter)
                    && !self.tag_draft.trim().is_empty()
                {
                    let mut next = data.tags.clone();
                    next.push(self.tag_draft.clone());
                    if crate::session::set_tags(&data.dir, &next).is_ok() {
                        data.tags = crate::session::normalize_tags(&next);
                        self.sessions = scan_sessions(&self.root);
                        self.tag_draft.clear();
                        self.tag_editor_open = false;
                    }
                }
            }
        });
        if data.parts.len() > 1 {
            ui.horizontal(|ui| {
                let full_label = crate::i18n::tr(self.lang, crate::i18n::T::FullMeetingTab)
                    .replace("{n}", &data.parts.len().to_string());
                for (target, label) in [
                    (false, crate::i18n::tr(self.lang, crate::i18n::T::ThisPartTab).to_string()),
                    (true, full_label),
                ] {
                    let selected = self.view_full_meeting == target;
                    let btn = egui::Button::new(
                        RichText::new(label).small().color(if selected { egui::Color32::WHITE } else { theme::cur().accent_text }),
                    )
                    .fill(if selected { theme::cur().accent } else { theme::cur().bg_card })
                    .stroke(egui::Stroke::new(1.0, theme::cur().separator));
                    if ui.add(btn).clicked() && !selected {
                        self.view_full_meeting = target;
                        self.last_active_turn = None;
                        self.scroll_anim = None;
                        self.cite_dialog = None;
                    }
                }
            });
        }
        ui.add_space(8.0);

        let turns = {
            let active_utts: &[Utterance] = if self.view_full_meeting && data.parts.len() > 1 {
                &data.combined_utterances
            } else {
                &data.utterances
            };
            crate::transcript::merge_turns(active_utts, 2.0)
        };
        let mut turns = turns;
        crate::transcript::apply_turn_edits(&mut turns, &data.turn_edits);
        let mut part_dividers: std::collections::HashMap<usize, String> = std::collections::HashMap::new();
        if self.view_full_meeting && data.parts.len() > 1 {
            for (pi, part) in data.parts.iter().enumerate().skip(1) {
                if let Some(ti) = turns.iter().position(|t| t.start >= part.offset_s - 0.01) {
                    let label = crate::i18n::tr(self.lang, crate::i18n::T::PartDivider)
                        .replace("{n}", &(pi + 1).to_string())
                        .replace("{gap}", &crate::linked::format_gap(part.gap_before_s));
                    part_dividers.entry(ti).or_insert(label);
                }
            }
        }

        let find_terms = crate::search::split_terms(&self.find_query);
        let lines: Vec<(String, String)> = turns
            .iter()
            .map(|u| (u.speaker.clone(), u.text.clone()))
            .collect();
        let matches = crate::search::find_utterance_matches(&lines, &find_terms);
        let find_id = egui::Id::new("find-in-transcript");
        if !self.show_settings
            && ui.ctx().input_mut(|i| {
                i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::CTRL, egui::Key::F))
            })
        {
            if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), find_id) {
                state.cursor.set_char_range(Some(
                    egui::text_selection::CCursorRange::select_all_str(&self.find_query),
                ));
                egui::TextEdit::store_state(ui.ctx(), find_id, state);
            }
            ui.ctx().memory_mut(|m| m.request_focus(find_id));
        }
        ui.horizontal(|ui| {
            if !self.follow_playback && self.player.as_ref().map(|p| p.is_playing()).unwrap_or(false) {
                if ui
                    .small_button(crate::i18n::tr(self.lang, crate::i18n::T::FollowPlayback))
                    .clicked()
                {
                    self.follow_playback = true;
                    self.last_active_turn = None;
                }
            }
            if !find_terms.is_empty() {
                if matches.is_empty() {
                    ui.label(RichText::new(crate::i18n::tr(self.lang, crate::i18n::T::NoMatches)).small().color(theme::cur().label_secondary));
                } else {
                    self.find_sel = self.find_sel.min(matches.len() - 1);
                    ui.label(
                        RichText::new(format!("{}/{}", self.find_sel + 1, matches.len()))
                            .small()
                            .color(theme::cur().label_secondary),
                    );
                    if ui
                        .button(crate::i18n::tr(self.lang, crate::i18n::T::Prev))
                        .on_hover_text(crate::i18n::tr(self.lang, crate::i18n::T::TipFindPrev))
                        .clicked()
                    {
                        self.find_sel = self.find_sel.saturating_sub(1);
                    }
                    if ui
                        .button(crate::i18n::tr(self.lang, crate::i18n::T::Next))
                        .on_hover_text(crate::i18n::tr(self.lang, crate::i18n::T::TipFindNext))
                        .clicked()
                    {
                        self.find_sel = (self.find_sel + 1).min(matches.len() - 1);
                    }
                }
                if ui
                    .button(crate::i18n::tr(self.lang, crate::i18n::T::Clear))
                    .on_hover_text(crate::i18n::tr(self.lang, crate::i18n::T::ClearSearchFilters))
                    .clicked()
                {
                    self.find_query.clear();
                    self.find_sel = 0;
                }
            } else {
                self.find_sel = 0;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let find_w = (ui.available_width() * 0.45).clamp(140.0, 240.0);
                ui.add(
                    egui::TextEdit::singleline(&mut self.find_query)
                        .id(find_id)
                        .desired_width(find_w)
                        .margin(egui::Margin::symmetric(10, 12))
                        .hint_text(crate::i18n::tr(self.lang, crate::i18n::T::SearchPlaceholder)),
                )
                .on_hover_text(crate::i18n::tr(self.lang, crate::i18n::T::FindHint));
            });
        });
        ui.add_space(4.0);

        let scroll_target = if !find_terms.is_empty() && !matches.is_empty() {
            self.detail_turn_rects.get(matches[self.find_sel.min(matches.len() - 1)]).copied()
        } else {
            None
        };
        let mut turn_rects: Vec<egui::Rect> = Vec::new();
        let clip_top = ui.clip_rect().top();
        let viewport_h = ui.clip_rect().height();
        let active_turn = self.player.as_ref().and_then(|p| {
            let starts: Vec<f64> = turns.iter().map(|u| u.start).collect();
            crate::player::active_index_at(&starts, p.position_s())
        });
        let mut t_scroll = ScrollArea::vertical()
            .id_salt("detail-transcript-scroll")
            .auto_shrink([false, false])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded);
        if let Some((from, to, t0)) = self.scroll_anim {
            let k = (t0.elapsed().as_secs_f32() / 0.28).min(1.0);
            let y = from + (to - from) * crate::motion::ease_out_cubic(k);
            t_scroll = t_scroll.vertical_scroll_offset(y);
            if k >= 1.0 {
                self.scroll_anim = None;
            } else {
                ui.ctx().request_repaint();
            }
        }
        let t_out = t_scroll.show(ui, |ui| {

            if let Some(rect) = scroll_target {
                ui.scroll_to_rect(rect, Some(Align::Center));
            }
            if self.copy_dialog {
                use crate::i18n::T;
                let lang = self.lang;
                let mut close = false;
                egui::Window::new(crate::i18n::tr(lang, T::TipCopy))
                    .order(egui::Order::Foreground)
                    .frame(ui.native_frame(native_theme_egui::Surface::Dialog))
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                    .constrain_to(ui.ctx().content_rect())
                    .show(ui.ctx(), |ui| {
                        ui.set_width(capped_width(ui.available_width(), crate::ui_theme::DIALOG_MAX_WIDTH));
                        ui.native_set_style(native_theme_egui::Role::Dialog, Default::default());
                        if data.summary.is_some() {
                            if capped_button(
                                ui,
                                true,
                                egui::Button::new(crate::i18n::tr(lang, T::CopySummary)), crate::ui_theme::DIALOG_BUTTON_MAX_WIDTH)
                                .clicked()
                            {
                                if let Some(sum) = &data.summary {
                                    ui.ctx().copy_text(sum.clone());
                                }
                                self.copied_at = Some(std::time::Instant::now());
                                close = true;
                            }
                        }
                        if !data.utterances.is_empty() {
                            if capped_button(
                                ui,
                                true,
                                egui::Button::new(crate::i18n::tr(lang, T::CopyTranscriptPlain)), crate::ui_theme::DIALOG_BUTTON_MAX_WIDTH)
                                .clicked()
                            {
                                let plain = data
                                    .utterances
                                    .iter()
                                    .map(|u| u.text.as_str())
                                    .collect::<Vec<_>>()
                                    .join("
");
                                ui.ctx().copy_text(plain);
                                self.copied_at = Some(std::time::Instant::now());
                                close = true;
                            }
                            if ui
                                .add(
                                    egui::Button::new(crate::i18n::tr(lang, T::CopyTranscriptFull))
                                        .min_size(egui::Vec2::new(ui.available_width(), ui.spacing().interact_size.y)),
                                )
                                .clicked()
                            {
                                ui.ctx().copy_text(format_transcript(data));
                                self.copied_at = Some(std::time::Instant::now());
                                close = true;
                            }
                            if ui
                                .add(
                                    egui::Button::new(crate::i18n::tr(lang, T::CopyWithTimeSpeaker))
                                        .min_size(egui::Vec2::new(ui.available_width(), ui.spacing().interact_size.y)),
                                )
                                .clicked()
                            {
                                let stamped = data
                                    .utterances
                                    .iter()
                                    .map(|u| {
                                        format!(
                                            "[{}] {}: {}",
                                            crate::session::fmt_duration(u.start),
                                            u.speaker,
                                            u.text
                                        )
                                    })
                                    .collect::<Vec<_>>()
                                    .join("
");
                                ui.ctx().copy_text(stamped);
                                self.copied_at = Some(std::time::Instant::now());
                                close = true;
                            }
                        }
                        ui.separator();
                        if capped_button(
                            ui,
                            true,
                            egui::Button::new(crate::i18n::tr(lang, T::Cancel)), crate::ui_theme::DIALOG_BUTTON_MAX_WIDTH)
                        .clicked()
                        {
                            close = true;
                        }
                    });
                if close {
                    self.copy_dialog = false;
                }
            }
            if let Some(idx) = self.cite_dialog {
                use crate::i18n::T;
                let lang = self.lang;
                let mut close = false;
                egui::Window::new(crate::i18n::tr(lang, T::CitationsTitle))
                    .order(egui::Order::Foreground)
                    .frame(ui.native_frame(native_theme_egui::Surface::Dialog))
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                    .constrain_to(ui.ctx().content_rect())
                    .show(ui.ctx(), |ui| {
                        ui.set_width(capped_width(ui.available_width(), crate::ui_theme::DIALOG_MAX_WIDTH));
                        ui.native_set_style(native_theme_egui::Role::Dialog, Default::default());
                        egui::ScrollArea::vertical()
                            .max_height((ui.ctx().content_rect().height() * 0.5).max(160.0))
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                if let Some(refs) = data.citations.get(&idx) {
                                    let turns = crate::transcript::merge_turns(&data.utterances, 2.0);
                                    let mut sorted: Vec<u32> = refs.clone();
                                    sorted.sort_unstable();
                                    sorted.dedup();
                                    for r in sorted {
                                        if let Some(t) = turns.get((r as usize).saturating_sub(1)) {
                                            ui.label(
                                                RichText::new(format!(
                                                    "[{}] {}: {}",
                                                    crate::session::fmt_duration(t.start),
                                                    t.speaker,
                                                    t.text
                                                ))
                                                ,
                                            );
                                        }
                                    }
                                }
                            });
                        ui.separator();
                        if ui
                            .add(
                                egui::Button::new(crate::i18n::tr(lang, T::Cancel))
                                    .min_size(egui::Vec2::new(ui.available_width(), ui.spacing().interact_size.y)),
                            )
                            .clicked()
                        {
                            close = true;
                        }
                    });
                if close {
                    self.cite_dialog = None;
                }
            }
            let mut tasks_changed = false;
            let mut cite_clicked: Option<usize> = None;
            let mut enhance_clicked = false;
            if let Some(summary) = &data.summary {
                let summary_text = summary.clone();
                let card = egui::Frame::group(ui.style())
                    .fill(theme::cur().bg_card)
                    .inner_margin(egui::Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if self.sum_status.contains_key(&data.dir) {
                            ui.multiply_opacity(0.6);
                        }
                        let mut in_tasks = false;
                        let mut task_i = 0usize;
                        for (idx, line) in summary_text.lines().enumerate() {
                            let t = line.trim();
                            if t.is_empty() {
                                continue;
                            }
                            if t.starts_with('#')
                                && t.trim_start_matches('#').trim().eq_ignore_ascii_case("action items")
                            {
                                in_tasks = true;
                                ui.label(RichText::new("Action Items").color(theme::cur().label).strong());
                                continue;
                            }
                            if t.starts_with('#') {
                                in_tasks = false;
                            }
                            let cite_refs = data.citations.get(&idx).cloned().unwrap_or_default();
                            let has_cite = !cite_refs.is_empty();
                            let row = ui.horizontal(|ui| {
                                let reserve = if has_cite { ui.spacing().interact_size.y + ui.spacing().item_spacing.x } else { 0.0 };
                                let text_w = (ui.available_width() - reserve).max(80.0);
                                if in_tasks {
                                    if let Some(task) = data.tasks.get_mut(task_i) {
                                        task_i += 1;
                                        let editing = matches!(
                                            &self.block_editor,
                                            Some(be) if be.target == EditTarget::SummaryLine(idx)
                                        );
                                        if editing {
                                            if let Some(be) = &mut self.block_editor {
                                                let clear = egui::Color32::TRANSPARENT;
                                                let measure = ui.add(egui::Label::new(markdown_job(
                                                    ui,
                                                    &task.text,
                                                    clear,
                                                    None,
                                                    theme::cur().accent_text,
                                                )));
                                                let rect = measure.rect;
                                                let mut child = ui.new_child(
                                                    egui::UiBuilder::new()
                                                        .max_rect(rect)
                                                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                                                );
                                                let resp = child.add(
                                                    egui::TextEdit::singleline(&mut be.buffer)
                                                        .id(block_editor_id(be.target))
                                                        .frame(egui::Frame::NONE)
                                                        .desired_width(rect.width())
                                                        .text_color(text_color_for(task.done)),
                                                );
                                                resp.request_focus();
                                                self.editor_rect = Some(rect);
                                                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                                    self.editor_cancel = true;
                                                }
                                                if resp.lost_focus() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                                    self.editor_commit = true;
                                                }
                                            }
                                        } else {
                                            let mut done = task.done;
                                            ui.allocate_ui_with_layout(
                                                egui::vec2(text_w, 0.0),
                                                egui::Layout::left_to_right(Align::Center),
                                                |ui| {
                                                    let mut toggled = done;
                                                    if ui.checkbox(&mut toggled, "").changed() {
                                                        done = toggled;
                                                    }
                                                    let job = markdown_job(ui, &task.text, text_color_for(done), None, theme::cur().accent_text);
                                                    let lr = ui.add(
                                                        egui::Label::new(job.clone()).sense(egui::Sense::click()),
                                                    ).on_hover_cursor(egui::CursorIcon::PointingHand);
                                                    if lr.clicked()
                                                        && self.block_editor.as_ref().map_or(true, |be| {
                                                            be.target != EditTarget::SummaryLine(idx)
                                                        })
                                                    {
                                                        if let Some(pointer) = lr.interact_pointer_pos() {
                                                            self.editor_caret = Some(caret_from_click(ui, job, lr.rect, pointer));
                                                        }
                                                        self.editor_intent = Some(EditTarget::SummaryLine(idx));
                                                    }
                                                },
                                            );
                                            if done != task.done {
                                                task.done = done;
                                                tasks_changed = true;
                                            }
                                        }
                                    }
                                } else {
                                    let is_heading = t.starts_with('#');
                                    let display_text = if let Some(rest) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
                                        format!("• {rest}")
                                    } else if is_heading {
                                        t.trim_start_matches('#').trim().to_string()
                                    } else {
                                        t.to_string()
                                    };
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(text_w, 0.0),
                                        eframe::egui::Layout::top_down(eframe::egui::Align::Min),
                                        |ui| {
                                            let editing = matches!(
                                                &self.block_editor,
                                                Some(be) if be.target == EditTarget::SummaryLine(idx)
                                            );
                                            if editing {
                                                if let Some(be) = &mut self.block_editor {
                                                    let clear = egui::Color32::TRANSPARENT;
                                                    let measure = ui.add(egui::Label::new(markdown_job(
                                                        ui,
                                                        &display_text,
                                                        clear,
                                                        None,
                                                        theme::cur().accent_text,
                                                    )));
                                                    let rect = measure.rect;
                                                    let mut child = ui.new_child(
                                                        egui::UiBuilder::new()
                                                            .max_rect(rect)
                                                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                                                    );
                                                    let resp = child.add(
                                                        egui::TextEdit::singleline(&mut be.buffer)
                                                            .id(block_editor_id(be.target))
                                                            .frame(egui::Frame::NONE)
                                                            .desired_width(rect.width())
                                                            .text_color(theme::cur().label),
                                                    );
                                                    resp.request_focus();
                                                    self.editor_rect = Some(rect);
                                                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                                        self.editor_cancel = true;
                                                    }
                                                    if resp.lost_focus() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                                        self.editor_commit = true;
                                                    }
                                                }
                                            } else {
                                                let job = markdown_job(
                                        ui,
                                        &display_text,
                                        theme::cur().label,
                                        if is_heading { Some(theme::cur().label) } else { None },
                                        theme::cur().accent_text,
                                    );
                                                let lr = ui.add(
                                                    egui::Label::new(job.clone()).sense(egui::Sense::click()),
                                                ).on_hover_cursor(egui::CursorIcon::PointingHand);
                                                if lr.clicked()
                                                    && self.block_editor.as_ref().map_or(true, |be| {
                                                        be.target != EditTarget::SummaryLine(idx)
                                                    })
                                                {
                                                    if let Some(pointer) = lr.interact_pointer_pos() {
                                                        self.editor_caret = Some(caret_from_click(ui, job, lr.rect, pointer));
                                                    }
                                                    self.editor_intent = Some(EditTarget::SummaryLine(idx));
                                                }
                                            }
                                        },
                                    );
                                }
                                if has_cite {
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if ui
                                            .add(egui::Button::new(format!("[{}]", cite_refs.len())))
                                            .on_hover_text(crate::i18n::tr(self.lang, crate::i18n::T::TipCite))
                                            .clicked()
                                        {
                                            cite_clicked = Some(idx);
                                        }
                                    });
                                }
                            });
                            let row_rect = row.response.rect;
                            let can_edit = data.parts.len() < 2;
                            let editing = matches!(
                                &self.block_editor,
                                Some(be) if be.target == EditTarget::SummaryLine(idx)
                            );
                            if can_edit && !editing && pointer_in_visible(ui, row_rect) {
                                let modified = data
                                    .gen_summary
                                    .as_ref()
                                    .and_then(|g| crate::session::line_at(g, idx))
                                    .is_some_and(|orig| orig != line);
                                if modified {
                                    let tip = crate::i18n::tr(
                                        self.lang,
                                        crate::i18n::T::TipRevertGenerated,
                                    );
                                    if revert_chip(
                                        ui,
                                        egui::Id::new(("sum-revert", idx)),
                                        egui::pos2(row_rect.right() - 2.0, row_rect.bottom() - 2.0),
                                        &tip,
                                    ) {
                                        self.editor_revert_line = Some(idx);
                                    }
                                }
                            }
                        }
                        if data.citations.is_empty() && !self.sum_status.contains_key(&data.dir) {
                            if ui
                                .add(egui::Button::new(crate::i18n::tr(self.lang, crate::i18n::T::EnhanceCitations)))
                                .on_hover_text(crate::i18n::tr(self.lang, crate::i18n::T::TipEnhance))
                                .clicked()
                            {
                                enhance_clicked = true;
                            }
                        }
                    });
                let sum_secondary = pointer_in_visible(ui, card.response.rect)
                    && ui.input(|i| i.pointer.secondary_clicked());
                container_context_menu(&card.response, sum_secondary, |ui| {
                    if ui.button(crate::i18n::tr(self.lang, crate::i18n::T::CopySummary)).clicked() {
                        ui.ctx().copy_text(summary_text.clone());
                        self.copied_at = Some(std::time::Instant::now());
                        ui.close();
                    }
                });
                if let Some(idx) = cite_clicked {
                    self.cite_dialog = Some(idx);
                }
                if enhance_clicked {
                    self.start_summarize(data.dir.clone());
                }
                if tasks_changed && !self.view_full_meeting {
                    crate::tasks::save(&data.dir, &data.tasks).ok();
                    let counts = crate::tasks::counts(&data.tasks);
                    if let Some(sess) = self.sessions.iter_mut().find(|x| x.dir == data.dir) {
                        sess.tasks = counts;
                    }
                }
                ui.add_space(12.0);
            }
            if data.summary.is_none()
                && self.view_full_meeting
                && data.parts.len() > 1
                && !self.sum_status.contains_key(&data.dir)
            {
                let all_ready = data.parts.iter().all(|p| !p.utterances.is_empty());
                let label = crate::i18n::tr(self.lang, crate::i18n::T::SummarizeFullMeeting)
                    .replace("{n}", &data.parts.len().to_string());
                if ui
                    .add_enabled(all_ready, egui::Button::new(label))
                    .clicked()
                {
                    let parts_payload: Vec<(String, Vec<Utterance>)> = data
                        .parts
                        .iter()
                        .enumerate()
                        .map(|(i, p)| (format!("Part {}", i + 1), p.utterances.clone()))
                        .collect();
                    let latest = data.parts.last().map(|p| p.dir.clone()).unwrap_or_else(|| data.dir.clone());
                    let st = self.settings.clone();
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.combined_sum_rx = Some(rx);
                    std::thread::spawn(move || {
                        let mut log = |_l: String| {};
                        let res = crate::summarize::summarize_combined(&latest, &parts_payload, &st, &mut log)
                            .map_err(|e| e.to_string());
                        let _ = tx.send((latest, res));
                    });
                }
                if !all_ready {
                    ui.label(
                        RichText::new(crate::i18n::tr(self.lang, crate::i18n::T::TranscribeAllPartsFirst))
                            .small()
                            .color(theme::cur().label_secondary),
                    );
                }
                ui.add_space(8.0);
            }
            if turns.is_empty() {
                if self.jobs.contains_key(&data.dir) {
                    self.render_live_partial(ui, data);
                } else {
                    self.live_partial = (None, Vec::new());
                    let key = if data.has_transcript {
                        crate::i18n::T::TranscriptEmpty
                    } else {
                        crate::i18n::T::NoTranscriptYet
                    };
                    ui.label(RichText::new(crate::i18n::tr(self.lang, key)).color(theme::cur().label_secondary).italics());
                }
            }
            let retranscribing = self.jobs.contains_key(&data.dir) && data.has_transcript;
            if retranscribing {
                self.render_live_partial(ui, data);
                ui.label(
                    RichText::new(crate::i18n::tr(self.lang, crate::i18n::T::PrevTranscript))
                        .small()
                        .color(theme::cur().amber),
                );
            }
            if let Some(target) = matches.get(self.find_sel) {
                if *target >= self.turns_shown {
                    self.turns_shown = (*target + 60).min(turns.len());
                }
            }
            let total_turns = turns.len();
            let user_name = self.settings.user_name.trim().to_string();
            let old_scope = ui.scope(|ui| {
            if retranscribing {
                ui.multiply_opacity(0.5);
            }
            for (i, u) in turns.iter().enumerate().take(self.turns_shown) {
                if !find_terms.is_empty() && !matches.contains(&i) {
                    continue;
                }
                let is_user = u.speaker == "Me";
                let display = if is_user && !user_name.is_empty() {
                    user_name.clone()
                } else {
                    u.speaker.clone()
                };
                if let Some(divider) = part_dividers.get(&i) {
                    ui.horizontal(|ui| {
                        let w = ui.available_width();
                        ui.add_space(w * 0.12);
                        ui.label(
                            RichText::new(format!("── {divider} ──"))
                                .small()
                                .color(theme::cur().label_secondary),
                        );
                    });
                    ui.add_space(4.0);
                }
                let is_active = Some(i) == active_turn;
                let view_right = ui.clip_rect().right();
                let row_left = ui.cursor().min.x;
                let row_w = (view_right - row_left).max(100.0);
                let bubble_w = (row_w * 0.618).max(200.0).min(row_w);
                let col_left = if is_user { view_right - bubble_w } else { row_left };
                let y0 = ui.cursor().min.y;
                let pane_bottom = ui.ctx().content_rect().bottom() + 2000.0;
                let has_player = self.player.is_some();
                let row = ui
                    .scope_builder(
                        egui::UiBuilder::new().max_rect(egui::Rect::from_min_max(
                            egui::pos2(col_left, y0),
                            egui::pos2(col_left + bubble_w, pane_bottom),
                        )),
                        |ui| {
                                ui.set_width(bubble_w);
                                ui.horizontal(|ui| {
                                    let mut stamp_clicked = false;
                                    let mut clip_clicked = false;
                                    if is_user {
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            ui.label(RichText::new(&display).small().color(theme::cur().label_secondary));
                                            if has_player {
                                                stamp_clicked = ui.add(
                                                    egui::Button::new(RichText::new(fmt_duration(u.start)).small().color(theme::cur().accent_text)).frame(false),
                                                ).clicked();
                                            } else {
                                                ui.label(RichText::new(fmt_duration(u.start)).small().color(theme::cur().label_secondary));
                                            }
                                        });
                                    } else {
                                        ui.label(RichText::new(&display).small().color(theme::cur().label_secondary));
                                        if has_player {
                                            stamp_clicked = ui.add(
                                                egui::Button::new(RichText::new(fmt_duration(u.start)).small().color(theme::cur().accent_text)).frame(false),
                                            ).on_hover_text(crate::i18n::tr(self.lang, crate::i18n::T::PlayerPlay)).clicked();
                                            clip_clicked = ui.add(
                                                egui::Button::new(RichText::new(crate::i18n::tr(self.lang, crate::i18n::T::PlayMessage)).small().color(theme::cur().label_secondary)).frame(false),
                                            ).clicked();
                                        } else {
                                            ui.label(RichText::new(fmt_duration(u.start)).small().color(theme::cur().label_secondary));
                                        }
                                    }
                                    if let Some(p) = &mut self.player {
                                        if stamp_clicked {
                                            p.seek(u.start);
                                            p.play_session();
                                            self.follow_playback = true;
                                        } else if clip_clicked {
                                            p.play_clip(u.start, u.end);
                                            self.follow_playback = true;
                                        }
                                    }
                                });
                                let fill = if is_user {
                                    theme::cur().user_bubble_bg
                                } else if is_active {
                                    crate::ui_theme::tint_over(theme::cur().accent, theme::cur().bg_card, 28)
                                } else {
                                    theme::cur().bg_card
                                };
                                let stroke = if is_active && !is_user {
                                    egui::Stroke::new(1.0, theme::cur().accent)
                                } else {
                                    egui::Stroke::NONE
                                };
                                let content_max = (bubble_w - 2.0 * BUBBLE_PAD).max(80.0);
                                let text_w = text_width_px(ui, &u.text, &egui::TextStyle::Body.resolve(ui.style())).min(content_max);
                                let frame_w = (text_w + 2.0 * BUBBLE_PAD).min(bubble_w);
                                let frame_left = if is_user { col_left + bubble_w - frame_w } else { col_left };
                                let turn_key = crate::session::turn_key(u.start);
                                let bub = ui.scope_builder(
                                    egui::UiBuilder::new().max_rect(egui::Rect::from_min_max(
                                        egui::pos2(frame_left, ui.cursor().min.y),
                                        egui::pos2(frame_left + frame_w, pane_bottom),
                                    )),
                                    |ui| {
                                        bubble_frame(ui, frame_w, fill, stroke, |ui| {
                                            let editing = matches!(
                                                &self.block_editor,
                                                Some(be) if be.target == EditTarget::Turn(turn_key)
                                            );
                                            if editing {
                                                if let Some(be) = &mut self.block_editor {
                                                    let bubble_fg = if is_user {
                                                        theme::cur().user_bubble_fg
                                                    } else {
                                                        theme::cur().label
                                                    };
                                                    let clear = egui::Color32::TRANSPARENT;
                                                    let no_terms: Vec<String> = Vec::new();
                                                    let buffer = be.buffer.clone();
                                                    let measure = ui.scope(|ui| {
                                                        if find_terms.is_empty() {
                                                            ui.label(markdown_job(ui, &buffer, clear, None, clear));
                                                        } else {
                                                            highlighted_text(ui, &buffer, &no_terms, clear, clear);
                                                        }
                                                    });
                                                    let rect = measure.response.rect;
                                                    let mut child = ui.new_child(
                                                        egui::UiBuilder::new()
                                                            .max_rect(rect)
                                                            .layout(egui::Layout::top_down(egui::Align::Min)),
                                                    );
                                                    let resp = child.add(
                                                        egui::TextEdit::multiline(&mut be.buffer)
                                                            .id(block_editor_id(be.target))
                                                            .frame(egui::Frame::NONE)
                                                            .desired_width(rect.width())
                                                            .text_color(bubble_fg),
                                                    );
                                                    resp.request_focus();
                                                    self.editor_rect = Some(rect);
                                                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                                        self.editor_cancel = true;
                                                    }
                                                    if resp.lost_focus()
                                                        || ui.input(|i| {
                                                            i.modifiers.ctrl && i.key_pressed(egui::Key::Enter)
                                                        })
                                                    {
                                                        self.editor_commit = true;
                                                    }
                                                }
                                            } else {
                                                let fg = if is_user {
                                                    theme::cur().user_bubble_fg
                                                } else {
                                                    theme::cur().label
                                                };
                                                if find_terms.is_empty() {
                                                    let emph = if is_user {
                                                        theme::cur().user_bubble_hit
                                                    } else {
                                                        theme::cur().accent_text
                                                    };
                                                    ui.label(markdown_job(ui, &u.text, fg, None, emph));
                                                } else {
                                                    let hit = if is_user {
                                                        theme::cur().user_bubble_hit
                                                    } else {
                                                        theme::cur().accent_text
                                                    };
                                                    highlighted_text(ui, &u.text, &find_terms, fg, hit);
                                                }
                                            }
                                        });
                                    },
                                );
                                let can_edit = data.parts.len() < 2;
                                let editing_turn = matches!(
                                    &self.block_editor,
                                    Some(be) if be.target == EditTarget::Turn(turn_key)
                                );
                                if can_edit && !editing_turn {
                                    let overlay = ui.interact(
                                        bub.response.rect,
                                        egui::Id::new(("turn-edit", turn_key)),
                                        egui::Sense::click(),
                                    ).on_hover_cursor(egui::CursorIcon::PointingHand);
                                    if overlay.clicked() {
                                        if let Some(pointer) = overlay.interact_pointer_pos() {
                                            let font = egui::TextStyle::Body.resolve(ui.style());
                                            let fg = if is_user { theme::cur().user_bubble_fg } else { theme::cur().label };
                                            let wrap = (bub.response.rect.width() - 2.0 * BUBBLE_PAD).max(80.0);
                                            let galley = ui.painter().layout(u.text.clone(), font, fg, wrap);
                                            let origin = bub.response.rect.min + egui::vec2(BUBBLE_PAD, BUBBLE_PAD);
                                            self.editor_caret = Some(galley.cursor_from_pos(pointer - origin).index.0);
                                        }
                                        self.editor_intent = Some(EditTarget::Turn(turn_key));
                                    }
                                    let modified = data
                                        .orig_turn_texts
                                        .get(&turn_key)
                                        .is_some_and(|orig| orig != &u.text);
                                    if modified && pointer_in_visible(ui, bub.response.rect) {
                                        let tip = crate::i18n::tr(
                                            self.lang,
                                            crate::i18n::T::TipRevertGenerated,
                                        );
                                        if revert_chip(
                                            ui,
                                            egui::Id::new(("turn-revert", turn_key)),
                                            egui::pos2(bub.response.rect.right() - 4.0, bub.response.rect.bottom() - 4.0),
                                            &tip,
                                        ) {
                                            self.editor_revert_turn = Some(turn_key);
                                        }
                                    }
                                }
                        },
                    )
                    .response;
                if find_terms.is_empty() || matches.contains(&i) {
                    turn_rects.push(row.rect);
                }
                let (text, stamp, speaker) =
                    (u.text.clone(), fmt_duration(u.start), u.speaker.clone());
                let turn_secondary = pointer_in_visible(ui, row.rect)
                    && click_on_top_layer(ui)
                    && ui.input(|i| i.pointer.secondary_clicked());
                container_context_menu(&row, turn_secondary, |ui| {
                    if ui.button(crate::i18n::tr(self.lang, crate::i18n::T::CopyLine)).clicked() {
                        ui.ctx().copy_text(text.clone());
                        ui.close();
                    }
                    if ui.button(crate::i18n::tr(self.lang, crate::i18n::T::CopyWithTimeSpeaker)).clicked() {
                        ui.ctx().copy_text(format!("[{stamp}] {speaker}: {text}"));
                        ui.close();
                    }
                });
            }
            });
            let _ = old_scope;
            if self.turns_shown < total_turns {
                let last_bottom = turn_rects.last().map(|r| r.bottom()).unwrap_or(0.0);
                let clip_bottom = ui.clip_rect().bottom();
                ui.label(RichText::new("…").small().color(theme::cur().label_secondary));
                if last_bottom < clip_bottom + 120.0 {
                    self.turns_shown = (self.turns_shown + 60).min(total_turns);
                    ui.ctx().request_repaint();
                }
            }
            self.detail_turn_rects = turn_rects;
            if self.player.is_some() && !data.utterances.is_empty() {
                ui.add_space(viewport_h * 0.5);
            }
        });
        let cur_y = t_out.state.clamped_offset().y;
        let pointer_in_scroll = ui
            .input(|i| i.pointer.hover_pos())
            .map(|p| t_out.inner_rect.contains(p))
            .unwrap_or(false);
        let manual_wheel = pointer_in_scroll && ui.input(|i| i.smooth_scroll_delta.y.abs() > 0.0);
        if manual_wheel && self.scroll_anim.is_none() {
            self.follow_playback = false;
        }
        if active_turn != self.last_active_turn {
            self.last_active_turn = active_turn;
            if self.follow_playback && find_terms.is_empty() {
                if let Some(idx) = active_turn {
                    if let Some(rect) = self.detail_turn_rects.get(idx) {
                        let content_top = rect.top() - clip_top + cur_y;
                        let target = (content_top - viewport_h * 0.25).max(0.0);
                        if (target - cur_y).abs() > 4.0 {
                            let from = if crate::motion::animations_enabled() { cur_y } else { target };
                            self.scroll_anim = Some((from, target, std::time::Instant::now()));
                            ui.ctx().request_repaint();
                        }
                    }
                }
            }
        }
        self.process_editor(ui, data);
        if back {
            self.stop_player();
        }
        back
    }

    fn process_editor(&mut self, ui: &mut egui::Ui, data: &mut DetailData) {
        let clicked_outside = self.editor_intent.is_none()
            && self.block_editor.is_some()
            && ui.input(|i| i.pointer.primary_pressed())
            && ui
                .input(|i| i.pointer.latest_pos())
                .zip(self.editor_rect)
                .is_some_and(|(p, r)| !r.contains(p));
        if clicked_outside {
            self.editor_commit = true;
        }
        if self.editor_cancel {
            self.editor_cancel = false;
            self.block_editor = None;
        }
        if self.editor_commit {
            self.editor_commit = false;
            if let Some(ed) = self.block_editor.take() {
                commit_block_editor(data, &ed);
            }
        }
        if let Some(target) = self.editor_intent.take() {
            if let Some(ed) = self.block_editor.take() {
                commit_block_editor(data, &ed);
            }
            let counts = crate::tasks::counts(&data.tasks);
            if let Some(sess) = self.sessions.iter_mut().find(|x| x.dir == data.dir) {
                sess.tasks = counts;
            }
            let buffer = match target {
                EditTarget::SummaryLine(idx) => crate::session::line_at(
                    data.summary.as_deref().unwrap_or(""),
                    idx,
                )
                .unwrap_or("")
                .to_string(),
                EditTarget::Turn(key) => data
                    .turn_edits
                    .get(&key)
                    .or(data.orig_turn_texts.get(&key))
                    .cloned()
                    .unwrap_or_default(),
            };
            if let Some(index) = self.editor_caret.take() {
                let clamped = index.min(buffer.chars().count());
                let mut state = egui::widgets::text_edit::TextEditState::default();
                state.cursor.set_char_range(Some(egui::text::CCursorRange::one(
                    egui::text::CCursor {
                        index: egui::text::CharIndex(clamped),
                        prefer_next_row: true,
                    },
                )));
                state.store(ui.ctx(), block_editor_id(target));
            }
            self.block_editor = Some(BlockEditor { target, buffer });
        }
        if let Some(idx) = self.editor_revert_line.take() {
            revert_summary_line(data, idx);
            let counts = crate::tasks::counts(&data.tasks);
            if let Some(sess) = self.sessions.iter_mut().find(|x| x.dir == data.dir) {
                sess.tasks = counts;
            }
        }
        if let Some(key) = self.editor_revert_turn.take() {
            revert_turn(data, key);
        }
    }

    fn stop_player(&mut self) {
        self.player = None;
        self.player_dir = None;
        self.player_failed = false;
        self.is_scrubbing = false;
        self.last_active_turn = None;
        self.scroll_anim = None;
    }

    fn ensure_player_for(&mut self, data: &DetailData) {
        let full = self.view_full_meeting && data.parts.len() > 1;
        let key = if full {
            format!("full:{}", data.dir.display())
        } else {
            format!("part:{}", data.dir.display())
        };
        if self.player_dir.as_deref() == Some(key.as_str()) {
            return;
        }
        self.stop_player();
        let loaded = if full {
            let mut files = Vec::new();
            for part in &data.parts {
                let base_ms = (part.offset_s * 1000.0).round() as u64;
                for (_, t) in &part.meta.tracks {
                    files.push((part.dir.join(&t.file), base_ms + t.start_offset_ms));
                }
            }
            crate::player::Player::load_files(files, self.settings.player_volume)
        } else {
            let Some(meta) = self
                .sessions
                .iter()
                .find(|s| s.dir == data.dir)
                .and_then(|s| s.meta.as_ref())
            else {
                return;
            };
            if meta.tracks.is_empty() {
                return;
            }
            crate::player::Player::load_session(&data.dir, &meta.tracks, self.settings.player_volume)
        };
        match loaded {
            Ok(p) => {
                self.player = Some(p);
                self.player_dir = Some(key);
            }
            Err(_) => self.player_failed = true,
        }
    }

    fn player_bar(&mut self, ui: &mut egui::Ui) {
        if self.player_dir.is_none() {
            return;
        }
        let lang = self.lang;
        if self.player_failed {
            ui.label(
                RichText::new(crate::i18n::tr(lang, crate::i18n::T::PlayerLoadFailed))
                    .small()
                    .color(theme::cur().text_danger),
            );
            return;
        }
        if !ui.ctx().egui_wants_keyboard_input() && !self.show_settings {
            let mut toggle = false;
            let mut skip = 0.0;
            let mut mute = false;
            ui.input(|i| {
                if i.key_pressed(egui::Key::Space) { toggle = true; }
                if i.key_pressed(egui::Key::ArrowLeft) { skip -= 5.0; }
                if i.key_pressed(egui::Key::ArrowRight) { skip += 15.0; }
                if i.key_pressed(egui::Key::M) { mute = true; }
            });
            if let Some(p) = &mut self.player {
                if toggle { p.toggle(); }
                if skip != 0.0 { p.skip(skip); }
                if mute {
                    p.set_muted(!p.muted);
                    self.settings.player_volume = p.volume;
                    let _ = self.settings.save();
                }
            }
        }
        let part_ticks: Vec<f32> = if self.view_full_meeting {
            if let View::Detail(d) = &self.view {
                if d.parts.len() > 1 {
                    let durs: Vec<f64> = d.parts.iter().map(|p| p.meta.duration_s()).collect();
                    crate::linked::scrubber_ticks(&durs)
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };
        let Some(p) = self.player.as_mut() else { return };
        if let Some(err) = p.error.clone() {
            ui.add_space(4.0);
            ui.separator();
            ui.label(
                RichText::new(format!("{}: {err}", crate::i18n::tr(lang, crate::i18n::T::PlayerLoadFailed)))
                    .small()
                    .color(theme::cur().text_danger),
            );
            return;
        }
        let ready = p.duration_s > 0.0;
        let playing = p.is_playing();
        let duration = p.duration_s.max(0.01);
        let live_pos = p.position_s().min(duration);

        ui.add_space(4.0);
        ui.separator();
        egui::Frame::new()
            .fill(theme::cur().bg_card)
            .inner_margin(egui::Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let bar_h = ui.spacing().interact_size.y * 0.55;
                let (rect, resp) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), bar_h),
                    egui::Sense::click_and_drag(),
                );
                let pos_frac = if self.is_scrubbing {
                    (self.scrub_pos_s / duration).clamp(0.0, 1.0) as f32
                } else {
                    (live_pos / duration).clamp(0.0, 1.0) as f32
                };
                let cy = rect.center().y;
                let track = egui::Rect::from_min_max(
                    egui::pos2(rect.left(), cy - 2.0),
                    egui::pos2(rect.right(), cy + 2.0),
                );
                ui.painter().rect_filled(track, 2.0, theme::cur().separator);
                for tick in &part_ticks {
                    let tx = rect.left() + rect.width() * tick;
                    ui.painter().line_segment(
                        [egui::pos2(tx, cy - 4.0), egui::pos2(tx, cy + 4.0)],
                        egui::Stroke::new(2.0, theme::cur().bg_window),
                    );
                }
                let played_x = rect.left() + rect.width() * pos_frac;
                let played = egui::Rect::from_min_max(
                    egui::pos2(rect.left(), cy - 2.0),
                    egui::pos2(played_x, cy + 2.0),
                );
                ui.painter().rect_filled(played, 2.0, theme::cur().accent);
                let hovered = resp.hovered() || resp.dragged() || self.is_scrubbing;
                let radius = if hovered { 5.5 } else { 4.0 };
                ui.painter().circle_filled(egui::pos2(played_x, cy), radius, theme::cur().accent);
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if resp.clicked() || resp.dragged() {
                    if let Some(pos) = resp.interact_pointer_pos() {
                        let frac = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0) as f64;
                        self.is_scrubbing = true;
                        self.scrub_pos_s = frac * duration;
                    }
                }
                if resp.drag_stopped() || (resp.clicked() && self.is_scrubbing) {
                    p.seek(self.scrub_pos_s);
                    self.is_scrubbing = false;
                }

                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let label = if playing {
                        crate::i18n::tr(lang, crate::i18n::T::PlayerPause)
                    } else {
                        crate::i18n::tr(lang, crate::i18n::T::PlayerPlay)
                    };
                    let play_btn = egui::Button::new(RichText::new(label).strong())
                        .min_size(egui::Vec2::new(64.0, ui.spacing().interact_size.y));
                    if ui.add_enabled(ready, play_btn).clicked() {
                        p.toggle();
                    }
                    if ui
                        .add_enabled(ready, egui::Button::new("-5 s"))
                        .on_hover_text(crate::i18n::tr(lang, crate::i18n::T::PlayerBack5))
                        .clicked()
                    {
                        p.skip(-5.0);
                    }
                    if ui
                        .add_enabled(ready, egui::Button::new("+15 s"))
                        .on_hover_text(crate::i18n::tr(lang, crate::i18n::T::PlayerFwd15))
                        .clicked()
                    {
                        p.skip(15.0);
                    }
                    let shown_pos = if self.is_scrubbing { self.scrub_pos_s } else { live_pos };
                    ui.label(
                        RichText::new(format!(
                            "{} / {}",
                            crate::session::fmt_duration(shown_pos),
                            crate::session::fmt_duration(p.duration_s)
                        ))
                        .monospace()
                        .small()
                        .color(theme::cur().label_secondary),
                    );
                    if !ready {
                        ui.label(
                            RichText::new(crate::i18n::tr(lang, crate::i18n::T::LoadingAudio))
                                .small()
                                .color(theme::cur().label_secondary),
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let mute_label = if p.muted {
                            crate::i18n::tr(lang, crate::i18n::T::PlayerUnmute)
                        } else {
                            crate::i18n::tr(lang, crate::i18n::T::PlayerMute)
                        };
                        let btn_size = ui.spacing().interact_size.y;
                        let mute_resp = ui
                            .add(
                                egui::Button::new("")
                                    .min_size(egui::Vec2::splat(btn_size)),
                            )
                            .on_hover_text(mute_label);
                        paint_speaker_icon(
                            ui,
                            mute_resp.rect.shrink(btn_size * 0.22),
                            p.muted,
                            theme::cur().label,
                        );
                        if mute_resp.clicked() {
                            p.set_muted(!p.muted);
                            let _ = self.settings.save();
                        }
                        ui.add_space(btn_size * 0.25);
                        if ui.available_width() > 130.0 {
                            let mut vol = p.volume;
                            let r = ui.scope(|ui| {
                                ui.spacing_mut().slider_width = 76.0;
                                ui.add(egui::Slider::new(&mut vol, 0.0..=1.0).show_value(false))
                            }).inner;
                            if r.changed() {
                                p.set_volume(vol);
                                self.settings.player_volume = p.volume;
                            }
                            if r.drag_stopped() {
                                let _ = self.settings.save();
                            }
                            r.on_hover_text(crate::i18n::tr(lang, crate::i18n::T::PlayerVolume));
                        } else {
                            ui.menu_button(crate::i18n::tr(lang, crate::i18n::T::PlayerVolume), |ui| {
                                let mut vol = p.volume;
                                if ui.add(egui::Slider::new(&mut vol, 0.0..=1.0).show_value(true)).changed() {
                                    p.set_volume(vol);
                                    self.settings.player_volume = p.volume;
                                }
                            });
                        }
                    });
                });
            });
    }

    fn invalidate_index(&mut self) {
        self.content_index = None;
        self.content_hits.clear();
        self.index_building = false;
    }

    /// Recompute content-search hits from the (already built) index.
    fn refresh_content_hits(&mut self) {
        let terms = crate::search::split_terms(&self.query);
        self.content_hits = self
            .content_index
            .as_ref()
            .map(|idx| crate::search::search_content(idx, &terms))
            .unwrap_or_default();
    }

    /// Build the transcript+summary text index on a background thread (once).
    fn ensure_index(&mut self) {
        if self.content_index.is_some() || self.index_building {
            return;
        }
        self.index_building = true;
        let tx = self.index_tx.clone();
        let root = self.root.clone();
        std::thread::spawn(move || {
            let mut index = crate::search::ContentIndex::new();
            if let Ok(rd) = std::fs::read_dir(&root) {
                for entry in rd.flatten() {
                    let dir = entry.path();
                    if !dir.is_dir() {
                        continue;
                    }
                    let mut text = String::new();
                    for name in ["transcript.md", "summary.md"] {
                        if let Ok(t) = std::fs::read_to_string(dir.join(name)) {
                            text.push_str(&t.to_lowercase());
                            text.push('\n');
                        }
                    }
                    if !text.is_empty() {
                        index.insert(dir, text);
                    }
                }
            }
            let _ = tx.send(std::sync::Arc::new(index));
        });
    }

    /// Should this session row be visible under the current query + filters?
    fn set_selected_tag(&mut self, tag: Option<String>) {
        self.selected_tag = tag.clone();
        self.settings.library_tag = tag.unwrap_or_default();
        let _ = self.settings.save();
    }

    fn set_date_filter(&mut self, f: crate::search::DateFilter) {
        self.date_filter = f;
        self.settings.library_filter = f.code().to_string();
        let _ = self.settings.save();
    }

    fn selected_dir(&self) -> Option<&std::path::Path> {
        match &self.view {
            View::Detail(d) => Some(d.dir.as_path()),
            View::List => None,
        }
    }

    fn session_visible(&self, session: &Session) -> bool {
        let terms = crate::search::split_terms(&self.query);
        if !crate::search::title_matches(session, &terms) {
            return false;
        }
        let session_tags = session.meta.as_ref().map(|m| m.tags.as_slice()).unwrap_or(&[]);
        if !crate::search::tag_matches(session_tags, self.selected_tag.as_deref()) {
            return false;
        }
        let started = session.meta.as_ref().map(|m| m.started_at.as_str()).unwrap_or("");
        if !self.date_filter.contains(started, &session.name, chrono::Local::now()) {
            return false;
        }
        crate::search::matches_filters(
            session.meta.as_ref(),
            session.dir.join("transcript.md").is_file(),
            session.dir.join("summary.md").is_file(),
            session.tasks,
            &self.filters,
        )
    }

    /// Long-running tasks: progress, pause/resume, cancel (B2 task center).
    fn tasks_card(&mut self, ui: &mut egui::Ui) {
        if self.jobs.is_empty() {
            return;
        }
        let mut dirs: Vec<PathBuf> = self.jobs.keys().cloned().collect();
        dirs.sort();
        egui::Frame::group(ui.style())
            .fill(theme::cur().bg_card)
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(crate::i18n::tr(self.lang, crate::i18n::T::Tasks)).text_style(egui::TextStyle::Heading).color(theme::cur().label).strong());
                for dir in dirs {
                    let name = self
                        .sessions
                        .iter()
                        .find(|x| x.dir == dir)
                        .map(|x| {
                            x.meta
                                .as_ref()
                                .and_then(|m| m.title.clone())
                                .unwrap_or_else(|| pretty_name(&x.name))
                        })
                        .map(|t| crate::humantime::relative_title(self.lang, &t, crate::humantime::now_local()))
                        .unwrap_or_else(|| {
                            dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
                        });
                    let name: String = name.chars().take(36).collect();
                    let Some(job) = self.jobs.get(&dir) else { continue };
                    let (frac, paused, queued, stage) = match &job.state {
                        JobState::Queued => (None, false, true, None),
                        JobState::Running { paused, stage, .. } => (job.fraction(), *paused, false, stage.clone()),
                    };
                    let cancel = job.cancel.clone();
                    let pause = job.pause.clone();
                    let cancelling = job.cancelling;
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(name));
                        match frac {
                            Some(f) => {

                                let f = if crate::motion::animations_enabled() {
                                    ui.ctx().animate_value_with_time(
                                        egui::Id::new(("jobprog", dir.clone())),
                                        f,
                                        0.25,
                                    )
                                } else {
                                    f
                                };
                                input_scoped(ui, |ui| ui.add(
                                    egui::ProgressBar::new(f)
                                        .desired_width(120.0)
                                        .desired_height(8.0)
                                        .fill(theme::cur().green),
                                ));
                                let pct_label = if f < 0.005 {
                                    stage.as_deref().unwrap_or("0%").replace('-', " ")
                                } else {
                                    format!("{}%", (f * 100.0) as u32)
                                };
                                ui.label(
                                    RichText::new(pct_label)
                                        .small()
                                        .color(theme::cur().label_secondary),
                                );
                            }
                            None => {
                                ui.label(
                                    RichText::new(if queued {
                                        crate::i18n::tr(self.lang, crate::i18n::T::Queued)
                                    } else {
                                        crate::i18n::tr(self.lang, crate::i18n::T::Working)
                                    })
                                        .small()
                                        .color(theme::cur().label_secondary),
                                );
                            }
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if cancelling {
                                ui.label(
                                    RichText::new(crate::i18n::tr(self.lang, crate::i18n::T::JobCancelling))
                                        .small()
                                        .color(theme::cur().label_secondary),
                                );
                            } else if ui.button(crate::i18n::tr(self.lang, crate::i18n::T::Cancel)).clicked() {
                                cancel.store(true, Ordering::Relaxed);
                                if queued {
                                    self.jobs.remove(&dir);
                                    self.job_queue.retain(|d| d != &dir);
                                } else if let Some(j) = self.jobs.get_mut(&dir) {
                                    j.cancelling = true;
                                }
                                ui.ctx().request_repaint();
                            }
                            if !queued {
                                let label = if paused {
                                    crate::i18n::tr(self.lang, crate::i18n::T::JobResume)
                                } else {
                                    crate::i18n::tr(self.lang, crate::i18n::T::JobPause)
                                };
                                let tip = if paused {
                                    crate::i18n::tr(self.lang, crate::i18n::T::TipJobResume)
                                } else {
                                    crate::i18n::tr(self.lang, crate::i18n::T::TipJobPause)
                                };
                                if ui.button(label).on_hover_text(tip).clicked() {
                                    pause.store(!paused, Ordering::Relaxed);
                                    if let Some(j) = self.jobs.get_mut(&dir) {
                                        if let JobState::Running { paused, .. } = &mut j.state {
                                            *paused = pause.load(Ordering::Relaxed);
                                        }
                                    }
                                }
                            }
                        });
                    });
                }
            });
        ui.add_space(12.0);
    }

    fn search_bar(&mut self, ui: &mut egui::Ui) {
        let has_active_filters = !self.filters.is_empty()
            || self.date_filter != crate::search::DateFilter::All
            || self.selected_tag.is_some()
            || !self.query.trim().is_empty();
        ui.horizontal(|ui| {
            let chip = |ui: &mut egui::Ui, on: bool, label: &str, tip: &str| {
                let text = RichText::new(label);
                let btn = if on {
                    egui::Button::new(text.color(egui::Color32::WHITE)).fill(theme::cur().accent)
                } else {
                    egui::Button::new(text.color(theme::cur().accent_text))
                        .fill(theme::cur().bg_card)
                        .stroke(egui::Stroke::new(1.0, theme::cur().separator))
                };
                ui.add(btn).on_hover_text(tip).clicked()
            };
            if chip(ui, self.filters.transcribed, crate::i18n::tr(self.lang, crate::i18n::T::ChipTranscribed), crate::i18n::tr(self.lang, crate::i18n::T::TipChipTranscribed)) {
                self.filters.transcribed = !self.filters.transcribed;
            }
            if chip(ui, self.filters.summarized, crate::i18n::tr(self.lang, crate::i18n::T::ChipSummarized), crate::i18n::tr(self.lang, crate::i18n::T::TipChipSummarized)) {
                self.filters.summarized = !self.filters.summarized;
            }
            if chip(ui, self.filters.todo, crate::i18n::tr(self.lang, crate::i18n::T::TodoFilter), crate::i18n::tr(self.lang, crate::i18n::T::TipChipTodo)) {
                self.filters.todo = !self.filters.todo;
            }
            if has_active_filters {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(crate::i18n::tr(self.lang, crate::i18n::T::Clear))
                                    .small()
                                    .color(theme::cur().accent_text),
                            )
                            .frame(false),
                        )
                        .on_hover_text(crate::i18n::tr(self.lang, crate::i18n::T::ClearSearchFilters))
                        .clicked()
                    {
                        self.filters = crate::search::Filters::default();
                        self.set_date_filter(crate::search::DateFilter::All);
                        self.set_selected_tag(None);
                        self.query.clear();
                    }
                });
            }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let all_tags_label = crate::i18n::tr(self.lang, crate::i18n::T::AllTags);
            let cur_tag_label = self
                .selected_tag
                .as_ref()
                .map(|t| format!("# {t}"))
                .unwrap_or_else(|| crate::i18n::tr(self.lang, crate::i18n::T::FilterByTag).to_string());
            let tag_resp = egui::ComboBox::from_id_salt("library-tag-filter")
                .selected_text(RichText::new(cur_tag_label).color(if self.selected_tag.is_some() { theme::cur().accent_text } else { theme::cur().label_secondary }))
                .show_ui(ui, |ui| {
                    if ui.selectable_label(self.selected_tag.is_none(), all_tags_label).clicked() {
                        self.set_selected_tag(None);
                        ui.close();
                    }
                    for (tag, count) in crate::search::collect_tags(&self.sessions) {
                        let sel = self.selected_tag.as_deref().is_some_and(|t| t.eq_ignore_ascii_case(&tag));
                        if ui.selectable_label(sel, format!("# {tag} ({count})")).clicked() {
                            self.set_selected_tag(Some(tag));
                            ui.close();
                        }
                    }
                });
            tag_resp.response.on_hover_text(crate::i18n::tr(self.lang, crate::i18n::T::FilterByTag));
            let cur = self.date_filter;
            let label = crate::i18n::tr(self.lang, cur.i18n_key());
            let resp = egui::ComboBox::from_id_salt("library-date-filter")
                .selected_text(RichText::new(label).color(if cur != crate::search::DateFilter::All { theme::cur().accent_text } else { theme::cur().label_secondary }))
                .show_ui(ui, |ui| {
                    for opt in crate::search::DateFilter::ALL {
                        let opt_label = crate::i18n::tr(self.lang, opt.i18n_key());
                        if ui.selectable_label(cur == opt, opt_label).clicked() {
                            self.set_date_filter(opt);
                            ui.close();
                        }
                    }
                });
            resp.response.on_hover_text(crate::i18n::tr(self.lang, crate::i18n::T::FilterByDate));
        });
        ui.add_space(6.0);
        let search_resp = input_scoped(ui, |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .id(egui::Id::new("search-field"))
                    .desired_width(f32::INFINITY)
                    .margin(egui::Margin {
                        left: 28,
                        right: 10,
                        top: 10,
                        bottom: 10,
                    })
                    .hint_text(crate::i18n::tr(self.lang, crate::i18n::T::SearchPlaceholder)),
            )
            .on_hover_text(crate::i18n::tr(self.lang, crate::i18n::T::SearchHint))
        });
        let icon_col = if self.query.is_empty() { theme::cur().label_secondary } else { theme::cur().accent_text };
        let c = egui::pos2(search_resp.rect.left() + 14.0, search_resp.rect.center().y - 0.5);
        let stroke = egui::Stroke::new(1.4, icon_col);
        ui.painter().circle_stroke(c, 4.5, stroke);
        ui.painter().line_segment(
            [egui::pos2(c.x + 3.4, c.y + 3.4), egui::pos2(c.x + 6.4, c.y + 6.4)],
            stroke,
        );

        let terms = crate::search::split_terms(&self.query);
        if terms.join(" ").len() >= 2 {
            if self.content_index.is_none() && !self.index_building {
                self.ensure_index();
            }
            self.refresh_content_hits();
            if !self.content_hits.is_empty() {
                ui.add_space(2.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(crate::i18n::tr(self.lang, crate::i18n::T::InTranscripts))
                            .small()
                            .color(theme::cur().label_secondary),
                    );
                    let total_hits = self.content_hits.len();
                    for (dir, count) in self.content_hits.clone().into_iter().take(8) {
                        let name = dir
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_default();
                        let label = format!("{name} ({count})");
                        if ui
                            .add(egui::Button::new(RichText::new(label).small().color(theme::cur().accent_text)))
                            .clicked()
                        {
                            self.open_detail(dir);
                        }
                    }
                    if total_hits > 8 {
                        ui.label(RichText::new(format!("+{} more", total_hits - 8)).small().color(theme::cur().label_secondary));
                    }
                    if self.index_building {
                        ui.label(RichText::new(crate::i18n::tr(self.lang, crate::i18n::T::Indexing)).small().color(theme::cur().amber));
                    }
                });
            }
        }
        ui.add_space(6.0);
    }

    fn session_list(&mut self, ui: &mut egui::Ui) {
        self.search_bar(ui);
        ui.label(RichText::new(crate::i18n::tr(self.lang, crate::i18n::T::PreviousRecordings)).color(theme::cur().label).strong());
        ui.add_space(4.0);

        if self.sessions.is_empty() {
            ui.label(RichText::new(crate::i18n::tr(self.lang, crate::i18n::T::NoRecordingsYet)).color(theme::cur().label_secondary));
            ui.horizontal(|ui| {
                if ui.button(crate::i18n::tr(self.lang, crate::i18n::T::StartRecording)).clicked() {
                    self.start_recording();
                }
            });
            return;
        }

        let visible: Vec<Session> =
            self.sessions.clone().into_iter().filter(|s| self.session_visible(s)).collect();
        if visible.is_empty() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(crate::i18n::tr(self.lang, crate::i18n::T::NoMatch)).color(theme::cur().label_secondary));
                if ui.button(crate::i18n::tr(self.lang, crate::i18n::T::ClearSearchFilters)).clicked() {
                    self.query.clear();
                    self.filters = crate::search::Filters::default();
                    self.set_date_filter(crate::search::DateFilter::All);
                    self.set_selected_tag(None);
                }
            });
        }
        #[derive(Clone, Copy)]
        enum ListRow {
            Single(usize),
            Parent(usize, usize),
            Child(usize, usize),
        }
        let chains = crate::linked::build_chains(&visible);
        let mut rows: Vec<ListRow> = Vec::new();
        for chain in &chains {
            if chain.part_indices.len() == 1 {
                rows.push(ListRow::Single(chain.part_indices[0]));
            } else {
                let latest = *chain.part_indices.last().unwrap_or(&chain.part_indices[0]);
                rows.push(ListRow::Parent(chain.part_indices.len(), latest));
                if self.expanded_chains.contains(&chain.root_name) {
                    for (pi, &idx) in chain.part_indices.iter().enumerate() {
                        rows.push(ListRow::Child(idx, pi + 1));
                    }
                }
            }
        }
        let stride = self.row_stride;
        let mut toggle_chain: Option<String> = None;
        ScrollArea::vertical()
            .id_salt("library-list-scroll")
            .auto_shrink([false, true])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
            .show_rows(ui, stride, rows.len(), |ui, range| {
                let now = crate::humantime::now_local();
                for r in rows.iter().take(range.end).skip(range.start) {
                    match *r {
                        ListRow::Single(idx) => {
                            if let Some(s) = visible.get(idx) {
                                let sel = Some(s.dir.as_path()) == self.selected_dir();
                                self.session_row(ui, s, now, None, &mut toggle_chain, sel);
                            }
                        }
                        ListRow::Child(idx, part_no) => {
                            if let Some(s) = visible.get(idx) {
                                let sel = Some(s.dir.as_path()) == self.selected_dir();
                                ui.indent(("chain-child", idx), |ui| {
                                    self.session_row(ui, s, now, Some(part_no), &mut toggle_chain, sel);
                                });
                            }
                        }
                        ListRow::Parent(part_count, latest_idx) => {
                            if let Some(s) = visible.get(latest_idx) {
                                let root_name = chains
                                    .iter()
                                    .find(|c| c.part_indices.contains(&latest_idx))
                                    .map(|c| c.root_name.clone())
                                    .unwrap_or_default();
                                let mut total_s = 0.0;
                                let mut total_bytes = 0u64;
                                let mut tasks = (0usize, 0usize);
                                if let Some(c) = chains.iter().find(|c| c.root_name == root_name) {
                                    for &pi in &c.part_indices {
                                        if let Some(ps) = visible.get(pi) {
                                            if let Some(m) = &ps.meta {
                                                total_s += m.duration_s();
                                                total_bytes += m.total_bytes();
                                            }
                                            tasks.0 += ps.tasks.0;
                                            tasks.1 += ps.tasks.1;
                                        }
                                    }
                                }
                                let selected = chains
                                    .iter()
                                    .find(|c| c.root_name == root_name)
                                    .is_some_and(|c| {
                                        c.part_indices.iter().any(|&pi| {
                                            visible.get(pi).is_some_and(|ps| Some(ps.dir.as_path()) == self.selected_dir())
                                        })
                                    });
                                self.chain_parent_row(
                                    ui, s, part_count, now, &mut toggle_chain, root_name,
                                    (total_s, total_bytes, tasks), selected,
                                );
                            }
                        }
                    }
                }
            });
        if let Some(root) = toggle_chain {
            if !self.expanded_chains.remove(&root) {
                self.expanded_chains.insert(root);
            }
        }
    }

    fn chain_parent_row(
        &mut self,
        ui: &mut egui::Ui,
        latest: &Session,
        part_count: usize,
        _now: crate::humantime::Now,
        toggle_chain: &mut Option<String>,
        root_name: String,
        (total_s, total_bytes, tasks): (f64, u64, (usize, usize)),
        selected: bool,
    ) {
        let title = latest
            .meta
            .as_ref()
            .and_then(|m| m.title.clone())
            .unwrap_or_else(|| pretty_name(&latest.name));
        let card = egui::Frame::group(ui.style())
            .fill(if selected {
                crate::ui_theme::tint_over(theme::cur().accent, theme::cur().bg_card, 18)
            } else {
                theme::cur().bg_card
            })
            .stroke(if selected {
                egui::Stroke::new(1.0, theme::cur().accent)
            } else {
                ui.style().visuals.widgets.noninteractive.bg_stroke
            })
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            row_title(ui, &title, 110.0);
                            let expanded = self.expanded_chains.contains(&root_name);
                            let pill = crate::i18n::tr(self.lang, crate::i18n::T::PartsBadge)
                                .replace("{n}", &part_count.to_string());
                            let pill_resp = ui.add(
                                egui::Button::new(
                                    RichText::new(format!("  {pill}")).small().color(theme::cur().accent_text),
                                )
                                .fill(crate::ui_theme::tint_over(theme::cur().accent, theme::cur().bg_card, 20)),
                            );
                            let tri_c = egui::pos2(
                                pill_resp.rect.left() + pill_resp.rect.height() * 0.35,
                                pill_resp.rect.center().y,
                            );
                            let r = pill_resp.rect.height() * 0.16;
                            let pts = if expanded {
                                vec![
                                    egui::pos2(tri_c.x - r, tri_c.y - r * 0.5),
                                    egui::pos2(tri_c.x + r, tri_c.y - r * 0.5),
                                    egui::pos2(tri_c.x, tri_c.y + r),
                                ]
                            } else {
                                vec![
                                    egui::pos2(tri_c.x - r * 0.5, tri_c.y - r),
                                    egui::pos2(tri_c.x - r * 0.5, tri_c.y + r),
                                    egui::pos2(tri_c.x + r, tri_c.y),
                                ]
                            };
                            ui.painter().add(egui::Shape::convex_polygon(
                                pts,
                                theme::cur().accent_text,
                                egui::Stroke::NONE,
                            ));
                            if pill_resp.clicked() {
                                *toggle_chain = Some(root_name.clone());
                            }
                        });
                        ui.horizontal(|ui| {
                            if let Some(app) = latest.meta.as_ref().and_then(|m| m.meeting_app.as_ref()) {
                                ui.label(RichText::new(format!("{app} ·")).small().color(theme::cur().accent_text));
                            }
                            ui.label(
                                RichText::new(format!(
                                    "{} {}",
                                    crate::humantime::human_duration(total_s),
                                    fmt_bytes(total_bytes)
                                ))
                                .small()
                                .color(theme::cur().label_secondary),
                            );
                            tag_pills(ui, &latest.meta.as_ref().map(|m| m.tags.as_slice()).unwrap_or(&[]));
                        });
                    });
                    if tasks.1 > 0 {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("{}/{}", tasks.0, tasks.1))
                                    .small()
                                    .color(theme::cur().accent_text)
                                    .strong(),
                            );
                        });
                    }
                });
            });
        if pointer_in_visible(ui, card.response.rect)
            && click_on_top_layer(ui)
            && ui.input(|i| i.pointer.primary_clicked())
        {
            self.open_detail(latest.dir.clone());
        }
        ui.add_space(4.0);
    }

    fn session_row(&mut self, ui: &mut egui::Ui, session: &Session, now: crate::humantime::Now, part_no: Option<usize>, toggle_chain: &mut Option<String>, selected: bool) {
        let _ = toggle_chain;
        let (title, duration, complete) = match &session.meta {
            Some(m) => {
                let t = m.title.clone().unwrap_or_else(|| pretty_name(&session.name));
                (
                    crate::humantime::relative_title(self.lang, &t, now),
                    crate::humantime::human_duration(m.duration_s()),
                    true,
                )
            }
            None => (
                crate::humantime::relative_title(self.lang, &pretty_name(&session.name), now),
                "—".into(),
                false,
            ),
        };
        let card = egui::Frame::group(ui.style())
            .fill(if selected {
                crate::ui_theme::tint_over(theme::cur().accent, theme::cur().bg_card, 18)
            } else {
                theme::cur().bg_card
            })
            .stroke(if selected {
                egui::Stroke::new(1.0, theme::cur().accent)
            } else {
                ui.style().visuals.widgets.noninteractive.bg_stroke
            })
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            let display_title = match part_no {
                                Some(n) => format!("Part {n} · {title}"),
                                None => title.clone(),
                            };
                            let title_reserve = if session.tasks.1 > 0 { 64.0 } else { 24.0 };
                            row_title(ui, &display_title, title_reserve);
                            if !complete {
                                ui.label(RichText::new(crate::i18n::tr(self.lang, crate::i18n::T::Incomplete)).small().color(theme::cur().amber));
                            }
                        });
                        ui.horizontal(|ui| {
                            if let Some(m) = &session.meta {
                                if m.title.is_some() {
                                    ui.label(
                                        RichText::new(format!(
                                            "{} ·",
                                            crate::humantime::relative_title(self.lang, &m.started_at, now)
                                        ))
                                        .small()
                                        .color(theme::cur().label_secondary),
                                    );
                                }
                            }
                            if let Some(m) = &session.meta
                                && let Some(app) = &m.meeting_app
                            {
                                ui.label(
                                    RichText::new(format!("{app} ·"))
                                        .small()
                                        .color(theme::cur().accent_text),
                                );
                            }
                            ui.label(RichText::new(duration).small().color(theme::cur().label_secondary));
                            let track_details: String = session
                                .files
                                .iter()
                                .map(|(kind, size)| format!("{} {}", kind.label(), fmt_bytes(*size)))
                                .collect::<Vec<_>>()
                                .join(" · ");
                                ui.label(
                                RichText::new(fmt_bytes(session.total_bytes()))
                                    .small()
                                    .color(theme::cur().label_secondary),
                            )
                            .on_hover_text(track_details);
                            if let Some(m) = &session.meta {
                                tag_pills(ui, &m.tags);
                            }
                        });
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.horizontal(|ui| {
                        if session.tasks.1 > 0 {
                            let (done, total) = session.tasks;
                            let (fill, txt) = if done == total {
                                (theme::cur().green, egui::Color32::from_rgb(0x0B, 0x26, 0x14))
                            } else {
                                (theme::cur().accent, egui::Color32::WHITE)
                            };
                            egui::Frame::default()
                                .fill(fill)
                                .inner_margin(egui::Margin::symmetric(6, 4))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(format!("{done}/{total}"))
                                            .small()
                                            .color(txt)
                                            .strong(),
                                    );
                                });
                        }
                        if let Some(job) = self.jobs.get(&session.dir) {
                            let label = match &job.state {
                                JobState::Queued => crate::i18n::tr(self.lang, crate::i18n::T::Queued).to_string(),
                                JobState::Running { paused: true, .. } => crate::i18n::tr(self.lang, crate::i18n::T::JobPaused).into(),
                                JobState::Running { .. } => match job.fraction() {
                                    Some(f) => format!("{}%", (f * 100.0) as u32),
                                    None => crate::i18n::tr(self.lang, crate::i18n::T::Transcribing).into(),
                                },
                            };
                            ui.label(RichText::new(label).small().color(theme::cur().amber));
                        }
                        });
                    });
                });
            });
                let measured = card.response.rect.height() + ui.spacing().item_spacing.y;
                if (measured - self.row_stride).abs() > 1.0 && measured > 40.0 {
                    self.row_stride = measured;
                    ui.ctx().request_repaint();
                }
                let dir = session.dir.clone();
                let pointer_in_card = pointer_in_visible(ui, card.response.rect);
                if pointer_in_card {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                card.response.clone().on_hover_text(crate::i18n::tr(self.lang, crate::i18n::T::TipView));
                if pointer_in_card
                    && click_on_top_layer(ui)
                    && ui.input(|i| i.pointer.primary_clicked())
                {
                    self.open_detail(dir.clone());
                }
                let secondary = pointer_in_card
                    && click_on_top_layer(ui)
                    && ui.input(|i| i.pointer.secondary_clicked());
                container_context_menu(&card.response, secondary, |ui| {
            if session.meta.as_ref().and_then(|m| m.continues_from.as_ref()).is_some()
                && ui.button(crate::i18n::tr(self.lang, crate::i18n::T::UnlinkPart)).clicked()
            {
                let _ = crate::session::set_continues_from(&dir, None);
                self.sessions = scan_sessions(&self.root);
                ui.close();
            }
            if ui.button(crate::i18n::tr(self.lang, crate::i18n::T::OpenFolder)).clicked() {
                open_path(&dir);
                ui.close();
            }
            if ui.button(crate::i18n::tr(self.lang, crate::i18n::T::CopyFolderPath)).clicked() {
                ui.ctx().copy_text(dir.display().to_string());
                ui.close();
            }
        });
        ui.add_space(4.0);
    }
}

struct SetupUi {
    missing: Vec<crate::setup::Missing>,
    python_bin: Option<String>,
    winget: bool,
    running: bool,
    events: Option<std::sync::mpsc::Receiver<crate::setup::SetupEvent>>,
    log: Vec<String>,
    pct: Option<u32>,
    failed: Option<String>,
}

impl SetupUi {
    fn new(missing: Vec<crate::setup::Missing>, python_bin: Option<String>) -> Self {
        Self {
            missing,
            python_bin,
            winget: crate::setup::winget_available(),
            running: false,
            events: None,
            log: Vec::new(),
            pct: None,
            failed: None,
        }
    }
}

fn tiny_live_hint(settings: &crate::settings::Settings) -> Option<String> {
    let raw = settings.language_target.trim();
    if !raw.is_empty() && !raw.eq_ignore_ascii_case("auto") {
        return Some(raw.to_string());
    }
    Some(match crate::i18n::resolve(&settings.language) {
        crate::i18n::Lang::Fr => "fr".to_string(),
        crate::i18n::Lang::En => "en".to_string(),
    })
}

fn tiny_live_matches(live: &crate::tiny_asr::TinyAsrLive, want: Option<&str>) -> bool {
    match want {
        Some(code) => live
            .language
            .split(['-', '_'])
            .next()
            .is_some_and(|part| part.eq_ignore_ascii_case(code)),
        None => true,
    }
}

fn spawn_prewarm_asr(
    slot: Arc<std::sync::Mutex<Option<crate::asr::LiveAsrHandle>>>,
    engine: String,
    hint: Option<String>,
) {
    std::thread::spawn(move || {
        let handle = match engine.as_str() {
            "nemotron" if crate::asr::models_present() => crate::asr::load_live_handle()
                .ok()
                .map(crate::asr::LiveAsrHandle::Nemotron),
            "tinyasr" if crate::tiny_asr::models_present() => hint
                .as_deref()
                .and_then(|h| crate::tiny_asr::load_live(Some(h), 2).ok())
                .map(crate::asr::LiveAsrHandle::TinyAsr),
            _ => None,
        };
        if let Some(handle) = handle {
            match slot.lock() {
                Ok(mut g) => *g = Some(handle),
                Err(e) => *e.into_inner() = Some(handle),
            }
        }
    });
}

fn spawn_setup_probe() -> std::sync::mpsc::Receiver<(Option<String>, crate::setup::Probes)> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let py = crate::setup::find_python();
        let engine = crate::settings::Settings::load().asr_engine;
        let needs_whisper = engine == "whisper";
        let needs_tinyasr = engine == "tinyasr";
        let probes = crate::setup::probe_with(py.as_deref(), needs_whisper, needs_tinyasr);
        let _ = tx.send((py, probes));
    });
    rx
}

/// Context menu that opens on secondary clicks anywhere in the container,
/// even over child widgets, without adding any extra (click-stealing) widget.
/// Uniform session-row stride for ScrollArea::show_rows virtualization:
/// title line + spacing + meta line + card paddings + inter-card spacing.
fn row_stride() -> f32 {
    64.0
}

fn pointer_in_visible(ui: &egui::Ui, rect: egui::Rect) -> bool {
    ui.input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()))
        .map(|p| rect.intersect(ui.clip_rect()).contains(p))
        .unwrap_or(false)
}

fn tag_pills(ui: &mut egui::Ui, tags: &[String]) {
    if tags.is_empty() {
        return;
    }
    for tag in tags.iter().take(3) {
        egui::Frame::default()
            .fill(crate::ui_theme::tint_over(theme::cur().accent, theme::cur().bg_card, 18))
            .inner_margin(egui::Margin::symmetric(6, 2))
            .corner_radius(crate::ui_theme::CARD_RADIUS)
            .show(ui, |ui| {
                ui.label(RichText::new(format!("# {tag}")).small().color(theme::cur().accent_text));
            });
    }
    if tags.len() > 3 {
        ui.label(RichText::new(format!("+{}", tags.len() - 3)).small().color(theme::cur().label_secondary));
    }
}

fn parsed_task_position(summary: &str, idx: usize) -> Option<usize> {
    let mut pos = 0usize;
    for &li in &crate::session::task_line_indices(summary) {
        if li == idx {
            return Some(pos);
        }
        if li > idx {
            break;
        }
        let line = crate::session::line_at(summary, li).unwrap_or("").trim();
        let rest = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")).unwrap_or("");
        let item = rest.trim().trim_start_matches("[ ]").trim_start_matches("[x]").trim();
        if !item.is_empty() && !item.eq_ignore_ascii_case("none") {
            pos += 1;
        }
    }
    None
}

fn sync_tasks_after_edit(data: &mut DetailData, task_pos: Option<usize>, prev_tasks: &[crate::tasks::TaskItem]) {
    let Some(summary) = data.summary.clone() else { return };
    data.tasks = crate::tasks::sync(crate::tasks::parse_action_items(&summary), prev_tasks);
    if let Some(p) = task_pos {
        let done = prev_tasks.get(p).map(|t| t.done).unwrap_or(false);
        if let Some(t) = data.tasks.get_mut(p) {
            t.done = done;
        }
    }
    let _ = crate::tasks::save(&data.dir, &data.tasks);
}

fn commit_summary_line(data: &mut DetailData, idx: usize, new_line: &str) {
    let Some(old_summary) = data.summary.clone() else { return };
    let prev_tasks = data.tasks.clone();
    let task_pos = parsed_task_position(&old_summary, idx);
    let new_summary = crate::session::replace_summary_line(&old_summary, idx, new_line);
    data.summary = Some(new_summary.clone());
    std::fs::write(data.dir.join("summary.md"), &new_summary).ok();
    data.citations.remove(&idx);
    let _ = crate::citations::save(&data.dir, &data.citations);
    sync_tasks_after_edit(data, task_pos, &prev_tasks);
}

fn revert_summary_line(data: &mut DetailData, idx: usize) {
    let Some(gen_text) = data.gen_summary.clone() else { return };
    let Some(orig) = crate::session::line_at(&gen_text, idx).map(str::to_string) else { return };
    let prev_tasks = data.tasks.clone();
    let task_pos = data.summary.as_ref().and_then(|s| parsed_task_position(s, idx));
    let new_summary = crate::session::replace_summary_line(data.summary.as_deref().unwrap_or(""), idx, &orig);
    data.summary = Some(new_summary);
    std::fs::write(data.dir.join("summary.md"), data.summary.as_deref().unwrap_or("")).ok();
    match data.gen_citations.get(&idx) {
        Some(refs) => {
            data.citations.insert(idx, refs.clone());
        }
        None => {
            data.citations.remove(&idx);
        }
    }
    let _ = crate::citations::save(&data.dir, &data.citations);
    sync_tasks_after_edit(data, task_pos, &prev_tasks);
}

fn rebuild_transcript_md(data: &DetailData) {
    let mut turns = crate::transcript::merge_turns(&data.utterances, 2.0);
    crate::transcript::apply_turn_edits(&mut turns, &data.turn_edits);
    let title = format!(
        "Session {}",
        data.dir
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default()
    );
    std::fs::write(
        data.dir.join("transcript.md"),
        crate::transcript::render_markdown(&turns, &title),
    )
    .ok();
}

fn commit_block_editor(data: &mut DetailData, ed: &BlockEditor) {
    match ed.target {
        EditTarget::SummaryLine(idx) => {
            let new_line = ed.buffer.split('\n').next().unwrap_or("").trim_end().to_string();
            if crate::session::line_at(data.summary.as_deref().unwrap_or(""), idx) == Some(new_line.as_str()) {
                return;
            }
            commit_summary_line(data, idx, &new_line);
        }
        EditTarget::Turn(key) => {
            let new_text = ed.buffer.trim_end().to_string();
            let unchanged = data.turn_edits.get(&key).map(String::as_str) == Some(new_text.as_str());
            let matches_orig = data.orig_turn_texts.get(&key).map(String::as_str) == Some(new_text.as_str());
            if unchanged || (!data.turn_edits.contains_key(&key) && matches_orig) {
                return;
            }
            data.turn_edits.insert(key, new_text.clone());
            let _ = crate::session::update_meta(&data.dir, |m| {
                m.transcript_edits.insert(key, new_text);
            });
            rebuild_transcript_md(data);
        }
    }
}

fn revert_turn(data: &mut DetailData, key: u64) {
    if data.turn_edits.remove(&key).is_none() {
        return;
    }
    let _ = crate::session::update_meta(&data.dir, |m| {
        m.transcript_edits.remove(&key);
    });
    rebuild_transcript_md(data);
}

fn block_editor_id(target: EditTarget) -> egui::Id {
    match target {
        EditTarget::SummaryLine(idx) => egui::Id::new(("sum-ed", idx)),
        EditTarget::Turn(key) => egui::Id::new(("turn-ed", key)),
    }
}

fn caret_from_click(ui: &egui::Ui, job: egui::text::LayoutJob, rect: egui::Rect, pointer: egui::Pos2) -> usize {
    let galley = ui.painter().layout_job(job);
    galley.cursor_from_pos(pointer - rect.min).index.0
}

fn text_color_for(done: bool) -> egui::Color32 {
    if done {
        theme::cur().label_secondary
    } else {
        theme::cur().label
    }
}

const MD_STRONG: u8 = 1;
const MD_EM: u8 = 2;
const MD_CODE: u8 = 4;

fn md_can_open(text: &str, byte_pos: usize, dlen: usize) -> bool {
    text[byte_pos + dlen..].chars().next().is_some_and(|c| !c.is_whitespace())
}

fn md_can_close(text: &str, byte_pos: usize) -> bool {
    text[..byte_pos].chars().next_back().is_some_and(|c| !c.is_whitespace())
}

fn md_find<F>(text: &str, delim: &str, ok: F) -> Option<usize>
where
    F: Fn(&str, usize) -> bool,
{
    let mut from = 0;
    loop {
        match text[from..].find(delim) {
            Some(rel) => {
                let i = from + rel;
                if ok(text, i) {
                    return Some(i);
                }
                from = i + 1;
            }
            None => return None,
        }
    }
}

fn md_segments(text: &str) -> Vec<(String, u8)> {
    let mut out: Vec<(String, u8)> = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let open = [("**", MD_STRONG), ("*", MD_EM), ("`", MD_CODE)]
            .iter()
            .filter_map(|(d, f)| {
                if *d == "`" {
                    rest.find(d).map(|i| (i, *d, *f))
                } else {
                    md_find(rest, d, |t, i| md_can_open(t, i, d.len())).map(|i| (i, *d, *f))
                }
            })
            .min_by(|a, b| a.0.cmp(&b.0));
        let Some((pos, delim, flags)) = open else {
            out.push((rest.to_string(), 0));
            break;
        };
        let after = &rest[pos + delim.len()..];
        let close = if delim == "`" {
            after.find(delim)
        } else {
            md_find(after, delim, |t, i| md_can_close(t, i))
        };
        let Some(close_rel) = close else {
            out.push((rest[..pos + delim.len()].to_string(), 0));
            rest = &rest[pos + delim.len()..];
            continue;
        };
        if pos > 0 {
            out.push((rest[..pos].to_string(), 0));
        }
        out.push((after[..close_rel].to_string(), flags));
        rest = &after[close_rel + delim.len()..];
    }
    let mut merged: Vec<(String, u8)> = Vec::with_capacity(out.len());
    for (seg, flags) in out {
        if flags == 0 && merged.last().is_some_and(|(_, f)| *f == 0) {
            merged.last_mut().unwrap().0.push_str(&seg);
        } else {
            merged.push((seg, flags));
        }
    }
    merged
}

fn markdown_job(
    ui: &egui::Ui,
    text: &str,
    color: egui::Color32,
    heading_color: Option<egui::Color32>,
    emph_color: egui::Color32,
) -> egui::text::LayoutJob {
    let base_size = egui::TextStyle::Body.resolve(ui.style()).size;
    let mut job = egui::text::LayoutJob::default();
    let transparent = color == egui::Color32::TRANSPARENT;
    for (seg, flags) in md_segments(text) {
        let mut fmt = egui::TextFormat {
            font_id: egui::FontId::proportional(base_size),
            color,
            ..Default::default()
        };
        if let Some(hc) = heading_color {
            if !transparent {
                fmt.color = hc;
            }
        } else if !transparent && (flags & MD_STRONG != 0 || flags & MD_CODE != 0) {
            fmt.color = emph_color;
        }
        if flags & MD_EM != 0 {
            fmt.italics = true;
        }
        if flags & MD_CODE != 0 {
            fmt.font_id = egui::FontId::monospace(base_size);
        }
        job.append(&seg, 0.0, fmt);
    }
    job
}

fn revert_chip(ui: &mut egui::Ui, id: egui::Id, anchor: egui::Pos2, tooltip: &str) -> bool {
    let t = ui.ctx().animate_bool(id, true);
    if t <= 0.02 {
        return false;
    }
    let size = crate::ui_theme::ITEM_CHIP;
    let rect = egui::Rect::from_min_size(
        egui::pos2(anchor.x - size, anchor.y - size),
        egui::vec2(size, size),
    );
    let resp = ui
        .interact(rect, id, egui::Sense::click())
        .on_hover_text(tooltip)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if ui.is_rect_visible(rect) {
        let painter = ui.painter_at(rect);
        let mut bg = theme::cur().bg_card;
        bg[3] = (bg.a() as f32 * t * 0.9).round() as u8;
        painter.rect_filled(rect, egui::CornerRadius::same((size * 0.5) as u8), bg);
        let c = rect.center();
        let rad = size * 0.26;
        let col = if resp.hovered() {
            theme::cur().accent_text
        } else {
            theme::cur().label_secondary
        };
        let stroke = egui::Stroke::new((size * 0.07).max(1.3), col);
        let (a0, a1) = (crate::ui_theme::CHIP_ARC_START, crate::ui_theme::CHIP_ARC_END);
        let pts: Vec<egui::Pos2> = (0..=12)
            .map(|i| {
                let a = a0 + (a1 - a0) * i as f32 / 12.0;
                c + egui::vec2(a.cos(), a.sin()) * rad
            })
            .collect();
        painter.add(egui::Shape::line(pts, stroke));
        let tip_at = c + egui::vec2(a0.cos(), a0.sin()) * rad;
        let back = a0 + std::f32::consts::PI;
        let wing = size * 0.11;
        let p1 = tip_at + egui::vec2((back - 0.5).cos(), (back - 0.5).sin()) * wing;
        let p2 = tip_at + egui::vec2((back + 0.5).cos(), (back + 0.5).sin()) * wing;
        painter.add(egui::Shape::line(vec![tip_at, p1], stroke));
        painter.add(egui::Shape::line(vec![tip_at, p2], stroke));
    }
    resp.clicked()
}

fn bubble_frame(
    ui: &mut egui::Ui,
    frame_w: f32,
    fill: egui::Color32,
    stroke: egui::Stroke,
    add: impl FnOnce(&mut egui::Ui),
) -> egui::Rect {
    let resp = egui::Frame::default()
        .fill(fill)
        .stroke(stroke)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                ui.set_width((frame_w - 2.0 * BUBBLE_PAD).max(1.0));
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                add(ui);
            });
        });
    resp.response.rect
}

fn paint_notes_logo(painter: &egui::Painter, center: egui::Pos2, size: f32) {
    let tile = egui::Rect::from_center_size(center, egui::vec2(size, size));
    let radius = crate::ui_theme::LOGO_TILE_RADIUS;
    painter.rect_filled(tile, radius, theme::cur().bg_card);
    painter.rect_stroke(
        tile,
        radius,
        egui::Stroke::new(1.0, theme::cur().separator),
        egui::StrokeKind::Inside,
    );
    let uv = |u: f32, v: f32| tile.min + egui::vec2(u * size, v * size);
    let nib_col = theme::cur().label;
    let tip_col = theme::cur().logo_tip;
    let a = uv(0.72, 0.16);
    let b = uv(0.39, 0.4825);
    let tip = uv(0.28, 0.59);
    let dir = (tip - b).normalized();
    let perp = egui::vec2(-dir.y, dir.x);
    let half_w = size * (4.5 / 64.0);
    let shaft_w = size * (9.0 / 64.0);
    painter.line_segment([a, b], egui::Stroke::new(shaft_w, nib_col));
    painter.circle_filled(a, shaft_w * 0.5, nib_col);
    painter.add(egui::Shape::convex_polygon(
        vec![b + perp * half_w, tip, b - perp * half_w],
        tip_col,
        egui::Stroke::NONE,
    ));
    painter.line_segment(
        [uv(14.0 / 64.0, 52.0 / 64.0), uv(50.0 / 64.0, 52.0 / 64.0)],
        egui::Stroke::new(size * (4.0 / 64.0), tip_col),
    );
}

fn paint_speaker_icon(ui: &egui::Ui, r: egui::Rect, muted: bool, color: egui::Color32) {
    let w = r.width();
    let h = r.height();
    let c = r.center();
    let stroke = egui::Stroke::new((w * 0.09).max(1.0), color);
    let body = egui::Rect::from_min_max(
        egui::pos2(r.left(), c.y - h * 0.18),
        egui::pos2(r.left() + w * 0.26, c.y + h * 0.18),
    );
    ui.painter().rect_filled(body, 1.0, color);
    let cone = vec![
        egui::pos2(r.left() + w * 0.22, c.y - h * 0.18),
        egui::pos2(r.left() + w * 0.52, c.y - h * 0.42),
        egui::pos2(r.left() + w * 0.52, c.y + h * 0.42),
        egui::pos2(r.left() + w * 0.22, c.y + h * 0.18),
    ];
    ui.painter().add(egui::Shape::convex_polygon(cone, color, egui::Stroke::NONE));
    if muted {
        let x0 = egui::pos2(r.left() + w * 0.64, c.y - h * 0.2);
        let x1 = egui::pos2(r.left() + w * 0.94, c.y + h * 0.2);
        let x2 = egui::pos2(r.left() + w * 0.94, c.y - h * 0.2);
        let x3 = egui::pos2(r.left() + w * 0.64, c.y + h * 0.2);
        ui.painter().line_segment([x0, x1], stroke);
        ui.painter().line_segment([x2, x3], stroke);
    } else {
        let origin = egui::pos2(r.left() + w * 0.52, c.y);
        for rad in [0.24, 0.42] {
            let steps = 8;
            let pts: Vec<egui::Pos2> = (0..=steps)
                .map(|i| {
                    let a = (-0.6 + 1.2 * i as f32 / steps as f32) * std::f32::consts::FRAC_PI_2;
                    egui::pos2(origin.x + a.cos() * w * rad, origin.y + a.sin() * w * rad)
                })
                .collect();
            ui.painter().add(egui::Shape::line(pts, stroke));
        }
    }
}

fn click_on_top_layer(ui: &egui::Ui) -> bool {
    ui.input(|i| i.pointer.interact_pos())
        .map(|pos| {
            ui.ctx()
                .memory(|m| m.areas().layer_id_at(pos, &Default::default()))
                .is_none_or(|layer| layer.order == egui::Order::Background)
        })
        .unwrap_or(false)
}

/// Context menu for a container, gated by a clip-aware secondary click so
/// scrolled-out rows never steal clicks from widgets above the scroll area.
fn container_context_menu(response: &egui::Response, open_trigger: bool, add: impl FnOnce(&mut egui::Ui)) {
    egui::Popup::context_menu(response)
        .open_memory(if open_trigger {
            Some(egui::SetOpenCommand::Bool(true))
        } else if response.clicked() {
            Some(egui::SetOpenCommand::Bool(false))
        } else {
            None
        })
        .show(|ui| {
            menu_spacing(ui);
            add(ui);
        });
}

fn setup_msg_text(lang: crate::i18n::Lang, msg: &crate::setup::SetupMsg) -> String {
    use crate::i18n::T;
    use crate::setup::SetupMsg as M;
    match msg {
        M::PipInstall => crate::i18n::tr(lang, T::SetupMsgPip).to_string(),
        M::EnsurePip => crate::i18n::tr(lang, T::SetupMsgEnsurePip).to_string(),
        M::WhisperModel => crate::i18n::tr(lang, T::SetupMsgWhisper).to_string(),
        M::SegModel => crate::i18n::tr(lang, T::SetupMsgSeg).to_string(),
        M::EmbModel => crate::i18n::tr(lang, T::SetupMsgEmb).to_string(),
        M::OrtRuntime => crate::i18n::tr(lang, T::SetupMsgOrt).to_string(),
        M::NativeAsrModel { name } => {
            format!("{} ({name})", crate::i18n::tr(lang, T::SetupMsgNativeAsr))
        }
        M::TinyAsrModel { name } => {
            format!("{} ({name})", crate::i18n::tr(lang, T::SetupMsgTinyAsr))
        }
        M::SortformerModel => crate::i18n::tr(lang, T::SetupMsgSortformer).to_string(),
        M::WingetInstall => crate::i18n::tr(lang, T::SetupMsgWinget).to_string(),
        M::Retry { name, attempt } => {
            format!("{} ({name}, {attempt})", crate::i18n::tr(lang, T::SetupMsgRetry))
        }
        M::Cached { name } => format!("{name}: {}", crate::i18n::tr(lang, T::SetupMsgCached)),
        M::Repin => crate::i18n::tr(lang, T::SetupMsgRepin).to_string(),
    }
}

/// Full-width collapsible section header: painter-drawn triangle (no font
/// glyph) + label, whole row clickable, state persisted.
fn refresh_button(ui: &mut egui::Ui, width: f32, tip: String) -> bool {
    let resp = capped_button(ui, true, egui::Button::new(""), width).on_hover_text(tip);
    let col = if resp.hovered() || resp.is_pointer_button_down_on() {
        theme::cur().label
    } else {
        theme::cur().label_secondary
    };
    if ui.is_rect_visible(resp.rect) {
        let h = resp.rect.height();
        let c = resp.rect.center();
        let r = h * 0.28;
        let stroke = egui::Stroke::new((h * 0.07).max(1.4), col);
        let arc = |a0: f32, a1: f32| -> Vec<egui::Pos2> {
            (0..=14)
                .map(|i| {
                    let a = a0 + (a1 - a0) * i as f32 / 14.0;
                    c + egui::vec2(a.cos(), a.sin()) * r
                })
                .collect()
        };
        let arrow = |tip_at: egui::Pos2, angle: f32| {
            let back = angle + std::f32::consts::PI;
            let wing = h * 0.10;
            let p1 = tip_at + egui::vec2((back - 0.55).cos(), (back - 0.55).sin()) * wing;
            let p2 = tip_at + egui::vec2((back + 0.55).cos(), (back + 0.55).sin()) * wing;
            ui.painter().add(egui::Shape::line(vec![p1, tip_at, p2], stroke));
        };
        let (ts, te) = (crate::ui_theme::REFRESH_ARC_TOP_START, crate::ui_theme::REFRESH_ARC_TOP_END);
        let (bs, be) = (crate::ui_theme::REFRESH_ARC_BOT_START, crate::ui_theme::REFRESH_ARC_BOT_END);
        ui.painter().add(egui::Shape::line(arc(ts, te), stroke));
        arrow(c + egui::vec2(te.cos(), te.sin()) * r, te + std::f32::consts::FRAC_PI_2);
        ui.painter().add(egui::Shape::line(arc(bs, be), stroke));
        arrow(c + egui::vec2(be.cos(), be.sin()) * r, be + std::f32::consts::FRAC_PI_2);
    }
    resp.clicked()
}

fn collapse_header(ui: &mut egui::Ui, id: &str, label: &str, tip: &str, trailing: impl FnOnce(&mut egui::Ui)) -> bool {
    let eid = egui::Id::new(id);
    let mut open = ui.ctx().data_mut(|d| d.get_persisted::<bool>(eid)).unwrap_or(false);
    let inner = ui.horizontal(|ui| {
        ui.set_min_height(ui.spacing().interact_size.y);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(crate::ui_theme::COLLAPSE_TRIANGLE_W, ui.spacing().interact_size.y), egui::Sense::hover());
        let c = rect.center();
        let r = 4.5;
        let points = if open {
            vec![
                egui::pos2(c.x - r, c.y - r / 2.0),
                egui::pos2(c.x + r, c.y - r / 2.0),
                egui::pos2(c.x, c.y + r / 2.0),
            ]
        } else {
            vec![
                egui::pos2(c.x - r / 2.0, c.y - r),
                egui::pos2(c.x - r / 2.0, c.y + r),
                egui::pos2(c.x + r / 2.0, c.y),
            ]
        };
        ui.painter().add(egui::Shape::convex_polygon(points, theme::cur().label_secondary, egui::Stroke::NONE));
        input_scoped(ui, |ui| ui.add(egui::Label::new(RichText::new(label).color(theme::cur().label).strong()).selectable(false)));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| trailing(ui));
    });
    let hovered = pointer_in_visible(ui, inner.response.rect);
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    inner.response.clone().on_hover_text(tip);
    if hovered && click_on_top_layer(ui) && ui.input(|i| i.pointer.primary_clicked()) {
        open = !open;
        ui.ctx().data_mut(|d| d.insert_persisted(eid, open));
    }
    open
}

fn menu_spacing(_ui: &mut egui::Ui) {}

fn settings_header(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).text_style(egui::TextStyle::Heading).color(theme::cur().label).strong());
}

fn field_label(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).small().color(theme::cur().label_secondary));
}

fn install_status_now() -> crate::install::Status {
    match crate::install::layout_from_env() {
        Some(l) => {
            let d = crate::install::detect(&l);
            crate::install::status(&l, &d)
        }
        None => crate::install::Status::NotInstalled,
    }
}

impl WettekApp {
    fn tick(&mut self, ctx: &egui::Context) {
        if self.hide_frames_remaining > 0 {
            self.hide_frames_remaining -= 1;
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            ctx.request_repaint();
        }
        crate::native_ui::poll(ctx);
        self.pump_tune(ctx);
        self.recording_active
            .store(self.recorder.state() != State::Idle, Ordering::Relaxed);
        self.handle_events();
        if let Some(rx) = &self.combined_sum_rx {
            if let Ok((dir, res)) = rx.try_recv() {
                self.combined_sum_rx = None;
                if let View::Detail(d) = &mut self.view {
                    if d.dir == dir {
                        match res {
                            Ok(_) => {
                                d.combined_summary = std::fs::read_to_string(d.parts.last().map(|p| p.dir.join("summary.combined.md")).unwrap_or_default()).ok();
                                d.combined_citations = d.parts.last().map(|p| crate::citations::load_named(&p.dir, "citations.combined.json")).unwrap_or_default();
                            }
                            Err(e) => self.set_banner(e, false),
                        }
                    }
                }
            }
        }
        if let Some(p) = &mut self.player {
            p.poll_ready();
            if p.is_playing() {
                ctx.request_repaint_after(std::time::Duration::from_millis(60));
            }
        }
        self.handle_tray(ctx);
        if ctx.input(|i| i.viewport().close_requested()) && !self.really_quit {
            if self.settings.launch_at_startup && self.tray.is_some() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            } else {
                self.tray.take();
                self.really_quit = true;
            }
        }
        self.update_silence_watchdog(ctx);
    }
}

impl eframe::App for WettekApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.tick(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.tick(&ctx);

        if self.quit_after_install {
            self.really_quit = true;
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if !self.window_clamped {
            self.window_clamped = true;
            let rect = ui.input(|i| i.viewport().outer_rect);
            if let (Some(r), Some((l, t, wa_r, wa_b))) = (rect, crate::work_area_logical()) {
                let off_screen = r.min.x > wa_r - 40.0
                    || r.max.x < l + 40.0
                    || r.min.y > wa_b - 40.0
                    || r.min.y < t - 40.0;
                if off_screen {
                    if let Some(p) = crate::centered_position(r.width(), r.height()) {
                        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(
                            egui::pos2(p[0], p[1]),
                        ));
                    }
                }
            }
        }

        let cmd = ui.input(|i| i.modifiers.command);
        let typing = ui.ctx().egui_wants_keyboard_input() || self.show_settings;
        if cmd && !typing && ui.input(|i| i.key_pressed(egui::Key::R)) {
            match self.recorder.state() {
                State::Idle => self.start_recording(),
                State::Recording { .. } => self.recorder.stop(),
                State::Stopping => {}
            }
        }
        if cmd && !self.show_settings && matches!(self.view, View::List) && ui.input(|i| i.key_pressed(egui::Key::F)) {
            ui.ctx().memory_mut(|m| m.request_focus(egui::Id::new("search-field")));
        }

        self.top_infobar(ui);
        self.setup_dialog(ui);
        self.delete_dialog(ui);
        self.profile_editor_modal(ui);

        if two_pane_widths(ui.available_width()).is_none()
            && let View::Detail(mut data) = std::mem::replace(&mut self.view, View::List)
        {

            let t = if crate::motion::animations_enabled() {
                let a = ctx.animate_bool_with_time(egui::Id::new("detail-open"), true, 0.22);
                crate::motion::ease_out_cubic(a)
            } else {
                1.0
            };
            let back = egui::CentralPanel::default()
                .show(ui, |ui| {

                    let offset = (1.0 - t) * 28.0;
                    let rect = ui.available_rect_before_wrap().translate(egui::vec2(offset, 0.0));
                    ui.scope_builder(
                        egui::UiBuilder::new().max_rect(rect).layout(*ui.layout()),
                        |ui| {
                            ui.multiply_opacity(t);
                            self.detail_view(ui, &mut data, true)
                        },
                    )
                    .inner
                })
                .inner;
            if !back {
                self.view = View::Detail(data);
            }

            if !self.sum_status.is_empty() {
                ctx.request_repaint_after(Duration::from_millis(300));
            }
            return;
        }

        ctx.animate_bool_with_time(egui::Id::new("detail-open"), false, 0.0);

        egui::CentralPanel::default().show(ui, |ui| {
            self.app_header(ui);
            ui.add_space(8.0);
            if let Some((left_w, _)) = two_pane_widths(ui.available_width()) {
                let top = ui.cursor().min.y;
                let bottom = ui.ctx().content_rect().bottom();
                let full_h = (bottom - top).max(0.0);
                ui.horizontal_top(|ui| {
                    ui.push_id("library-pane", |ui| {
                        ui.allocate_ui_with_layout(egui::vec2(left_w, full_h), Layout::top_down(Align::Min), |ui| {
                            ui.set_width(left_w);
                            self.record_card(ui);
                            ui.add_space(12.0);
                            self.tasks_card(ui);
                            self.session_list(ui);
                        });
                    });
                    let gap = 12.0;
                    let sep_x = ui.cursor().min.x + gap * 0.5;
                    ui.painter().vline(
                        sep_x,
                        egui::Rangef::new(top, bottom),
                        egui::Stroke::new(1.0, theme::cur().separator),
                    );
                    ui.add_space(gap);
                    let right_w = ui.available_width().max(0.0);
                    ui.push_id("detail-pane", |ui| {
                    ui.allocate_ui_with_layout(egui::vec2(right_w, full_h), Layout::top_down(Align::Min), |ui| {
                        ui.set_width(right_w);
                        match std::mem::replace(&mut self.view, View::List) {
                            View::Detail(mut data) => {
                                if self.detail_fade_dir.as_ref() != Some(&data.dir) {
                                    self.detail_fade_dir = Some(data.dir.clone());
                                    ui.ctx().animate_bool_with_time(egui::Id::new("detail-pane-fade"), false, 0.0);
                                }
                                let t = if crate::motion::animations_enabled() {
                                    let a = ui.ctx().animate_bool_with_time(egui::Id::new("detail-pane-fade"), true, 0.18);
                                    crate::motion::ease_out_cubic(a)
                                } else {
                                    1.0
                                };
                                ui.multiply_opacity(t);
                                let back = self.detail_view(ui, &mut data, false);
                                if !back {
                                    self.view = View::Detail(data);
                                }
                            }
                            View::List => {
                                self.detail_fade_dir = None;
                                ui.ctx().animate_bool_with_time(egui::Id::new("detail-pane-fade"), false, 0.0);
                                self.detail_placeholder(ui);
                            }
                        }
                    });
                    });
                });
            } else {
                self.record_card(ui);
                ui.add_space(12.0);
                self.tasks_card(ui);
                self.session_list(ui);
            }
        });

        match self.recorder.state() {
            State::Recording { .. } | State::Stopping => {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
            State::Idle => {
                if self.mics.is_empty() && self.systems.is_empty() {
                    ctx.request_repaint_after(Duration::from_millis(300));
                }
                if !self.jobs.is_empty() || !self.sum_status.is_empty() {
                    ctx.request_repaint_after(Duration::from_millis(200));
                }
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {

        self.recorder.shutdown();
    }
}

fn middle_truncate(s: &str, max_chars: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max_chars {
        return s.to_string();
    }
    if max_chars < 5 {
        return chars.into_iter().take(max_chars).collect();
    }
    let keep = max_chars - 1;
    let head = ((keep as f32) * 0.618).round() as usize;
    let tail = keep.saturating_sub(head);
    let prefix: String = chars[..head].iter().collect();
    let suffix: String = chars[chars.len() - tail..].iter().collect();
    format!("{prefix}…{suffix}")
}

fn two_pane_widths(total_w: f32) -> Option<(f32, f32)> {
    if total_w < crate::ui_theme::WIDE_BREAKPOINT {
        return None;
    }
    let left = (total_w * 0.382).clamp(crate::ui_theme::PANE_LEFT_MIN, crate::ui_theme::PANE_LEFT_MAX);
    let right = (total_w - left - 12.0).max(0.0);
    Some((left, right))
}

fn capped_width(available: f32, max_w: f32) -> f32 {
    available.min(max_w).max(0.0)
}

fn text_width_px(ui: &egui::Ui, text: &str, font_id: &egui::FontId) -> f32 {
    ui.fonts_mut(|f| f.layout_no_wrap(text.to_owned(), font_id.clone(), egui::Color32::BLACK).size().x)
}

fn middle_elide_px(ui: &egui::Ui, text: &str, font_id: &egui::FontId, max_px: f32) -> String {
    if max_px <= 0.0 || text_width_px(ui, text, font_id) <= max_px {
        return text.to_owned();
    }
    let n = text.chars().count();
    let (mut lo, mut hi) = (1usize, n);
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        if text_width_px(ui, &middle_truncate(text, mid), font_id) <= max_px {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    middle_truncate(text, lo)
}

fn row_title(ui: &mut egui::Ui, text: &str, reserve_px: f32) {
    let font_id = egui::TextStyle::Heading.resolve(ui.style());
    let max_px = (ui.available_width() - reserve_px).max(80.0);
    let shown = middle_elide_px(ui, text, &font_id, max_px);
    ui.label(RichText::new(shown).text_style(egui::TextStyle::Heading).color(theme::cur().label).strong())
        .on_hover_text(text);
}

fn capped_button(
    ui: &mut egui::Ui,
    enabled: bool,
    button: egui::Button<'_>,
    max_w: f32,
) -> egui::Response {
    let h = ui.spacing().interact_size.y;
    let w = capped_width(ui.available_width(), max_w).max(1.0);
    ui.allocate_ui_with_layout(egui::vec2(w, h), Layout::left_to_right(Align::Center), |ui| {
        ui.set_max_width(w);
        ui.add_enabled(
            enabled,
            button
                .wrap_mode(egui::TextWrapMode::Truncate)
                .min_size(egui::vec2(w, h)),
        )
    })
    .inner
}

fn device_picker(
    ui: &mut egui::Ui,
    label: &str,
    devices: &[DeviceInfo],
    selected: &mut Option<String>,
    lang: crate::i18n::Lang,
) {
    let current = selected
        .as_ref()
        .and_then(|id| devices.iter().find(|d| &d.id == id))
        .map(|d| d.name.clone())
        .unwrap_or_else(|| {
            devices
                .iter()
                .find(|d| d.is_default)
                .map(|d| format!("{} {}", d.name, crate::i18n::tr(lang, crate::i18n::T::DefaultSuffix)))
                .unwrap_or_else(|| crate::i18n::tr(lang, crate::i18n::T::SystemDefault).into())
        });
    ui.label(RichText::new(label).color(theme::cur().label_secondary));
    let w = capped_width((ui.available_width() - 4.0).max(120.0), crate::ui_theme::RECORD_PANEL_MAX_WIDTH);
    let font_id = egui::TextStyle::Body.resolve(ui.style());
    let shown = middle_elide_px(ui, &current, &font_id, (w - 40.0).max(80.0));
    input_scoped(ui, |ui| {
        ComboBox::from_id_salt(label)
            .selected_text(shown)
            .width(w)
            .show_ui(ui, |ui| {
                ui.selectable_value(selected, None, "System default");
                for d in devices {
                    ui.selectable_value(selected, Some(d.id.clone()), middle_truncate(&d.name, 72));
                }
            })
            .response
            .on_hover_text(&current);
    });
    ui.end_row();
}

fn track_row(
    ui: &mut egui::Ui,
    kind: TrackKind,
    live: Option<(String, f32)>,
    bytes: u64,
    error: Option<String>,
    lang: crate::i18n::Lang,
) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(kind.label()).monospace().color(theme::cur().label_secondary));
        match (live, error) {
            (_, Some(err)) => {
                ui.label(RichText::new(format!("× {err}")).small().color(theme::cur().red));
            }
            (Some((dev, level)), None) => {
                let bar = egui::ProgressBar::new(level.min(1.0))
                    .desired_width(140.0)
                    .desired_height(8.0)
                    .fill(if level > 0.9 { theme::cur().red } else { theme::cur().green });
                ui.add(bar);

                let dev: String = if dev.chars().count() > 26 {
                    format!("{}…", dev.chars().take(25).collect::<String>())
                } else {
                    dev
                };
                ui.label(RichText::new(dev).small().color(theme::cur().label_secondary));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if bytes > 0 {
                        ui.label(RichText::new(fmt_bytes(bytes)).small().color(theme::cur().label_secondary));
                    }
                });
            }
            (None, None) => {
                ui.label(RichText::new(crate::i18n::tr(lang, crate::i18n::T::Starting)).small().color(theme::cur().label_secondary));
            }
        }
    });
}

/// Intentionally minimal markdown: headings + bullets, `**` stripped
/// (egui has no bold face in LayoutJob; full markdown is out of scope).


/// Render text with search terms highlighted in the accent color.
fn highlighted_text(ui: &mut egui::Ui, text: &str, terms: &[String], base_color: egui::Color32, hit_color: egui::Color32) {
    use eframe::egui::text::LayoutJob;
    if terms.is_empty() {
        ui.label(RichText::new(text).color(base_color));
        return;
    }
    let lower = text.to_lowercase();
    let mut job = LayoutJob::default();
    let mut i = 0usize;
    let bytes = lower.as_bytes();
    while i < text.len() {

        let hit = terms
            .iter()
            .filter_map(|t| {
                let tb = t.as_bytes();
                (bytes.len() - i >= tb.len() && &bytes[i..i + tb.len()] == tb).then_some(tb.len())
            })
            .max();
        let (chunk, color) = match hit {
            Some(n) => (&text[i..i + n], hit_color),
            None => {

                let mut j = i + 1;
                while j < text.len() {
                    let starts = terms.iter().any(|t| {
                        let tb = t.as_bytes();
                        bytes.len() - j >= tb.len() && &bytes[j..j + tb.len()] == tb
                    });
                    if starts {
                        break;
                    }
                    j += 1;
                }
                (&text[i..j], base_color)
            }
        };
        job.append(
            chunk,
            0.0,
            eframe::egui::TextFormat {
                
                color,
                ..Default::default()
            },
        );
        i += chunk.len();
    }
    ui.label(job);
}

/// Plain-text export of a detail view (for "copy transcript").
fn format_transcript(data: &DetailData) -> String {
    let mut out = String::new();
    if let Some(s) = &data.summary {
        out.push_str(s);
        out.push_str("\n\n---\n\n");
    }
    for u in &data.utterances {
        out.push_str(&format!("[{}] {}: {}\n", fmt_duration(u.start), u.speaker, u.text));
    }
    out
}

fn pretty_name(name: &str) -> String {

    let s = name.replacen('_', " ", 1);
    match s.split_once(' ') {
        Some((date, time)) => format!("{date} {}", time.replace('-', ":")),
        None => s,
    }
}

fn open_path(path: &std::path::Path) {

    #[cfg(target_os = "windows")]
    let _ = Command::new("explorer").arg(path).spawn();
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg(path).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = Command::new("xdg-open").arg(path).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_bubbles_stay_inside_scrolling_viewport() {
        use super::*;
        eframe::egui::__run_test_ui(|ui| {
            ui.set_width(900.0);
            ui.set_height(300.0);
            ScrollArea::vertical()
                .id_salt("test-transcript")
                .auto_shrink([false, false])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
                .show(ui, |ui| {
                    let full_r = ui.clip_rect().right();
                    let clip_r = full_r - 200.0;
                    ui.set_clip_rect(egui::Rect::from_min_max(
                        ui.clip_rect().min,
                        egui::pos2(clip_r, ui.clip_rect().max.y),
                    ));
                    for i in 0..30 {
                        let view_right = ui.clip_rect().right();
                        let row_left = ui.cursor().min.x;
                        let row_w = (view_right - row_left).max(100.0);
                        let bubble_w = (row_w * 0.618).max(200.0).min(row_w);
                        let col_left = view_right - bubble_w;
                        let y0 = ui.cursor().min.y;
                        let bottom = ui.ctx().content_rect().bottom() + 2000.0;
                        let long = format!("row {i}: we start you by doing a few service but uh we focused later on providing uh software pure software vendor company");
                        let font_id = egui::TextStyle::Body.resolve(ui.style());
                        let content_max = (bubble_w - 2.0 * BUBBLE_PAD).max(80.0);
                        let text_w = text_width_px(ui, &long, &font_id).min(content_max);
                        let frame_w = (text_w + 2.0 * BUBBLE_PAD).min(bubble_w);
                        let frame_left = col_left + bubble_w - frame_w;
                        let r = ui.scope_builder(
                            egui::UiBuilder::new().max_rect(egui::Rect::from_min_max(
                                egui::pos2(col_left, y0),
                                egui::pos2(col_left + bubble_w, bottom),
                            )),
                            |ui| {
                                ui.set_width(bubble_w);
                                ui.scope_builder(
                                    egui::UiBuilder::new().max_rect(egui::Rect::from_min_max(
                                        egui::pos2(frame_left, ui.cursor().min.y),
                                        egui::pos2(frame_left + frame_w, bottom),
                                    )),
                                    |ui| bubble_frame(ui, frame_w, egui::Color32::BLUE, egui::Stroke::NONE, |ui| {
                                        ui.label(&long);
                                    }),
                                )
                                .inner
                            },
                        ).inner;
                        ui.add_space(r.height() + 6.0);
                        assert!(r.max.x <= clip_r + 0.5, "row {i}: bubble max.x {} > clip_r {clip_r}", r.max.x);
                    }
                });
        });
    }

    #[test]
    fn md_segments_parses_inline_markdown() {
        assert_eq!(
            md_segments("pause the *exchanges* and **boldly** go `now`"),
            vec![
                ("pause the ".to_string(), 0u8),
                ("exchanges".to_string(), MD_EM),
                (" and ".to_string(), 0),
                ("boldly".to_string(), MD_STRONG),
                (" go ".to_string(), 0),
                ("now".to_string(), MD_CODE),
            ]
        );
    }

    #[test]
    fn md_segments_keeps_unmatched_delimiters_literal() {
        assert_eq!(
            md_segments("2 * 3 = 6 and *broken"),
            vec![("2 * 3 = 6 and *broken".to_string(), 0u8)]
        );
        assert_eq!(
            md_segments("a *b* c `d`"),
            vec![
                ("a ".to_string(), 0u8),
                ("b".to_string(), MD_EM),
                (" c ".to_string(), 0),
                ("d".to_string(), MD_CODE),
            ]
        );
    }

    #[test]
    fn bubble_frame_wraps_long_text_to_any_width() {
        use super::*;
        eframe::egui::__run_test_ui(|ui| {
            ui.set_width(600.0);
            ui.set_height(500.0);
            let long = "can switch to ipv if you have any request just to inform you that I came back from holiday this morning";
            let r1 = bubble_frame(ui, 370.0, egui::Color32::LIGHT_GRAY, egui::Stroke::NONE, |ui| {
                ui.label(long);
            });
            assert!(r1.width() <= 370.5, "bubble wider than 370: {:?}", r1);
            assert!(r1.height() > 30.0, "long text did not wrap: {:?}", r1);
            ui.horizontal(|ui| {
                ui.add_space(230.0);
                let r2 = bubble_frame(ui, 370.0, egui::Color32::LIGHT_GRAY, egui::Stroke::NONE, |ui| {
                    ui.label(long);
                });
                assert!(r2.width() <= 370.5, "in horizontal: wider than 370: {:?}", r2);
                assert!(r2.height() > 30.0, "in horizontal: did not wrap: {:?}", r2);
            });
        });
    }


    #[test]
    fn middle_truncate_keeps_head_and_tail() {
        let s = "USB Audio Headset (External DAC) (Default)";
        let out = super::middle_truncate(s, 24);
        assert_eq!(out.chars().count(), 24);
        assert_eq!(out, "USB Audio Head…(Default)");
        assert_eq!(
            super::middle_truncate(s, 40),
            "USB Audio Headset (Exter… DAC) (Default)"
        );
        assert!(out.contains('…'));
        assert_eq!(super::middle_truncate("short", 24), "short");
    }

    #[test]
    fn two_pane_widths_follows_phi_clamp_and_breakpoint() {
        assert_eq!(super::two_pane_widths(633.6), None);
        assert_eq!(super::two_pane_widths(1023.9), None);
        let (l, r) = super::two_pane_widths(1920.0).expect("wide");
        assert_eq!(l, 440.0);
        assert!(r > l * 2.5);
        let (l2, _) = super::two_pane_widths(1024.0).expect("wide");
        assert!((l2 - 1024.0 * 0.382).abs() < 0.01);
    }

    #[test]
    fn capped_width_limits_wide_panes_and_never_overflows() {
        assert_eq!(super::capped_width(1800.0, 640.0), 640.0);
        assert_eq!(super::capped_width(420.0, 640.0), 420.0);
        assert_eq!(super::capped_width(120.0, 280.0), 120.0);
    }

    #[test]
    fn pretty_name_formats_timestamp() {
        assert_eq!(super::pretty_name("2026-12-04_14-32-10"), "2026-12-04 14:32:10");
    }
}
