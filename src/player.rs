use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, RwLock, mpsc};

use crate::error::{Error, Result};

pub const SAMPLE_RATE: u32 = 48_000;
pub const CLIP_TAIL_S: f64 = 0.15;
pub const CLIP_FADE_S: f64 = 0.012;
pub const SESSION_FADE_S: f64 = 0.005;
pub const GAIN_SLEW_SAMPLES: f32 = 128.0;

pub fn raised_cosine(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    0.5 - 0.5 * (t * std::f32::consts::PI).cos()
}

pub fn edge_envelope(idx: u64, start: u64, end: u64, fade: u64) -> f32 {
    if end <= start {
        return 0.0;
    }
    let fade = fade.max(1).min((end - start) / 2).max(1);
    let in_t = idx.saturating_sub(start) as f32 / fade as f32;
    let out_t = end.saturating_sub(idx) as f32 / fade as f32;
    raised_cosine(in_t.min(out_t))
}

pub fn slew_step(current: f32, target: f32) -> f32 {
    let step = 1.0 / GAIN_SLEW_SAMPLES;
    if target > current {
        (current + step).min(target)
    } else {
        (current - step).max(target)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlayMode {
    Session,
    Clip { start_s: f64, end_s: f64 },
}

pub fn clamp_position(pos_s: f64, duration_s: f64) -> f64 {
    if !pos_s.is_finite() {
        return 0.0;
    }
    pos_s.clamp(0.0, duration_s.max(0.0))
}

pub fn clip_range_samples(start_s: f64, end_s: f64, duration_s: f64) -> (u64, u64) {
    let start = clamp_position(start_s, duration_s);
    let end = clamp_position(end_s + CLIP_TAIL_S, duration_s).max(start);
    ((start * SAMPLE_RATE as f64).round() as u64, (end * SAMPLE_RATE as f64).round() as u64)
}

pub fn mix_tracks(tracks: &[(Vec<f32>, u64)], duration_s: f64) -> Vec<f32> {
    let total = (duration_s.max(0.0) * SAMPLE_RATE as f64).round() as usize;
    let mut out = vec![0.0f32; total];
    for (samples, offset_ms) in tracks {
        let offset = (*offset_ms as usize).saturating_mul(SAMPLE_RATE as usize) / 1000;
        for (i, &s) in samples.iter().enumerate() {
            let idx = offset + i;
            if idx >= total {
                break;
            }
            out[idx] += s;
        }
    }
    for s in &mut out {
        *s = s.clamp(-1.0, 1.0);
    }
    out
}

pub fn active_index_at(starts: &[f64], pos_s: f64) -> Option<usize> {
    if starts.is_empty() || pos_s < starts[0] {
        return None;
    }
    let mut lo = 0usize;
    let mut hi = starts.len();
    while lo < hi {
        let mid = (lo + hi) / 2;
        if starts[mid] <= pos_s {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    Some(lo - 1)
}

#[cfg(test)]
pub fn volume_step(current: f32, delta: f32) -> f32 {
    ((current + delta) * 100.0).round().clamp(0.0, 100.0) / 100.0
}

pub fn decode_track(path: &Path) -> Result<Vec<f32>> {
    let file = std::fs::File::open(path)?;
    let mut reader = opus_pure::OggOpusReader::new(std::io::BufReader::new(file))
        .map_err(|e| Error::Device(format!("ogg open {}: {e:?}", path.display())))?;
    let mut decoder = opus_pure::OpusDecoder::new(SAMPLE_RATE as i32, 1)
        .map_err(|e| Error::Device(format!("opus decoder: {e:?}")))?;
    let mut out = Vec::new();
    let mut buf = vec![0.0f32; opus_pure::MAX_PACKET_SAMPLES];
    while let Some(pkt) = reader
        .read_packet()
        .map_err(|e| Error::Device(format!("ogg packet: {e:?}")))?
    {
        let n = decoder
            .decode(&pkt.data, opus_pure::MAX_PACKET_SAMPLES, &mut buf)
            .map_err(|e| Error::Device(format!("opus decode: {e:?}")))?;
        out.extend_from_slice(&buf[..n]);
    }
    Ok(out)
}

pub enum PlayerEvent {
    Ready { duration_s: f64, samples: Arc<Vec<f32>> },
    Failed(String),
}

struct Shared {
    buffer: RwLock<Option<Arc<Vec<f32>>>>,
    pos_samples: AtomicU64,
    start_samples: AtomicU64,
    end_samples: AtomicU64,
    playing: AtomicBool,
    gain_bits: AtomicU32,
}

pub struct Player {
    shared: Arc<Shared>,
    rx: mpsc::Receiver<PlayerEvent>,
    _stream: Option<cpal::Stream>,
    pub duration_s: f64,
    pub mode: PlayMode,
    pub volume: f32,
    pub muted: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy)]
struct CallbackState {
    ramp: f32,
    last_range: (u64, u64),
    exact_src: f64,
    synced_pos: u64,
}

impl Default for CallbackState {
    fn default() -> Self {
        Self {
            ramp: 0.0,
            last_range: (u64::MAX, u64::MAX),
            exact_src: 0.0,
            synced_pos: u64::MAX,
        }
    }
}

pub fn advance_cursor(exact_src: &mut f64, frames: usize, ratio: f64) -> u64 {
    *exact_src += frames as f64 * ratio;
    exact_src.round() as u64
}

unsafe impl Send for Player {}

impl Player {
    pub fn load_session(dir: &Path, tracks: &[(crate::session::TrackKind, crate::session::TrackMeta)], volume: f32) -> Result<Self> {
        let files: Vec<(std::path::PathBuf, u64)> = tracks
            .iter()
            .map(|(_, t)| (dir.join(&t.file), t.start_offset_ms))
            .collect();
        Self::load_files(files, volume)
    }

    pub fn load_files(tracks: Vec<(std::path::PathBuf, u64)>, volume: f32) -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("player-decode".into())
            .spawn(move || {
                let mut decoded = Vec::new();
                for (path, offset_ms) in tracks {
                    match decode_track(&path) {
                        Ok(samples) => decoded.push((samples, offset_ms)),
                        Err(e) => {
                            let _ = tx.send(PlayerEvent::Failed(e.to_string()));
                            return;
                        }
                    }
                }
                let duration_s = decoded
                    .iter()
                    .map(|(s, off)| *off as f64 / 1000.0 + s.len() as f64 / SAMPLE_RATE as f64)
                    .fold(0.0f64, f64::max);
                let mixed = mix_tracks(&decoded, duration_s);
                let _ = tx.send(PlayerEvent::Ready {
                    duration_s,
                    samples: Arc::new(mixed),
                });
            })
            .map_err(|e| Error::Device(format!("player thread: {e}")))?;

        let (stream, _out_rate) = build_output_stream()?;
        let shared = Arc::new(Shared {
            buffer: RwLock::new(None),
            pos_samples: AtomicU64::new(0),
            start_samples: AtomicU64::new(0),
            end_samples: AtomicU64::new(0),
            playing: AtomicBool::new(false),
            gain_bits: AtomicU32::new(volume.to_bits()),
        });
        attach_stream(&stream, &shared)?;
        Ok(Self {
            shared,
            rx,
            _stream: Some(stream),
            duration_s: 0.0,
            mode: PlayMode::Session,
            volume,
            muted: false,
            error: None,
        })
    }

    pub fn poll_ready(&mut self) -> bool {
        let mut changed = false;
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                PlayerEvent::Ready { duration_s, samples } => {
                    if let Ok(mut g) = self.shared.buffer.write() {
                        *g = Some(samples);
                    }
                    self.duration_s = duration_s;
                    self.shared.end_samples.store(
                        (duration_s * SAMPLE_RATE as f64).round() as u64,
                        Ordering::Relaxed,
                    );
                    changed = true;
                }
                PlayerEvent::Failed(msg) => {
                    self.shared.playing.store(false, Ordering::Relaxed);
                    self.error = Some(msg);
                    changed = true;
                }
            }
        }
        changed
    }

    pub fn position_s(&self) -> f64 {
        let pos = self.shared.pos_samples.load(Ordering::Relaxed);
        pos as f64 / SAMPLE_RATE as f64
    }

    pub fn is_playing(&self) -> bool {
        self.shared.playing.load(Ordering::Relaxed)
    }

    pub fn play_session(&mut self) {
        if self.position_s() >= self.duration_s - 0.01 {
            self.seek(0.0);
        }
        self.shared.start_samples.store(0, Ordering::Relaxed);
        self.shared.end_samples.store(
            (self.duration_s * SAMPLE_RATE as f64).round() as u64,
            Ordering::Relaxed,
        );
        self.shared.playing.store(true, Ordering::Relaxed);
    }

    pub fn play_clip(&mut self, start_s: f64, end_s: f64) {
        let (a, b) = clip_range_samples(start_s, end_s, self.duration_s);
        self.shared.pos_samples.store(a, Ordering::Relaxed);
        self.shared.start_samples.store(a, Ordering::Relaxed);
        self.shared.end_samples.store(b, Ordering::Relaxed);
        self.mode = PlayMode::Clip { start_s: a as f64 / SAMPLE_RATE as f64, end_s: b as f64 / SAMPLE_RATE as f64 };
        self.shared.playing.store(true, Ordering::Relaxed);
    }

    pub fn pause(&self) {
        self.shared.playing.store(false, Ordering::Relaxed);
    }

    pub fn toggle(&mut self) {
        if self.is_playing() {
            self.pause();
        } else {
            self.play_session();
        }
    }

    pub fn seek(&mut self, pos_s: f64) {
        let pos = clamp_position(pos_s, self.duration_s);
        self.mode = PlayMode::Session;
        self.shared.pos_samples.store(
            (pos * SAMPLE_RATE as f64).round() as u64,
            Ordering::Relaxed,
        );
        self.shared.start_samples.store(0, Ordering::Relaxed);
        self.shared.end_samples.store(
            (self.duration_s * SAMPLE_RATE as f64).round() as u64,
            Ordering::Relaxed,
        );
    }

    pub fn skip(&mut self, delta_s: f64) {
        self.seek(self.position_s() + delta_s);
    }

    pub fn set_volume(&mut self, vol: f32) {
        self.volume = vol.clamp(0.0, 1.0);
        self.apply_gain();
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
        self.apply_gain();
    }

    #[cfg(test)]
    pub fn current_gain(&self) -> f32 {
        f32::from_bits(self.shared.gain_bits.load(Ordering::Relaxed))
    }

    fn apply_gain(&self) {
        let gain = if self.muted { 0.0 } else { self.volume };
        self.shared.gain_bits.store(gain.to_bits(), Ordering::Relaxed);
    }

    #[cfg(test)]
    fn for_test(volume: f32) -> Self {
        let (_tx, rx) = mpsc::channel();
        Self {
            shared: Arc::new(Shared {
                buffer: RwLock::new(None),
                pos_samples: AtomicU64::new(0),
                start_samples: AtomicU64::new(0),
                end_samples: AtomicU64::new(0),
                playing: AtomicBool::new(false),
                gain_bits: AtomicU32::new(volume.to_bits()),
            }),
            rx,
            _stream: None,
            duration_s: 10.0,
            mode: PlayMode::Session,
            volume,
            muted: false,
            error: None,
        }
    }
}

