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
use std::time::Duration;

use eframe::egui::{self, Align, Color32, ComboBox, Layout, RichText, ScrollArea, Vec2};

use crate::audio::DeviceInfo;
use crate::recorder::{Event, Recorder, State};
use crate::session::{Session, SessionMeta, TrackKind, fmt_bytes, fmt_duration, scan_sessions};
use crate::transcript::Utterance;
use crate::ui_theme::{self as theme, ACCENT, AMBER, BG_CARD, GREEN, RED};
use crate::ui_theme::LABEL_SECONDARY as FG_DIM;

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
    progress: HashMap<TrackKind, (f64, u64)>,
    active_devices: HashMap<TrackKind, String>,
    track_errors: HashMap<TrackKind, String>,

    sessions: Vec<Session>,
    banner: Option<String>,

    transcribe_status: HashMap<PathBuf, String>,
    transcribe_done_rx:
        std::sync::mpsc::Receiver<(PathBuf, Result<std::path::PathBuf, String>)>,
    transcribe_done_tx:
        std::sync::mpsc::Sender<(PathBuf, Result<std::path::PathBuf, String>)>,

    view: View,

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
        Self {
            recorder,
            root,
            mics: Vec::new(),
            systems: Vec::new(),
            sel_mic: None,
            sel_sys: None,
            levels: HashMap::new(),
            progress: HashMap::new(),
            active_devices: HashMap::new(),
            track_errors: HashMap::new(),
            sessions,
            banner: None,
            transcribe_status: HashMap::new(),
            transcribe_done_rx: drx,
            transcribe_done_tx: dtx,
            view: View::List,
            import_running: false,
            import_done_rx: irx,
            import_done_tx: itx,
        }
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
            Some(m) => format!(
                "{} · {}",
                m.started_at.get(..10).unwrap_or(""),
                fmt_duration(m.duration_s())
            ),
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
        if let Ok(result) = self.import_done_rx.try_recv() {
            self.import_running = false;
            match result {
                Ok((imported, skipped)) => {
                    self.banner =
                        Some(format!("vibe import: {imported} imported, {skipped} already there"));
                    self.sessions = scan_sessions(&self.root);
                }
                Err(e) => self.banner = Some(format!("vibe import failed: {e}")),
            }
        }
        while let Ok((dir, result)) = self.transcribe_done_rx.try_recv() {
            match result {
                Ok(_) => {
                    self.transcribe_status.insert(dir, "transcript ready".into());
                }
                Err(e) => {
                    self.banner = Some(format!("transcription failed: {e}"));
                    self.transcribe_status.remove(&dir);
                }
            }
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
                }
            }
        }
    }

    fn start_transcribe(&mut self, dir: PathBuf) {
        if self.transcribe_status.contains_key(&dir) {
            return;
        }
        self.transcribe_status.insert(dir.clone(), "transcribing…".into());
        let tx = self.transcribe_done_tx.clone();
        std::thread::spawn(move || {
            let opts = crate::transcribe::TranscribeOptions::default();
            let mut log = |_line: String| {}; // GUI shows a status, not a log
            let res = crate::transcribe::transcribe_session_auto(&dir, &opts, true, &mut log)
                .map(|(md, _)| md)
                .map_err(|e| e.to_string());
            let _ = tx.send((dir, res));
        });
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
            .corner_radius(10.0)
            .inner_margin(16.0)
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

        device_picker(ui, "Microphone", &self.mics, &mut self.sel_mic);
        device_picker(ui, "System audio", &self.systems, &mut self.sel_sys);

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
            ui.painter().circle_filled(rect.center(), 4.5, chip_color);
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
                let level = self.levels.get(&kind).copied().unwrap_or(0.0);
                let bytes = self.progress.get(&kind).map(|(_, b)| *b).unwrap_or(0);
                track_row(ui, kind, Some((dev.clone(), level)), bytes, None);
            }
        }

        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let pause_label = if paused { "Resume" } else { "Pause" };
            let pause_btn = egui::Button::new(RichText::new(pause_label).size(15.0))
                .corner_radius(8.0)
                .min_size(Vec2::new(ui.available_width() / 2.0 - 6.0, 38.0));
            if ui.add(pause_btn).clicked() {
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
        ui.horizontal(|ui| {
            if ui
                .add(egui::Button::new(
                    RichText::new("< Recordings").color(ACCENT).size(theme::T_BODY),
                ))
                .clicked()
            {
                back = true;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.small_button("open folder").clicked() {
                    open_path(&data.dir);
                }
            });
        });
        ui.add_space(4.0);
        ui.label(RichText::new(&data.title).size(theme::T_LARGE_TITLE).strong());
        if !data.subtitle.is_empty() {
            ui.label(RichText::new(&data.subtitle).size(theme::T_SUBHEAD).color(FG_DIM));
        }
        ui.add_space(8.0);

        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if let Some(summary) = &data.summary {
                egui::Frame::group(ui.style())
                    .fill(BG_CARD)
                    .corner_radius(theme::R_CARD)
                    .inner_margin(14.0)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        render_light_markdown(ui, summary);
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
            for u in &data.utterances {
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
                ui.label(RichText::new(&u.text).size(theme::T_BODY));
                ui.add_space(6.0);
            }
        });
        back
    }

    fn session_list(&mut self, ui: &mut egui::Ui) {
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
            ui.label(RichText::new("nothing yet").color(FG_DIM).italics());
            return;
        }

        ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
            // Clone: rows are small and row rendering needs &mut self (transcribe).
            for session in self.sessions.clone() {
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
        egui::Frame::group(ui.style())
            .fill(BG_CARD)
            .corner_radius(8.0)
            .inner_margin(10.0)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(title).strong());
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
                        if ui
                            .add(egui::Button::new(
                                RichText::new("view").color(ACCENT).size(theme::T_SUBHEAD),
                            ))
                            .clicked()
                        {
                            self.open_detail(session.dir.clone());
                        }
                        if ui.small_button("open").clicked() {
                            open_path(&session.dir);
                        }
                        let tpath = session.dir.join("transcript.md");
                        if !tpath.is_file() {
                            if let Some(status) = self.transcribe_status.get(&session.dir) {
                                ui.label(RichText::new(status).small().color(AMBER));
                            } else if session.meta.is_some()
                                && ui.small_button("transcribe").clicked()
                            {
                                self.start_transcribe(session.dir.clone());
                            }
                        }
                    });
                });
            });
        ui.add_space(4.0);
    }
}

