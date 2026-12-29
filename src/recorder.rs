

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::audio::{CaptureControl, DeviceInfo, run_capture};
use crate::error::{Error, Result};
use crate::session::{
    self, SessionMeta, TrackKind, TrackMeta,
};
use crate::writer::run_writer;

/// Bounded audio queue per track: ~10 s at 20 ms chunks. Generous enough to
/// ride out disk stalls, small enough to bound memory (~2 MB/track).
const AUDIO_QUEUE_CHUNKS: usize = 500;

#[derive(Debug)]
pub enum Event {
    DevicesScanned { mics: Vec<DeviceInfo>, systems: Vec<DeviceInfo> },
    TrackStarted(TrackKind, String),
    TrackError(TrackKind, String),
    Level(TrackKind, f32),
    Progress(TrackKind, f64, u64),
    TrackFinished(TrackKind, TrackMeta),
    Error(String),
    /// All tracks finalized, meta written, threads joined.
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Idle,
    Recording { paused: bool },
    Stopping,
}

#[derive(Debug, Clone, Default)]
pub struct SessionContext {
    pub title: Option<String>,
    pub meeting_app: Option<String>,
    pub continues_from: Option<String>,
    pub meeting_title: Option<String>,
}

pub struct Recorder {
    events_tx: Sender<Event>,
    events_rx: Receiver<Event>,

    state: State,
    session_dir: Option<PathBuf>,
    started_at: Option<chrono::DateTime<chrono::Local>>,
    stop_flag: Arc<AtomicBool>,
    pause_flag: Arc<AtomicBool>,
    pause_started: Option<Instant>,
    paused_total: Duration,
    joins: Vec<JoinHandle<()>>,
    /// How many writer threads are running; each always ends with TrackFinished.
    expected_tracks: usize,
    /// Tracks whose capture thread reported started / errored / finished.
    started: HashMap<TrackKind, String>,
    failed: HashMap<TrackKind, String>,
    finished: Vec<(TrackKind, TrackMeta)>,
    meeting: Option<SessionContext>,
}

impl Recorder {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        Self {
            events_tx: tx,
            events_rx: rx,
            state: State::Idle,
            session_dir: None,
            started_at: None,
            stop_flag: Arc::new(AtomicBool::new(false)),
            pause_flag: Arc::new(AtomicBool::new(false)),
            pause_started: None,
            paused_total: Duration::ZERO,
            joins: Vec::new(),
            expected_tracks: 0,
            started: HashMap::new(),
            failed: HashMap::new(),
            finished: Vec::new(),
            meeting: None,
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn session_dir(&self) -> Option<&PathBuf> {
        self.session_dir.as_ref()
    }

    /// Refresh the device lists without blocking the caller.
    pub fn scan_devices_async(&self) {
        let tx = self.events_tx.clone();
        std::thread::spawn(move || {
            let (mics, systems) = crate::audio::scan_devices();
            let _ = tx.send(Event::DevicesScanned { mics, systems });
        });
    }

    /// Start recording both tracks. Cheap and non-blocking: heavy init happens
    /// inside the spawned threads and reports back via events.
    pub fn start(
        &mut self,
        root: &PathBuf,
        mic_id: Option<String>,
        sys_id: Option<String>,
        live_asr: Option<crate::asr::LiveAsrSetup>,
        meeting: Option<SessionContext>,
    ) -> Result<()> {
        self.meeting = meeting;
        if self.state != State::Idle {
            return Err(Error::Device("already recording".into()));
        }
        let dir = session::create_session_dir(root)?;

        self.stop_flag = Arc::new(AtomicBool::new(false));
        self.pause_flag = Arc::new(AtomicBool::new(false));
        self.paused_total = Duration::ZERO;
        self.pause_started = None;
        self.started.clear();
        self.failed.clear();
        self.finished.clear();

        let t0 = std::time::Instant::now();

        let live_handle = live_asr.map(|cfg| {
            let mut handles = Vec::new();
            for kind in TrackKind::ALL {
                let (tx, rx) = crossbeam_channel::bounded::<Vec<f32>>(8);
                let dir = dir.clone();
                let handle = cfg.handle.clone();
                let lang = cfg.language.clone();
                let bias = cfg.bias.clone();
                let partial = format!("{}.partial.jsonl", kind.label());
                let events = self.events_tx.clone();
                let worker = std::thread::Builder::new()
                    .name(format!("live-asr-{kind:?}"))
                    .spawn(move || {
                        crate::asr::run_live_worker(&dir, &partial, &handle, lang.as_deref(), bias.as_deref(), &rx, |line| {
                            let _ = events.send(Event::Error(line));
                        });
                    })
                    .map_err(|e| Error::Device(format!("spawn live asr: {e}")))?;
                self.joins.push(worker);
                handles.push((kind, tx));
            }
            Ok::<_, Error>(handles)
        }).transpose()?.unwrap_or_default();

        let spawned = (|| -> Result<usize> {
            let mut n = 0;
            for kind in TrackKind::ALL {
                let device_id = match kind {
                    TrackKind::Mic => mic_id.clone(),
                    TrackKind::System => sys_id.clone(),
                };
                let (audio_tx, audio_rx) =
                    crossbeam_channel::bounded::<Vec<f32>>(AUDIO_QUEUE_CHUNKS);
                let control = CaptureControl {
                    stop: self.stop_flag.clone(),
                    paused: self.pause_flag.clone(),
                    dropped: Arc::new(AtomicU64::new(0)),
                };
                let dropped = control.dropped.clone();

                let events = self.events_tx.clone();
                let cap = std::thread::Builder::new()
                    .name(format!("capture-{kind:?}"))
                    .spawn(move || run_capture(kind, device_id, control, audio_tx, events))
                    .map_err(|e| Error::Device(format!("spawn capture thread: {e}")))?;
                self.joins.push(cap);

                let events = self.events_tx.clone();
                let path = dir.join(kind.file_name());
                let device_label = match kind {
                    TrackKind::Mic => "microphone".to_string(),
                    TrackKind::System => "system audio".to_string(),
                };
                let live_tx = live_handle.iter().find(|(k, _)| *k == kind).map(|(_, tx)| tx.clone());
                let wr = std::thread::Builder::new()
                    .name(format!("writer-{kind:?}"))
                    .spawn(move || run_writer(kind, path, device_label, audio_rx, events, dropped, t0, live_tx))
                    .map_err(|e| Error::Device(format!("spawn writer thread: {e}")))?;
                self.joins.push(wr);
                n += 1;
            }
            Ok(n)
        })();

        match spawned {
            Ok(n) => self.expected_tracks = n,
            Err(e) => {
                self.stop_flag.store(true, Ordering::Relaxed);
                for j in self.joins.drain(..) {
                    let _ = j.join();
                }
                std::fs::remove_dir(&dir).ok();
                return Err(e);
            }
        }

        self.session_dir = Some(dir);
        self.started_at = Some(chrono::Local::now());
        self.state = State::Recording { paused: false };
        Ok(())
    }