#[cfg(windows)]
impl Drop for Player {
    fn drop(&mut self) {
        self.shared.playing.store(false, Ordering::Relaxed);
        if let Ok(mut g) = STREAM_SHARED.lock() {
            g.take();
        }
    }
}

#[cfg(windows)]
fn build_output_stream() -> Result<(cpal::Stream, u32)> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| Error::Device("no audio output device".into()))?;
    let supported = device
        .default_output_config()
        .map_err(|e| Error::Device(format!("output config: {e}")))?;
    let out_rate = supported.sample_rate();
    let channels = supported.channels() as usize;
    let config: cpal::StreamConfig = supported.clone().into();
    let stream = match supported.sample_format() {
        cpal::SampleFormat::F32 => {
            let mut cb_state = CallbackState::default();
            device.build_output_stream(
                config,
                move |data: &mut [f32], _| render_into(data, channels, out_rate, &mut cb_state, |s| s),
                |_| {},
                None,
            )
        }
        cpal::SampleFormat::I16 => {
            let mut cb_state = CallbackState::default();
            device.build_output_stream(
                config,
                move |data: &mut [i16], _| {
                    render_into(data, channels, out_rate, &mut cb_state, |s| (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16)
                },
                |_| {},
                None,
            )
        }
        cpal::SampleFormat::U16 => {
            let mut cb_state = CallbackState::default();
            device.build_output_stream(
                config,
                move |data: &mut [u16], _| {
                    render_into(data, channels, out_rate, &mut cb_state, |s| ((s.clamp(-1.0, 1.0) * 0.5 + 0.5) * u16::MAX as f32) as u16)
                },
                |_| {},
                None,
            )
        }
        fmt => return Err(Error::Device(format!("unsupported output format {fmt:?}"))),
    }
    .map_err(|e| Error::Device(format!("output stream: {e}")))?;
    stream.play().map_err(|e| Error::Device(format!("stream play: {e}")))?;
    Ok((stream, out_rate))
}