impl eframe::App for WettekApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.handle_events();
        let ctx = ui.ctx().clone();

        // Take the view out so detail rendering can borrow self mutably.
        let view = std::mem::replace(&mut self.view, View::List);
        if let View::Detail(data) = view {
            let back = egui::CentralPanel::default()
                .show(ui, |ui| self.detail_view(ui, &data))
                .inner;
            if !back {
                self.view = View::Detail(data);
            }
            return;
        }

        egui::CentralPanel::default().show(ui, |ui| {
            // Header
            ui.horizontal(|ui| {
                ui.label(RichText::new("wettek").size(theme::T_TITLE).strong());
                ui.label(RichText::new("meeting recorder").small().color(FG_DIM));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.small_button("open folder").clicked() {
                        open_path(&self.root);
                    }
                    if self.import_running {
                        ui.label(RichText::new("importing…").small().color(AMBER));
                    } else if ui.small_button("import vibe").clicked() {
                        self.start_import();
                    }
                    if ui.small_button("refresh devices").clicked() {
                        self.recorder.scan_devices_async();
                    }
                });
            });
            ui.add_space(8.0);

            // Error banner
            if let Some(msg) = self.banner.clone() {
                egui::Frame::group(ui.style())
                    .fill(Color32::from_rgb(70, 30, 30))
                    .corner_radius(8.0)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(msg).color(Color32::from_rgb(255, 180, 180)));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.small_button("×").clicked() {
                                    self.banner = None;
                                }
                            });
                        });
                    });
                ui.add_space(8.0);
            }

            self.record_card(ui);
            ui.add_space(12.0);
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
                if self.import_running
                    || self.transcribe_status.values().any(|s| s == "transcribing…")
                {
                    ctx.request_repaint_after(Duration::from_millis(500));
                }
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Finalize any in-flight recording so files stay valid.
        self.recorder.shutdown();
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
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).color(FG_DIM));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ComboBox::from_id_salt(label)
                .selected_text(current)
                .width(240.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(selected, None, "System default");
                    for d in devices {
                        ui.selectable_value(selected, Some(d.id.clone()), &d.name);
                    }
                });
        });
    });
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
