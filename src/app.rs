//! Minimalist egui front-end.
//!
//! Responsiveness rules followed here:
//! - the UI thread never touches WASAPI, the encoder or the disk (beyond the
//!   initial session scan); everything arrives via `Recorder::poll()`;
//! - while idle, egui sleeps (no repaints); while recording we repaint at
//!   20 Hz for the clock and level meters;
//! - stop is asynchronous: the UI switches to "Finalizing…" instantly and the
//!   `Stopped` event flips it back, so the window never freezes.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use eframe::egui::{self, Align, Color32, ComboBox, Layout, RichText, ScrollArea, Vec2};

use crate::audio::DeviceInfo;
use crate::recorder::{Event, Recorder, State};
use crate::session::{Session, SessionMeta, TrackKind, fmt_bytes, fmt_duration, scan_sessions};
use crate::transcribe::TranscribeProgress;
use crate::transcript::Utterance;
use crate::ui_theme::{self as theme, AMBER, BG_CARD, GREEN, RED};
use crate::ui_theme::LABEL_SECONDARY as FG_DIM;

const MAX_PARALLEL: usize = 2;

struct Job {
    cancel: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    state: JobState,
}

enum JobState {
    Queued,
    Running { base_s: f64, cur_s: f64, total_s: f64, paused: bool },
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

struct DetailData {
    dir: PathBuf,
    title: String,
    subtitle: String,
    summary: Option<String>,
    utterances: Vec<Utterance>,
}

pub struct WettekApp {
    recorder: Recorder,
    root: PathBuf,

    mics: Vec<DeviceInfo>,
    systems: Vec<DeviceInfo>,
    sel_mic: Option<String>,   // None = system default
    sel_sys: Option<String>,

    levels: HashMap<TrackKind, f32>,
    levels_smooth: HashMap<TrackKind, f32>,
    progress: HashMap<TrackKind, (f64, u64)>,
    active_devices: HashMap<TrackKind, String>,
    track_errors: HashMap<TrackKind, String>,

    sessions: Vec<Session>,
    banner: Option<String>,

    jobs: HashMap<PathBuf, Job>,
    job_queue: Vec<PathBuf>,
    job_progress_rx: std::sync::mpsc::Receiver<(PathBuf, TranscribeProgress)>,
    job_progress_tx: std::sync::mpsc::Sender<(PathBuf, TranscribeProgress)>,
    transcribe_done_rx:
        std::sync::mpsc::Receiver<(PathBuf, Result<std::path::PathBuf, String>)>,
    transcribe_done_tx:
        std::sync::mpsc::Sender<(PathBuf, Result<std::path::PathBuf, String>)>,

    view: View,
    /// Last time something was copied to the clipboard (drives "copied" hint).
    copied_at: Option<std::time::Instant>,

    settings: crate::settings::Settings,
    show_settings: bool,

    // Search + filters (library level)
    query: String,
    filters: crate::search::Filters,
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

    import_running: bool,
    import_done_rx: std::sync::mpsc::Receiver<Result<(usize, usize), String>>,
    import_done_tx: std::sync::mpsc::Sender<Result<(usize, usize), String>>,
}

impl WettekApp {
    pub fn new(root: PathBuf) -> Self {
        let recorder = Recorder::new();
        recorder.scan_devices_async();
        let sessions = scan_sessions(&root);
        let (dtx, drx) = std::sync::mpsc::channel();
        let (itx, irx) = std::sync::mpsc::channel();
        let (ptx, prx) = std::sync::mpsc::channel();
        let (stx, srx) = std::sync::mpsc::channel();
        let (itx2, irx2) = std::sync::mpsc::channel();
        Self {
            recorder,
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
            jobs: HashMap::new(),
            job_queue: Vec::new(),
            job_progress_rx: prx,
            job_progress_tx: ptx,
            transcribe_done_rx: drx,
            transcribe_done_tx: dtx,
            view: View::List,
            copied_at: None,
            settings: crate::settings::Settings::load(),
            show_settings: false,
            query: String::new(),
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
            import_running: false,
            import_done_rx: irx,
            import_done_tx: itx,
        }
    }

    fn start_summarize(&mut self, dir: PathBuf) {
        if self.sum_status.contains_key(&dir) {
            return;
        }
        self.sum_status.insert(dir.clone(), "summarizing…".into());
        let tx = self.sum_done_tx.clone();
        let settings = self.settings.clone();
        std::thread::spawn(move || {
            let mut log = |_l: String| {};
            let res = crate::summarize::summarize_session(&dir, &settings, &mut log)
                .map_err(|e| e.to_string());
            let _ = tx.send((dir, res));
        });
    }