#[cfg(windows)]
fn attach_stream(_stream: &cpal::Stream, shared: &Arc<Shared>) -> Result<()> {
    STREAM_SHARED
        .lock()
        .map_err(|_| Error::Device("player lock".into()))?
        .replace(Arc::clone(shared));
    Ok(())
}

#[cfg(windows)]
static STREAM_SHARED: std::sync::Mutex<Option<Arc<Shared>>> = std::sync::Mutex::new(None);

#[cfg(windows)]
fn render_into<T: Copy>(
    data: &mut [T],
    channels: usize,
    out_rate: u32,
    state: &mut CallbackState,
    convert: impl Fn(f32) -> T,
) {
    let channels = channels.max(1);
    let write_silence = |data: &mut [T]| {
        let z = convert(0.0);
        for s in data {
            *s = z;
        }
    };
    let guard = match STREAM_SHARED.lock() {
        Ok(g) => g,
        Err(_) => {
            write_silence(data);
            return;
        }
    };
    let Some(shared) = guard.as_ref() else {
        write_silence(data);
        return;
    };
    let playing = shared.playing.load(Ordering::Relaxed);
    if !playing && state.ramp <= 0.0 {
        write_silence(data);
        return;
    }
    let buf_guard = match shared.buffer.read() {
        Ok(g) => g,
        Err(_) => {
            write_silence(data);
            return;
        }
    };
    let Some(buf) = buf_guard.as_ref() else {
        write_silence(data);
        return;
    };
    let start = shared.start_samples.load(Ordering::Relaxed);
    let end = shared.end_samples.load(Ordering::Relaxed);
    if playing && state.last_range != (start, end) {
        if state.last_range.0 != u64::MAX {
            state.ramp = 0.0;
        }
        state.last_range = (start, end);
    }
    let fade_s = if start > 0 { CLIP_FADE_S } else { SESSION_FADE_S };
    let fade = (fade_s * SAMPLE_RATE as f64).round() as u64;
    let gain = f32::from_bits(shared.gain_bits.load(Ordering::Relaxed));
    let ratio = SAMPLE_RATE as f64 / out_rate.max(1) as f64;
    let stored_pos = shared.pos_samples.load(Ordering::Relaxed);
    if stored_pos != state.synced_pos {
        state.exact_src = stored_pos as f64;
        state.synced_pos = stored_pos;
    }
    let mut src = state.exact_src;
    let mut hit_end = false;
    for frame in data.chunks_mut(channels) {
        let target = if playing && !hit_end { 1.0 } else { 0.0 };
        state.ramp = slew_step(state.ramp, target);
        let idx = src as u64;
        let s = if idx < end && (idx as usize) < buf.len() {
            let i = idx as usize;
            let frac = (src - idx as f64) as f32;
            let a = buf[i];
            let b = buf.get(i + 1).copied().unwrap_or(a);
            let interp = a + (b - a) * frac;
            interp * gain * edge_envelope(idx, start, end, fade) * state.ramp
        } else {
            hit_end = true;
            0.0
        };
        let v = convert(s);
        for ch in frame {
            *ch = v;
        }
        if !hit_end {
            src += ratio;
        }
    }
    if !hit_end {
        let frames = data.len() / channels;
        let new_pos = advance_cursor(&mut state.exact_src, frames, ratio);
        state.synced_pos = new_pos;
        shared.pos_samples.store(new_pos, Ordering::Relaxed);
    }
    if hit_end && state.ramp <= 0.0 {
        shared.playing.store(false, Ordering::Relaxed);
    }
}