    pub fn set_paused(&mut self, paused: bool) {
        if let State::Recording { paused: p } = &mut self.state {
            if *p == paused {
                return;
            }
            *p = paused;
            self.pause_flag.store(paused, Ordering::Relaxed);
            if paused {
                self.pause_started = Some(Instant::now());
            } else if let Some(t) = self.pause_started.take() {
                self.paused_total += t.elapsed();
            }
        }
    }

    pub fn is_paused(&self) -> bool {
        matches!(self.state, State::Recording { paused: true })
    }

    /// Request stop. Threads wind down asynchronously; watch for `Event::Stopped`.
    pub fn stop(&mut self) {
        if matches!(self.state, State::Recording { .. }) {
            if let Some(t) = self.pause_started.take() {
                self.paused_total += t.elapsed();
            }
            self.stop_flag.store(true, Ordering::Relaxed);
            self.state = State::Stopping;
        }
    }

    /// Drain pending events, do internal bookkeeping, and return them for the
    /// UI. Bounded per call so a burst can't starve the frame.
    pub fn poll(&mut self) -> Vec<Event> {
        let mut out = Vec::new();
        for _ in 0..512 {
            match self.events_rx.try_recv() {
                Ok(ev) => {
                    self.handle(&ev);
                    out.push(ev);
                }
                Err(_) => break,
            }
        }
        out
    }

    fn handle(&mut self, ev: &Event) {
        match ev {
            Event::TrackStarted(kind, device) => {
                self.started.insert(*kind, device.clone());
            }
            Event::TrackError(kind, msg) => {
                self.failed.insert(*kind, msg.clone());

                if matches!(self.state, State::Recording { .. })
                    && self.failed.len() >= TrackKind::ALL.len()
                {
                    let _ = self
                        .events_tx
                        .send(Event::Error("all audio tracks failed; stopping".into()));
                    self.stop();
                }
            }
            Event::TrackFinished(kind, meta) => {
                self.finished.push((*kind, meta.clone()));
                if self.state == State::Stopping && self.finished.len() >= self.expected_tracks {
                    self.finalize_session();
                }
            }
            _ => {}
        }
    }

    fn finalize_session(&mut self) {
        if let (Some(dir), Some(started)) = (self.session_dir.clone(), self.started_at.take()) {

            let tracks = self
                .finished
                .iter()
                .map(|(kind, meta)| {
                    let mut meta = meta.clone();
                    if let Some(device) = self.started.get(kind) {
                        meta.device = device.clone();
                    }
                    (*kind, meta)
                })
                .collect();
            let meta = SessionMeta {
                app: format!("wettek {}", env!("CARGO_PKG_VERSION")),
                started_at: started.to_rfc3339(),
                stopped_at: chrono::Local::now().to_rfc3339(),
                paused_s: self.paused_total.as_secs_f64(),
                tracks,
                title: self.meeting.as_ref().and_then(|c| c.title.clone()).filter(|t| !t.trim().is_empty()),
                meeting_app: self.meeting.as_ref().and_then(|c| c.meeting_app.clone()),
                continues_from: self.meeting.as_ref().and_then(|c| c.continues_from.clone()),
                tags: Vec::new(),
                meeting_title: self
                    .meeting
                    .as_ref()
                    .and_then(|c| c.meeting_title.clone())
                    .filter(|t| !t.trim().is_empty()),
                transcript_edits: Default::default(),
            };
            if let Err(e) = session::write_meta(&dir, &meta) {
                let _ = self.events_tx.send(Event::Error(format!("writing meta.json: {e}")));
            }
        }
        for j in self.joins.drain(..) {
            let _ = j.join();
        }
        self.started.clear();
        self.failed.clear();
        self.state = State::Idle;
        let _ = self.events_tx.send(Event::Stopped);
    }

    /// Called when the window closes: finalize the recording, bounded in time.
    pub fn shutdown(&mut self) {
        self.stop();
        let deadline = Instant::now() + Duration::from_secs(5);
        while self.state != State::Idle && Instant::now() < deadline {
            for ev in self.poll() {
                let _ = ev;
            }
            std::thread::sleep(Duration::from_millis(20));
        }

        for j in self.joins.drain(..) {
            let _ = j.join();
        }
    }
}

impl Default for Recorder {
    fn default() -> Self {
        Self::new()
    }
}