    fn start_import(&mut self) {
        if self.import_running {
            return;
        }
        self.import_running = true;
        let tx = self.import_done_tx.clone();
        let out = self.root.clone();
        std::thread::spawn(move || {
            let src = std::env::var("USERPROFILE")
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from("."))
                .join("vibe");
            let mut log = |_l: String| {};
            let mut imported = 0usize;
            let mut skipped = 0usize;
            for d in crate::vibe::scan_vibe_root(&src) {
                match crate::vibe::import_session(&d, &out, &mut log) {
                    Ok(Some(_)) => imported += 1,
                    Ok(None) => skipped += 1,
                    Err(e) => {
                        let _ = tx.send(Err(format!("{}: {e}", d.display())));
                        return;
                    }
                }
            }
            let _ = tx.send(Ok((imported, skipped)));
        });
    }

    fn open_detail(&mut self, dir: PathBuf) {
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
                    "{} · {}{}",
                    m.started_at.get(..10).unwrap_or(""),
                    fmt_duration(m.duration_s()),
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
        self.view = View::Detail(Box::new(DetailData {
            dir,
            title,
            subtitle,
            summary,
            utterances,
        }));
    }

    fn handle_events(&mut self) {
        while let Ok(index) = self.index_rx.try_recv() {
            self.index_building = false;
            self.content_index = Some(index);
            self.refresh_content_hits();
        }
        while let Ok((dir, result)) = self.sum_done_rx.try_recv() {
            self.sum_status.remove(&dir);
            match result {
                Ok(_) => {
                    // Refresh the open detail view so the summary card appears.
                    if matches!(&self.view, View::Detail(d) if d.dir == dir) {
                        self.open_detail(dir.clone());
                    }
                    self.invalidate_index();
                }
                Err(e) => self.banner = Some(format!("summarize failed: {e}")),
            }
        }
        if let Ok(result) = self.import_done_rx.try_recv() {
            self.import_running = false;
            match result {
                Ok((imported, skipped)) => {
                    self.banner =
                        Some(format!("vibe import: {imported} imported, {skipped} already there"));
                    self.sessions = scan_sessions(&self.root);
                    self.invalidate_index();
                }
                Err(e) => self.banner = Some(format!("vibe import failed: {e}")),
            }
        }
        while let Ok((dir, msg)) = self.job_progress_rx.try_recv() {
            if let Some(job) = self.jobs.get_mut(&dir) {
                if let JobState::Running { base_s, cur_s, .. } = &mut job.state {
                    match msg {
                        TranscribeProgress::TrackStart { .. } => {
                            *base_s += *cur_s;
                            *cur_s = 0.0;
                        }
                        TranscribeProgress::AsrProgress { secs } => *cur_s = secs,
                        TranscribeProgress::Stage(_) => {}
                    }
                }
            }
        }
        while let Ok((dir, result)) = self.transcribe_done_rx.try_recv() {
            self.jobs.remove(&dir);
            match result {
                Ok(_) => {}
                Err(e) if e.contains("cancelled") => {}
                Err(e) => self.banner = Some(format!("transcription failed: {e}")),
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
                Event::Error(msg) => self.banner = Some(msg),
                Event::Stopped => {
                    self.levels.clear();
                    self.progress.clear();
                    self.active_devices.clear();
                    self.sessions = scan_sessions(&self.root);
                    self.invalidate_index();
                }
            }
        }
    }