#[cfg(not(windows))]
fn build_output_stream() -> Result<(cpal::Stream, u32)> {
    Err(Error::Device("audio playback is Windows-only".into()))
}

#[cfg(not(windows))]
fn attach_stream(_stream: &cpal::Stream, _shared: &Arc<Shared>) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mix_tracks_applies_offsets_and_clamps() {
        let a = vec![0.8f32; 480];
        let b = vec![0.8f32; 480];
        let mixed = mix_tracks(&[(a, 0), (b, 5)], 0.02);
        assert_eq!(mixed.len(), 960);
        assert!((mixed[239] - 0.8).abs() < 1e-6);
        assert!((mixed[240] - 1.0).abs() < 1e-6);
        assert!((mixed[479] - 1.0).abs() < 1e-6);
        assert!((mixed[719] - 0.8).abs() < 1e-6);
        assert_eq!(mixed[720], 0.0);
    }

    #[test]
    fn clip_range_adds_tail_and_clamps_to_duration() {
        let (a, b) = clip_range_samples(1.0, 2.0, 2.1);
        assert_eq!(a, 48_000);
        assert_eq!(b, (2.1 * 48_000.0) as u64);
        let (c, d) = clip_range_samples(5.0, 6.0, 2.0);
        assert_eq!(c, d);
    }

    #[test]
    fn binary_search_finds_active_utterance() {
        let starts = [0.0, 2.5, 5.0, 9.0];
        assert_eq!(active_index_at(&starts, 0.0), Some(0));
        assert_eq!(active_index_at(&starts, 4.99), Some(1));
        assert_eq!(active_index_at(&starts, 5.0), Some(2));
        assert_eq!(active_index_at(&starts, 100.0), Some(3));
        assert_eq!(active_index_at(&starts, -1.0), None);
        assert_eq!(active_index_at(&[], 1.0), None);
    }

    #[test]
    fn edge_envelope_is_zero_at_clip_bounds_and_unity_in_middle() {
        let (start, end, fade) = (1000u64, 5000u64, 576u64);
        assert_eq!(edge_envelope(start, start, end, fade), 0.0);
        assert_eq!(edge_envelope(end, start, end, fade), 0.0);
        assert_eq!(edge_envelope(3000, start, end, fade), 1.0);
        let a = edge_envelope(start + 100, start, end, fade);
        let b = edge_envelope(start + 200, start, end, fade);
        assert!(a > 0.0 && b > a && b < 1.0);
    }

    #[test]
    fn sine_wave_through_edge_envelope_has_no_boundary_clicks() {
        let (start, end, fade) = (0u64, 4800u64, 576u64);
        let mut prev = 0.0f32;
        let mut max_step = 0.0f32;
        for i in 0..=end {
            let raw = (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 48_000.0).sin() * 0.9;
            let out = raw * edge_envelope(i, start, end, fade);
            if i > 0 {
                max_step = max_step.max((out - prev).abs());
            }
            prev = out;
        }
        assert!(max_step < 0.13, "boundary step too sharp: {max_step}");
        assert_eq!(prev, 0.0);
    }

    #[test]
    fn slew_step_ramps_smoothly_and_clamps() {
        let mut g = 0.0f32;
        for _ in 0..200 {
            g = slew_step(g, 1.0);
        }
        assert_eq!(g, 1.0);
        for _ in 0..200 {
            g = slew_step(g, 0.0);
        }
        assert_eq!(g, 0.0);
        assert!(slew_step(0.0, 1.0) > 0.0 && slew_step(0.0, 1.0) < 0.02);
    }

    #[test]
    fn resample_cursor_has_no_per_callback_drift() {
        let ratio = 48_000.0 / 44_100.0;
        let mut exact = 0.0f64;
        let mut last = 0u64;
        for _ in 0..100 {
            last = advance_cursor(&mut exact, 441, ratio);
        }
        assert!((exact - 48_000.0).abs() < 0.5);
        assert!((last as f64 - 48_000.0).abs() <= 1.0);
    }

    #[test]
    fn background_decode_failure_sets_error() {
        let (tx, rx) = mpsc::channel();
        let mut p = Player::for_test(0.5);
        p.rx = rx;
        tx.send(PlayerEvent::Failed("bad ogg".into())).unwrap();
        assert!(p.poll_ready());
        assert_eq!(p.error.as_deref(), Some("bad ogg"));
        assert!(!p.is_playing());
    }

    #[test]
    fn volume_slider_updates_state_and_mute_restores_chosen_level() {
        let mut p = Player::for_test(0.8);
        p.set_volume(0.3);
        assert!((p.volume - 0.3).abs() < 1e-6);
        assert!((p.current_gain() - 0.3).abs() < 1e-6);
        p.set_muted(true);
        assert_eq!(p.current_gain(), 0.0);
        assert!((p.volume - 0.3).abs() < 1e-6);
        p.set_muted(false);
        assert!((p.current_gain() - 0.3).abs() < 1e-6);
        p.set_volume(1.5);
        assert_eq!(p.volume, 1.0);
    }

    #[test]
    fn clamp_and_volume_steps() {
        assert_eq!(clamp_position(-3.0, 10.0), 0.0);
        assert_eq!(clamp_position(12.0, 10.0), 10.0);
        assert_eq!(clamp_position(f64::NAN, 10.0), 0.0);
        assert_eq!(volume_step(0.98, 0.05), 1.0);
        assert_eq!(volume_step(0.02, -0.05), 0.0);
    }
}