    /// Queue a transcription; at most MAX_PARALLEL run at once.
    fn start_transcribe(&mut self, dir: PathBuf) {
        if self.jobs.contains_key(&dir) {
            return;
        }
        let job = Job {
            cancel: Arc::new(AtomicBool::new(false)),
            pause: Arc::new(AtomicBool::new(false)),
            state: JobState::Queued,
        };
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
        job.state = JobState::Running { base_s: 0.0, cur_s: 0.0, total_s, paused: false };
        let cancel = job.cancel.clone();
        let pause = job.pause.clone();
        let tx = self.transcribe_done_tx.clone();
        let ptx = self.job_progress_tx.clone();
        std::thread::spawn(move || {
            let opts = crate::transcribe::TranscribeOptions {
                cancel: Some(cancel),
                pause: Some(pause),
                progress: Some(ptx),
                ..Default::default()
            };
            let mut log = |_line: String| {}; // GUI shows progress, not a log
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
        self.track_errors.clear();
        self.levels.clear();
        self.progress.clear();
        if let Err(e) = self
            .recorder
            .start(&self.root, self.sel_mic.clone(), self.sel_sys.clone())
        {
            self.banner = Some(format!("could not start recording: {e}"));
        }
    }

    // ---- UI pieces -------------------------------------------------------

    fn record_card(&mut self, ui: &mut egui::Ui) {
        let state = self.recorder.state();
        egui::Frame::group(ui.style())
            .fill(BG_CARD)
            .corner_radius(theme::R_CARD)
            .inner_margin(theme::PAD_WINDOW)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                match state {
                    State::Idle => self.idle_controls(ui),
                    State::Recording { paused } => self.recording_controls(ui, paused),
                    State::Stopping => {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new());
                            ui.label(RichText::new("Finalizing files…").color(FG_DIM));
                        });
                    }
                }
            });
    }

    fn idle_controls(&mut self, ui: &mut egui::Ui) {
        let no_devices = self.mics.is_empty() && self.systems.is_empty();

        egui::Grid::new("devices").num_columns(2).spacing([8.0, 8.0]).show(ui, |ui| {
            device_picker(ui, "Microphone", &self.mics, &mut self.sel_mic);
            device_picker(ui, "System audio", &self.systems, &mut self.sel_sys);
        });

        ui.add_space(10.0);
        let btn = egui::Button::new(RichText::new("Start recording").size(18.0).color(RED))
            .corner_radius(8.0)
            .min_size(Vec2::new(ui.available_width(), 44.0));
        if ui.add_enabled(!no_devices, btn).clicked() {
            self.start_recording();
        }
        if no_devices {
            ui.label(RichText::new("looking for audio devices…").small().color(FG_DIM));
        }
    }

    fn recording_controls(&mut self, ui: &mut egui::Ui, paused: bool) {
        // Keyboard: Space toggles pause.
        if ui.input(|i| i.key_pressed(egui::Key::Space)) {
            self.recorder.set_paused(!paused);
        }

        let elapsed = self
            .progress
            .values()
            .map(|(s, _)| *s)
            .fold(0.0_f64, f64::max);

        ui.horizontal(|ui| {
            let (chip_text, chip_color) = if paused { ("PAUSED", AMBER) } else { ("REC", RED) };
            // Painted dot instead of a font glyph: always renders.
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
            // Status feedback: the REC dot breathes gently (paused = steady).
            let alpha = if !paused && crate::motion::animations_enabled() {
                let time = ui.input(|i| i.time) as f32;
                0.55 + 0.45 * (0.5 + 0.5 * (time * std::f32::consts::TAU / 1.6).sin())
            } else {
                1.0
            };
            ui.painter().circle_filled(rect.center(), 4.5, chip_color.gamma_multiply(alpha));
            ui.label(RichText::new(chip_text).color(chip_color).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(fmt_duration(elapsed))
                        .size(30.0)
                        .monospace()
                        .strong(),
                );
            });
        });

        ui.add_space(6.0);

        // One row per active track: name, live level, size so far.
        for kind in TrackKind::ALL {
            if let Some(err) = self.track_errors.get(&kind) {
                track_row(ui, kind, None, 0, Some(err.clone()));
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
                track_row(ui, kind, Some((dev.clone(), level)), bytes, None);
            }
        }

        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let pause_label = if paused { "Resume" } else { "Pause" };
            let pause_btn = egui::Button::new(RichText::new(format!("{pause_label} (Space)")).size(theme::T_SUBHEAD))
                .corner_radius(theme::R_BUTTON)
                .min_size(Vec2::new(ui.available_width() / 2.0 - 6.0, 38.0));
            if ui.add(pause_btn).on_hover_text("Toggle pause (Space)").clicked() {
                self.recorder.set_paused(!paused);
            }
            let stop_btn = egui::Button::new(RichText::new("Stop").size(15.0).color(RED))
                .corner_radius(8.0)
                .min_size(Vec2::new(ui.available_width(), 38.0));
            if ui.add(stop_btn).clicked() {
                self.recorder.stop();
            }
        });
    }

    /// Session detail: summary + transcript, in-app (returns true on back).
    fn detail_view(&mut self, ui: &mut egui::Ui, data: &DetailData) -> bool {
        let mut back = false;
        // Wayfinding: Esc leaves the detail view.
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            back = true;
        }
        ui.horizontal(|ui| {
            if ui
                .add(egui::Button::new(
                    RichText::new("< Recordings").color(theme::ACCENT_TEXT).size(theme::T_BODY),
                ))
                .clicked()
            {
                back = true;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.small_button("open folder").clicked() {
                    open_path(&data.dir);
                }
                if !data.utterances.is_empty() && ui.small_button("copy transcript").clicked() {
                    ui.ctx().copy_text(format_transcript(data));
                    self.copied_at = Some(std::time::Instant::now());
                }
                if !data.utterances.is_empty() {
                    if let Some(status) = self.sum_status.get(&data.dir) {
                        ui.label(RichText::new(status).small().color(AMBER));
                    } else {
                        let label = if data.summary.is_some() { "re-summarize" } else { "summarize" };
                        if ui.small_button(label).clicked() {
                            self.start_summarize(data.dir.clone());
                        }
                    }
                }
                if self.copied_at.map(|t| t.elapsed().as_secs_f32() < 1.5).unwrap_or(false) {
                    ui.label(RichText::new("copied").small().color(GREEN));
                    ui.ctx().request_repaint_after(Duration::from_millis(200));
                }
            });
        });
        ui.add_space(4.0);
        ui.label(RichText::new(truncate(&data.title, 32)).size(theme::T_LARGE_TITLE).strong());
        if !data.subtitle.is_empty() {
            ui.label(RichText::new(&data.subtitle).size(theme::T_SUBHEAD).color(FG_DIM));
        }
        ui.add_space(8.0);

        // Display merged turns (ASR micro-fragments -> readable paragraphs).
        let turns = crate::transcript::merge_turns(&data.utterances, 2.0);
        // Find-in-transcript: instant filter + highlight (researched must-have:
        // keyword search that jumps straight to the moment).
        let find_terms = crate::search::split_terms(&self.find_query);
        let lines: Vec<(String, String)> = turns
            .iter()
            .map(|u| (u.speaker.clone(), u.text.clone()))
            .collect();
        let matches = crate::search::find_utterance_matches(&lines, &find_terms);
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.find_query)
                    .desired_width(160.0)
                    .hint_text("find in transcript"),
            );
            if !find_terms.is_empty() {
                if matches.is_empty() {
                    ui.label(RichText::new("no matches").small().color(FG_DIM));
                } else {
                    self.find_sel = self.find_sel.min(matches.len() - 1);
                    ui.label(
                        RichText::new(format!("{}/{}", self.find_sel + 1, matches.len()))
                            .small()
                            .color(FG_DIM),
                    );
                    if ui.small_button("prev").clicked() {
                        self.find_sel = self.find_sel.saturating_sub(1);
                    }
                    if ui.small_button("next").clicked() {
                        self.find_sel = (self.find_sel + 1).min(matches.len() - 1);
                    }
                }
                if ui.small_button("clear").clicked() {
                    self.find_query.clear();
                    self.find_sel = 0;
                }
            } else {
                self.find_sel = 0;
            }
        });
        ui.add_space(4.0);

        let scroll_target = if !find_terms.is_empty() && !matches.is_empty() {
            self.detail_turn_rects.get(matches[self.find_sel.min(matches.len() - 1)]).copied()
        } else {
            None
        };
        let mut turn_rects: Vec<egui::Rect> = Vec::new();
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
            .show(ui, |ui| {
            // egui 0.38: scroll_to_rect lives on Ui, applied to the enclosing ScrollArea.
            if let Some(rect) = scroll_target {
                ui.scroll_to_rect(rect, Some(Align::Center));
            }
            if let Some(summary) = &data.summary {
                let summary_text = summary.clone();
                let card = egui::Frame::group(ui.style())
                    .fill(BG_CARD)
                    .corner_radius(theme::R_CARD)
                    .inner_margin(theme::PAD_SUMMARY)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        render_light_markdown(ui, summary);
                    });
                card.response.context_menu(|ui| {
                    if ui.button("Copy summary").clicked() {
                        ui.ctx().copy_text(summary_text.clone());
                        self.copied_at = Some(std::time::Instant::now());
                        ui.close();
                    }
                });
                ui.add_space(12.0);
            }
            if data.utterances.is_empty() {
                ui.label(
                    RichText::new("no transcript yet — use `transcribe` from the list")
                        .color(FG_DIM)
                        .italics(),
                );
            }
            for (i, u) in turns.iter().enumerate() {
                if !find_terms.is_empty() && !matches.contains(&i) {
                    continue;
                }
                let row = ui
                    .scope(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(fmt_duration(u.start))
                                    .monospace()
                                    .size(theme::T_FOOTNOTE)
                                    .color(FG_DIM),
                            );
                            ui.label(
                                RichText::new(&u.speaker)
                                    .size(theme::T_SUBHEAD)
                                    .strong()
                                    .color(theme::speaker_color(&u.speaker)),
                            );
                        });
                        highlighted_text(ui, &u.text, &find_terms);
                    })
                    .response;
                if find_terms.is_empty() || matches.contains(&i) {
                    turn_rects.push(row.rect);
                }
                let (text, stamp, speaker) =
                    (u.text.clone(), fmt_duration(u.start), u.speaker.clone());
                row.context_menu(|ui| {
                    if ui.button("Copy line").clicked() {
                        ui.ctx().copy_text(text.clone());
                        ui.close();
                    }
                    if ui.button("Copy with time and speaker").clicked() {
                        ui.ctx().copy_text(format!("[{stamp}] {speaker}: {text}"));
                        ui.close();
                    }
                });
                ui.add_space(6.0);
            }
            self.detail_turn_rects = turn_rects;
        });
        back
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
    fn session_visible(&self, session: &Session) -> bool {
        let terms = crate::search::split_terms(&self.query);
        if !crate::search::title_matches(session, &terms) {
            return false;
        }
        crate::search::matches_filters(
            session.meta.as_ref(),
            session.dir.join("transcript.md").is_file(),
            session.dir.join("summary.md").is_file(),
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
            .fill(BG_CARD)
            .corner_radius(theme::R_CARD)
            .inner_margin(theme::PAD_CARD)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("Tasks").size(theme::T_HEADLINE).strong());
                for dir in dirs {
                    let name = dir
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_default();
                    let Some(job) = self.jobs.get(&dir) else { continue };
                    let (frac, paused, queued) = match &job.state {
                        JobState::Queued => (None, false, true),
                        JobState::Running { paused, .. } => (job.fraction(), *paused, false),
                    };
                    let cancel = job.cancel.clone();
                    let pause = job.pause.clone();
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(name).size(theme::T_SUBHEAD));
                        match frac {
                            Some(f) => {
                                // Smooth the bar toward its target (no jumps).
                                let f = if crate::motion::animations_enabled() {
                                    ui.ctx().animate_value_with_time(
                                        egui::Id::new(("jobprog", dir.clone())),
                                        f,
                                        0.25,
                                    )
                                } else {
                                    f
                                };
                                ui.add(
                                    egui::ProgressBar::new(f)
                                        .desired_width(120.0)
                                        .desired_height(8.0)
                                        .fill(theme::GREEN),
                                );
                                ui.label(
                                    RichText::new(format!("{}%", (f * 100.0) as u32))
                                        .size(theme::T_FOOTNOTE)
                                        .color(FG_DIM),
                                );
                            }
                            None => {
                                ui.label(
                                    RichText::new(if queued { "queued" } else { "working…" })
                                        .size(theme::T_FOOTNOTE)
                                        .color(FG_DIM),
                                );
                            }
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("cancel").clicked() {
                                cancel.store(true, Ordering::Relaxed);
                                if queued {
                                    self.jobs.remove(&dir);
                                    self.job_queue.retain(|d| d != &dir);
                                }
                            }
                            if !queued {
                                let label = if paused { "resume" } else { "pause" };
                                if ui.small_button(label).clicked() {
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
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .id(egui::Id::new("search-field"))
                    .desired_width(170.0)
                    .hint_text("search titles or \"term + term\" (Ctrl+F)"),
            );
            // Common filters as toggle chips.
            let chip = |ui: &mut egui::Ui, on: bool, label: &str| {
                let text = RichText::new(label).size(theme::T_FOOTNOTE);
                let btn = if on {
                    egui::Button::new(text.color(theme::ACCENT_TEXT))
                } else {
                    egui::Button::new(text.color(FG_DIM))
                };
                ui.add(btn.corner_radius(theme::R_PILL)).clicked()
            };
            if chip(ui, self.filters.transcribed, "transcribed") {
                self.filters.transcribed = !self.filters.transcribed;
            }
            if chip(ui, self.filters.summarized, "summarized") {
                self.filters.summarized = !self.filters.summarized;
            }
            if chip(ui, self.filters.imported, "imported") {
                self.filters.imported = !self.filters.imported;
            }
            if !self.filters.is_empty()
                && chip(ui, false, "clear")
            {
                self.filters = crate::search::Filters::default();
            }
        });
        // Content search (transcripts + summaries) once the query is concrete.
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
                        RichText::new("in transcripts:")
                            .small()
                            .color(FG_DIM),
                    );
                    let total_hits = self.content_hits.len();
                    for (dir, count) in self.content_hits.clone().into_iter().take(8) {
                        let name = dir
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_default();
                        let label = format!("{name} ({count})");
                        if ui
                            .add(egui::Button::new(RichText::new(label).small().color(theme::ACCENT_TEXT)))
                            .clicked()
                        {
                            self.open_detail(dir);
                        }
                    }
                    if total_hits > 8 {
                        ui.label(RichText::new(format!("+{} more", total_hits - 8)).small().color(FG_DIM));
                    }
                    if self.index_building {
                        ui.label(RichText::new("indexing…").small().color(AMBER));
                    }
                });
            }
        }
        ui.add_space(6.0);
    }

    fn session_list(&mut self, ui: &mut egui::Ui) {
        self.search_bar(ui);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Previous recordings").strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new("48 kHz mono Opus · transcription-ready")
                        .small()
                        .color(FG_DIM),
                );
            });
        });
        ui.add_space(4.0);

        if self.sessions.is_empty() {
            ui.label(RichText::new("No recordings yet").color(FG_DIM));
            ui.horizontal(|ui| {
                if ui.button("Start recording").clicked() {
                    self.start_recording();
                }
                if ui.button("Import from Vibe").clicked() {
                    self.start_import();
                }
            });
            return;
        }

        let visible: Vec<Session> =
            self.sessions.clone().into_iter().filter(|s| self.session_visible(s)).collect();
        if visible.is_empty() {
            ui.horizontal(|ui| {
                ui.label(RichText::new("No recordings match").color(FG_DIM));
                if ui.small_button("clear search and filters").clicked() {
                    self.query.clear();
                    self.filters = crate::search::Filters::default();
                }
            });
        }
        ScrollArea::vertical()
            .auto_shrink([false, true])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
            .show(ui, |ui| {
            // Clone: rows are small and row rendering needs &mut self (transcribe).
            for session in visible {
                self.session_row(ui, &session);
            }
        });
    }

    fn session_row(&mut self, ui: &mut egui::Ui, session: &Session) {
        let (title, duration, complete) = match &session.meta {
            Some(m) => {
                let t = m.title.clone().unwrap_or_else(|| pretty_name(&session.name));
                (t, fmt_duration(m.duration_s()), true)
            }
            None => (pretty_name(&session.name), "—".into(), false),
        };
        let card = egui::Frame::group(ui.style())
            .fill(BG_CARD)
            .corner_radius(theme::R_CARD)
            .inner_margin(theme::PAD_ROW)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(truncate(&title, 30))
                                    .size(theme::T_HEADLINE)
                                    .strong(),
                            );
                            if !complete {
                                ui.label(RichText::new("incomplete").small().color(AMBER));
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(duration).small().color(FG_DIM));
                            for (kind, size) in &session.files {
                                ui.label(
                                    RichText::new(format!("{} {}", kind.label(), fmt_bytes(*size)))
                                        .small()
                                        .color(FG_DIM),
                                );
                            }
                            ui.label(
                                RichText::new(format!("· total {}", fmt_bytes(session.total_bytes())))
                                    .small()
                                    .color(FG_DIM),
                            );
                        });
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        // Primary action: view inside the app (HIG: direct,
                        // in-context). Explorer is the secondary escape hatch.
                        // Neutral secondary action (accent is reserved for
                        // active/primary states — egui-design-craft Rule 2).
                        if ui.small_button("view").clicked() {
                            self.open_detail(session.dir.clone());
                        }
                        let tpath = session.dir.join("transcript.md");
                        if !tpath.is_file() {
                            if let Some(job) = self.jobs.get(&session.dir) {
                                let label = match &job.state {
                                    JobState::Queued => "queued".to_string(),
                                    JobState::Running { paused: true, .. } => "paused".into(),
                                    JobState::Running { .. } => match job.fraction() {
                                        Some(f) => format!("{}%", (f * 100.0) as u32),
                                        None => "transcribing…".into(),
                                    },
                                };
                                ui.label(RichText::new(label).small().color(AMBER));
                            } else if session.meta.is_some()
                                && ui.small_button("transcribe").clicked()
                            {
                                self.start_transcribe(session.dir.clone());
                            }
                        }
                    });
                });
            });
        // Right-click on a row: the two actions people reach for.
        let dir = session.dir.clone();
        card.response.context_menu(|ui| {
            if ui.button("Open folder").clicked() {
                open_path(&dir);
                ui.close();
            }
            if ui.button("Copy folder path").clicked() {
                ui.ctx().copy_text(dir.display().to_string());
                ui.close();
            }
        });
        ui.add_space(4.0);
    }
}

impl eframe::App for WettekApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.handle_events();
        let ctx = ui.ctx().clone();

        // Global shortcuts (Ctrl on Windows/Linux, Cmd on macOS).
        let cmd = ui.input(|i| i.modifiers.command);
        if cmd && ui.input(|i| i.key_pressed(egui::Key::R)) {
            match self.recorder.state() {
                State::Idle => self.start_recording(),
                State::Recording { .. } => self.recorder.stop(),
                State::Stopping => {}
            }
        }
        if cmd && ui.input(|i| i.key_pressed(egui::Key::F)) {
            ui.ctx().memory_mut(|m| m.request_focus(egui::Id::new("search-field")));
        }

        // Take the view out so detail rendering can borrow self mutably.
        let view = std::mem::replace(&mut self.view, View::List);
        if let View::Detail(data) = view {
            // Entry transition: slide+fade from the right, ease-out (apple-design:
            // spatial consistency; interruptible — back works mid-flight).
            let t = if crate::motion::animations_enabled() {
                let a = ctx.animate_bool_with_time(egui::Id::new("detail-open"), true, 0.22);
                crate::motion::ease_out_cubic(a)
            } else {
                1.0
            };
            let back = egui::CentralPanel::default()
                .show(ui, |ui| {
                    // Slide the whole content rect (layout-preserving child Ui,
                    // so the ScrollArea keeps its full height during the entry).
                    let offset = (1.0 - t) * 28.0;
                    let rect = ui.available_rect_before_wrap().translate(egui::vec2(offset, 0.0));
                    ui.scope_builder(
                        egui::UiBuilder::new().max_rect(rect).layout(*ui.layout()),
                        |ui| {
                            ui.multiply_opacity(t);
                            self.detail_view(ui, &data)
                        },
                    )
                    .inner
                })
                .inner;
            if !back {
                self.view = View::Detail(data);
            }
            // Keep frames coming while a summary is being generated.
            if !self.sum_status.is_empty() {
                ctx.request_repaint_after(Duration::from_millis(300));
            }
            return;
        }
        // Reset the entry animation while in List so re-entering animates.
        ctx.animate_bool_with_time(egui::Id::new("detail-open"), false, 0.0);

        egui::CentralPanel::default().show(ui, |ui| {
            // Header
            ui.horizontal(|ui| {
                ui.label(RichText::new("wettek").size(theme::T_TITLE).strong());
                if self.import_running {
                    ui.label(RichText::new("importing…").small().color(AMBER));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    // One quiet menu instead of three buttons (progressive
                    // disclosure — the record action owns the screen).
                    let menu_btn = ui.menu_button(RichText::new("•••").size(theme::T_SUBHEAD), |ui| {
                        if ui
                            .add_enabled(!self.import_running, egui::Button::new("Import from Vibe"))
                            .clicked()
                        {
                            self.start_import();
                            ui.close();
                        }
                        if ui.button("Refresh devices").clicked() {
                            self.recorder.scan_devices_async();
                            ui.close();
                        }
                        if ui.button("Open recordings folder").clicked() {
                            open_path(&self.root);
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Settings…").clicked() {
                            self.show_settings = true;
                            ui.close();
                        }
                    });
                    menu_btn.response.on_hover_text("Import from Vibe · Refresh devices · Open folder · Settings");
                });
            });
            ui.add_space(8.0);

            // Error banner
            if let Some(msg) = self.banner.clone() {
                let shown: String = msg.chars().take(120).collect();
                let clipped = shown.len() < msg.len();
                egui::Frame::group(ui.style())
                    .fill(theme::BG_DANGER)
                    .corner_radius(theme::R_CARD)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            let resp =
                                ui.label(RichText::new(shown).color(theme::TEXT_DANGER));
                            if clipped {
                                resp.on_hover_text(msg);
                            }
                            if ui.small_button("×").clicked() {
                                self.banner = None;
                            }
                        });
                    });
                ui.add_space(8.0);
            }

            if self.show_settings {
                let mut open = self.show_settings;
                egui::Window::new("Settings")
                    .open(&mut open)
                    .collapsible(false)
                    .resizable(false)
                    .show(ui.ctx(), |ui| {
                        ui.set_width(360.0);
                        ui.label(RichText::new("Summaries (OpenAI-compatible LLM)").strong());
                        ui.add_space(4.0);
                        ui.label(RichText::new("Base URL").small().color(FG_DIM));
                        ui.add(egui::TextEdit::singleline(&mut self.settings.llm_base_url).desired_width(f32::INFINITY));
                        ui.label(RichText::new("Model").small().color(FG_DIM));
                        ui.add(egui::TextEdit::singleline(&mut self.settings.llm_model).desired_width(f32::INFINITY));
                        ui.label(RichText::new("API key (empty = use pi's kimi-coding key)").small().color(FG_DIM));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.settings.llm_api_key)
                                .password(true)
                                .desired_width(f32::INFINITY),
                        );
                        ui.label(RichText::new("Max transcript chars").small().color(FG_DIM));
                        ui.add(egui::DragValue::new(&mut self.settings.summary_max_chars).range(10_000..=1_000_000));
                        ui.add_space(8.0);
                        if ui.button("Save").clicked() {
                            match self.settings.save() {
                                Ok(()) => self.banner = Some("settings saved".into()),
                                Err(e) => self.banner = Some(format!("settings save failed: {e}")),
                            }
                        }
                    });
                self.show_settings = open;
            }
            self.record_card(ui);
            ui.add_space(12.0);
            self.tasks_card(ui);
            self.session_list(ui);
        });

        // Repaint policy: lively while active, asleep when idle.
        match self.recorder.state() {
            State::Recording { .. } | State::Stopping => {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
            State::Idle => {
                if self.mics.is_empty() && self.systems.is_empty() {
                    ctx.request_repaint_after(Duration::from_millis(300)); // device scan pending
                }
                if self.import_running || !self.jobs.is_empty() || !self.sum_status.is_empty() {
                    ctx.request_repaint_after(Duration::from_millis(200));
                }
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Finalize any in-flight recording so files stay valid.
        self.recorder.shutdown();
    }
}

fn truncate(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max_chars.saturating_sub(1)).collect::<String>())
    }
}

fn device_picker(
    ui: &mut egui::Ui,
    label: &str,
    devices: &[DeviceInfo],
    selected: &mut Option<String>,
) {
    let current = selected
        .as_ref()
        .and_then(|id| devices.iter().find(|d| &d.id == id))
        .map(|d| d.name.clone())
        .unwrap_or_else(|| {
            devices
                .iter()
                .find(|d| d.is_default)
                .map(|d| format!("{} (default)", d.name))
                .unwrap_or_else(|| "system default".into())
        });
    ui.label(RichText::new(label).color(FG_DIM).size(theme::T_BODY));
    let w = (ui.available_width() - 4.0).max(120.0);
    ComboBox::from_id_salt(label)
        .selected_text(truncate(&current, 38))
        .width(w)
        .show_ui(ui, |ui| {
            ui.selectable_value(selected, None, "System default");
            for d in devices {
                ui.selectable_value(selected, Some(d.id.clone()), truncate(&d.name, 48));
            }
        });
    ui.end_row();
}

fn track_row(
    ui: &mut egui::Ui,
    kind: TrackKind,
    live: Option<(String, f32)>,
    bytes: u64,
    error: Option<String>,
) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(kind.label()).monospace().color(FG_DIM));
        match (live, error) {
            (_, Some(err)) => {
                ui.label(RichText::new(format!("× {err}")).small().color(RED));
            }
            (Some((dev, level)), None) => {
                let bar = egui::ProgressBar::new(level.min(1.0))
                    .desired_width(140.0)
                    .desired_height(8.0)
                    .fill(if level > 0.9 { RED } else { GREEN });
                ui.add(bar);
                // Long device names must not push the size readout out of the row.
                let dev: String = if dev.chars().count() > 26 {
                    format!("{}…", dev.chars().take(25).collect::<String>())
                } else {
                    dev
                };
                ui.label(RichText::new(dev).small().color(FG_DIM));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if bytes > 0 {
                        ui.label(RichText::new(fmt_bytes(bytes)).small().color(FG_DIM));
                    }
                });
            }
            (None, None) => {
                ui.label(RichText::new("starting…").small().color(FG_DIM));
            }
        }
    });
}

/// Intentionally minimal markdown: headings + bullets, `**` stripped
/// (egui has no bold face in LayoutJob; full markdown is out of scope).
fn render_light_markdown(ui: &mut egui::Ui, md: &str) {
    for line in md.lines() {
        let t = line.trim_end();
        if t.is_empty() {
            ui.add_space(4.0);
            continue;
        }
        let plain = |s: &str| s.replace("**", "").replace('`', "");
        if let Some(h) = t.strip_prefix("### ").or_else(|| t.strip_prefix("## ")).or_else(|| t.strip_prefix("# ")) {
            ui.add_space(4.0);
            ui.label(RichText::new(plain(h)).size(theme::T_HEADLINE).strong());
        } else if let Some(b) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("•").color(FG_DIM).size(theme::T_BODY));
                ui.label(RichText::new(plain(b)).size(theme::T_BODY));
            });
        } else {
            ui.label(RichText::new(plain(t)).size(theme::T_BODY));
        }
    }
}

/// Render text with search terms highlighted in the accent color.
fn highlighted_text(ui: &mut egui::Ui, text: &str, terms: &[String]) {
    use eframe::egui::text::LayoutJob;
    if terms.is_empty() {
        ui.label(RichText::new(text).size(theme::T_BODY));
        return;
    }
    let lower = text.to_lowercase();
    let mut job = LayoutJob::default();
    let mut i = 0usize;
    let bytes = lower.as_bytes();
    while i < text.len() {
        // Longest term first at this position.
        let hit = terms
            .iter()
            .filter_map(|t| {
                let tb = t.as_bytes();
                (bytes.len() - i >= tb.len() && &bytes[i..i + tb.len()] == tb).then_some(tb.len())
            })
            .max();
        let (chunk, color) = match hit {
            Some(n) => (&text[i..i + n], theme::ACCENT_TEXT),
            None => {
                // Accumulate until the next match start (or end).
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
                (&text[i..j], theme::LABEL)
            }
        };
        job.append(
            chunk,
            0.0,
            eframe::egui::TextFormat {
                font_id: eframe::egui::FontId::proportional(theme::T_BODY),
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
    // 2026-12-04_14-32-10 -> 2026-12-04 14:32:10
    let s = name.replacen('_', " ", 1);
    match s.split_once(' ') {
        Some((date, time)) => format!("{date} {}", time.replace('-', ":")),
        None => s,
    }
}

fn open_path(path: &std::path::Path) {
    // Best effort: Explorer on Windows, sensible defaults elsewhere.
    #[cfg(target_os = "windows")]
    let _ = Command::new("explorer").arg(path).spawn();
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg(path).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = Command::new("xdg-open").arg(path).spawn();
}

#[cfg(test)]
mod tests {
    #[test]
    fn pretty_name_formats_timestamp() {
        assert_eq!(super::pretty_name("2026-12-04_14-32-10"), "2026-12-04 14:32:10");
    }
}
