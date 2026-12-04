//! Audio capture: one thread per track, WASAPI shared mode.
//!
//! Design notes (responsiveness & robustness):
//! - Every thread initializes its own COM apartment and creates its WASAPI
//!   objects locally; nothing COM-related crosses a thread boundary.
//! - Capture is event-driven with a 200 ms wait timeout so the stop flag is
//!   always noticed promptly and threads can never hang shutdown.
//! - While paused, samples are still drained from the WASAPI buffer (so it
//!   never overflows) but discarded before encoding.
//! - Output contract: mono f32 at [`OUT_RATE`] Hz, in chunks of a few tens of
//!   milliseconds, sent over a bounded channel. A stalled writer must not
//!   block the audio callback path, so sends are non-blocking and drops are
//!   counted instead.
//! - Any failure sends `Event::TrackError` and exits the thread; the sibling
//!   track keeps recording.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use rubato::{
    Async, FixedAsync, Indexing, Resampler, SincInterpolationParameters, SincInterpolationType,
    WindowFunction, audioadapter_buffers::direct::SequentialSliceOfVecs,
};
use wasapi::{DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat};

use crate::error::{Error, Result};
use crate::recorder::Event;
use crate::session::TrackKind;

/// Everything is normalized to mono 48 kHz before encoding: full speech
/// bandwidth, one channel, and Opus's native rate (no encoder-side resample).
pub const OUT_RATE: u32 = 48_000;

/// How long the event wait blocks before re-checking the stop flag.
const WAIT_TIMEOUT_MS: u32 = 200;

#[derive(Debug, Clone)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

/// Enumerate capture (mic) and render (system/loopback) devices.
/// Runs on a background thread: driver calls can occasionally block.
pub fn scan_devices() -> (Vec<DeviceInfo>, Vec<DeviceInfo>) {
    // COM is per-thread; without this the enumerator comes up empty.
    let hr = wasapi::initialize_mta();
    if hr.is_err() {
        return (Vec::new(), Vec::new());
    }
    fn list(direction: Direction) -> Vec<DeviceInfo> {
        let Ok(enumerator) = DeviceEnumerator::new() else { return Vec::new() };
        let default_id = enumerator
            .get_default_device(direction)
            .and_then(|d| d.get_id())
            .unwrap_or_default();
        let Ok(collection) = enumerator.get_device_collection(direction) else {
            return Vec::new()
        };
        let mut out = Vec::new();
        let Ok(count) = collection.get_nbr_devices() else { return out };
        for i in 0..count {
            let Ok(dev) = collection.get_device_at_index(i) else { continue };
            let Ok(id) = dev.get_id() else { continue };
            // Skip disabled/unplugged devices; loopback targets must be active.
            let name = dev
                .get_friendlyname()
                .unwrap_or_else(|_| "Unknown device".to_string());
            out.push(DeviceInfo {
                is_default: id == default_id,
                id,
                name,
            });
        }
        out
    }
    (list(Direction::Capture), list(Direction::Render))
}

/// Shared flags between the UI and one capture thread.
pub struct CaptureControl {
    pub stop: Arc<AtomicBool>,
    pub paused: Arc<AtomicBool>,
    /// Chunks dropped because the writer channel was full.
    pub dropped: Arc<AtomicU64>,
}

/// Entry point of a capture thread. Never panics; errors become events.
pub fn run_capture(
    kind: TrackKind,
    device_id: Option<String>,
    control: CaptureControl,
    tx: crossbeam_channel::Sender<Vec<f32>>,
    events: std::sync::mpsc::Sender<Event>,
) {
    match capture_inner(kind, device_id, &control, &tx, &events) {
        Ok(()) => {}
        Err(e) => {
            let _ = events.send(Event::TrackError(kind, e.to_string()));
        }
    }
    // Dropping `tx` here is what tells the writer thread to finalize the file.
}

fn capture_inner(
    kind: TrackKind,
    device_id: Option<String>,
    control: &CaptureControl,
    tx: &crossbeam_channel::Sender<Vec<f32>>,
    events: &std::sync::mpsc::Sender<Event>,
) -> Result<()> {
    // COM apartment for this thread. RPC_E_CHANGED_MODE (already STA) is fine.
    let hr = wasapi::initialize_mta();
    if hr.is_err() {
        return Err(Error::Device(format!("COM init failed: {hr:?}")));
    }

    let enumerator = DeviceEnumerator::new()?;
    let direction = match kind {
        TrackKind::Mic => Direction::Capture,
        // Loopback = capture from a render device; the crate sets
        // AUDCLNT_STREAMFLAGS_LOOPBACK automatically for this combination.
        TrackKind::System => Direction::Render,
    };
    let device = match &device_id {
        Some(id) => enumerator.get_device(id)?,
        None => enumerator.get_default_device(direction)?,
    };
    let device_name = device
        .get_friendlyname()
        .unwrap_or_else(|_| "Unknown device".to_string());

    let mut client = device.get_iaudioclient()?;
    let format = client.get_mixformat()?;
    let (def_period, min_period) = client.get_device_period()?;
    // ~20 ms buffer, never below what the driver supports.
    let buffer_hns = def_period.max(min_period).max(200_000);
    let mode = StreamMode::EventsShared {
        autoconvert: false,
        buffer_duration_hns: buffer_hns,
    };
    // Native mix format: always accepted in shared mode, no driver resample.
    client.initialize_client(&format, Direction::Capture, mode, None)?;

    let event = client.set_get_eventhandle()?;
    let _buffer_frames = client.get_buffer_size()?;
    let capture = client.get_audiocaptureclient()?;

    let in_rate = format.get_samplespersec();
    let channels = format.get_nchannels() as usize;
    let converter = SampleConverter::new(&format)?;

    client.start_stream()?;
    let _guard = StreamStopGuard(&client); // stop_stream on every exit path

    let _ = events.send(Event::TrackStarted(kind, device_name));

    let mut resampler = MonoResampler::new(in_rate as usize, OUT_RATE as usize)?;
    let mut byte_queue: VecDeque<u8> = VecDeque::with_capacity(1 << 16);
    let mut mono_pending: Vec<f32> = Vec::with_capacity(8192);
    let mut interleaved: Vec<f32> = Vec::with_capacity(8192);

    loop {
        if control.stop.load(Ordering::Relaxed) {
            break;
        }
        match event.wait_for_event(WAIT_TIMEOUT_MS) {
            Ok(()) => {}
            Err(wasapi::WasapiError::EventTimeout) => continue, // re-check stop flag
            Err(e) => return Err(Error::Wasapi(e)),
        }

        capture.read_from_device_to_deque(&mut byte_queue)?;

        // Bytes -> interleaved f32 -> mono.
        converter.convert_into(&mut byte_queue, channels, &mut interleaved);
        let mono = downmix_into(&interleaved, channels);
        mono_pending.extend_from_slice(&mono);

        if control.paused.load(Ordering::Relaxed) {
            // Keep draining the device but drop the audio; also drop whatever
            // was mid-accumulation so resume starts on a clean boundary.
            mono_pending.clear();
            continue;
        }

        // Resample + send complete chunks.
        let mut out: Vec<f32> = Vec::with_capacity(mono_pending.len() * 2);
        resampler.process_complete(&mut mono_pending, &mut out)?;
        if out.is_empty() {
            continue;
        }
        match tx.try_send(out) {
            Ok(()) => {}
            Err(crossbeam_channel::TrySendError::Full(_)) => {
                control.dropped.fetch_add(1, Ordering::Relaxed);
            }
            Err(crossbeam_channel::TrySendError::Disconnected(_)) => break,
        }
    }

    // Flush the resampler tail so the file ends where the audio ended.
    if !control.paused.load(Ordering::Relaxed) {
        let mut tail: Vec<f32> = Vec::new();
        resampler.flush(&mut mono_pending, &mut tail)?;
        if !tail.is_empty() {
            let _ = tx.try_send(tail);
        }
    }
    Ok(())
}

/// Stops the WASAPI stream on drop, covering error returns and panics alike.
struct StreamStopGuard<'a>(&'a wasapi::AudioClient);
impl Drop for StreamStopGuard<'_> {
    fn drop(&mut self) {
        let _ = self.0.stop_stream();
    }
}

/// Converts raw device bytes of one frame layout into f32 samples.
#[derive(Debug, Clone, Copy)]
enum SampleConverter {
    Float32,
    Int16,
    Int24,
    Int32,
    UInt8,
}

impl SampleConverter {
    fn new(format: &WaveFormat) -> Result<Self> {
        let bits = format.get_bitspersample();
        let sample_type = format.get_subformat()?;
        match (sample_type, bits) {
            (SampleType::Float, 32) => Ok(Self::Float32),
            (SampleType::Int, 16) => Ok(Self::Int16),
            (SampleType::Int, 24) => Ok(Self::Int24),
            (SampleType::Int, 32) => Ok(Self::Int32),
            (SampleType::Int, 8) => Ok(Self::UInt8),
            (t, b) => Err(Error::SampleFormat(format!("{t:?} {b} bits"))),
        }
    }

    fn bytes_per_sample(self) -> usize {
        match self {
            Self::Float32 | Self::Int32 => 4,
            Self::Int24 => 3,
            Self::Int16 => 2,
            Self::UInt8 => 1,
        }
    }

    /// Drain whole samples from `queue` into `out` (cleared first).
    fn convert_into(self, queue: &mut VecDeque<u8>, _channels: usize, out: &mut Vec<f32>) {
        out.clear();
        let width = self.bytes_per_sample();
        let usable = queue.len() - (queue.len() % width);
        let (a, b) = queue.as_slices();
        let mut bytes = Vec::with_capacity(usable);
        bytes.extend_from_slice(&a[..a.len().min(usable)]);
        if bytes.len() < usable {
            bytes.extend_from_slice(&b[..usable - bytes.len()]);
        }
        queue.drain(..usable);

        out.reserve(usable / width);
        for chunk in bytes.chunks_exact(width) {
            let s = match self {
                Self::Float32 => f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]),
                Self::Int32 => {
                    i32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) as f32
                        / i32::MAX as f32
                }
                Self::Int24 => {
                    let v = ((chunk[2] as i32) << 16) | ((chunk[1] as i32) << 8) | chunk[0] as i32;
                    let v = if v & 0x80_0000 != 0 { v | !0xFF_FFFF } else { v };
                    v as f32 / 8_388_608.0
                }
                Self::Int16 => i16::from_le_bytes([chunk[0], chunk[1]]) as f32 / 32_768.0,
                Self::UInt8 => (chunk[0] as f32 - 128.0) / 128.0,
            };
            // Guard against NaN/inf from a misbehaving driver reaching the encoder.
            out.push(if s.is_finite() { s.clamp(-1.0, 1.0) } else { 0.0 });
        }
    }
}

/// Average all channels into one. Returns a borrow when already mono.
fn downmix_into(interleaved: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return interleaved.to_vec();
    }
    interleaved
        .chunks_exact(channels)
        .map(|frame| frame.iter().sum::<f32>() / channels as f32)
        .collect()
}

/// Mono resampler to [`OUT_RATE`]. A no-op passthrough when the device already
/// runs at 48 kHz (the common case), so the hot path costs nothing.
pub(crate) struct MonoResampler {
    inner: Option<Async<f32>>,
    chunk: usize,
}

impl MonoResampler {
    pub(crate) fn new(in_rate: usize, out_rate: usize) -> Result<Self> {
        if in_rate == out_rate {
            return Ok(Self { inner: None, chunk: 0 });
        }
        let params = SincInterpolationParameters {
            sinc_len: 128,
            f_cutoff: Some(0.95),
            interpolation: SincInterpolationType::Cubic,
            oversampling_factor: 128,
            window: WindowFunction::BlackmanHarris2,
        };
        let chunk = 1024;
        let inner = Async::<f32>::new_sinc(
            out_rate as f64 / in_rate as f64,
            1.0,
            &params,
            chunk,
            1,
            FixedAsync::Input,
        )
        .map_err(|e| Error::Resample(e.to_string()))?;
        Ok(Self { inner: Some(inner), chunk })
    }

    /// Resample every complete chunk available in `pending`, draining them.
    pub(crate) fn process_complete(&mut self, pending: &mut Vec<f32>, out: &mut Vec<f32>) -> Result<()> {
        let Some(rs) = &mut self.inner else {
            out.append(pending);
            return Ok(());
        };
        while pending.len() >= self.chunk {
            let tail = pending.split_off(self.chunk);
            let chunk = std::mem::replace(pending, tail);
            let bufs = [chunk];
            let adapter = SequentialSliceOfVecs::new(&bufs, 1, self.chunk)
                .map_err(|e| Error::Resample(e.to_string()))?;
            let resampled = rs.process(&adapter, None)?;
            out.extend_from_slice(&resampled.take_data());
        }
        Ok(())
    }

    /// Bulk-process a whole buffer in one call (O(n); used by imports —
    /// `process_complete` is for small realtime chunks only).
    pub(crate) fn process_all(&mut self, input: &[f32]) -> Result<Vec<f32>> {
        let Some(rs) = &mut self.inner else {
            return Ok(input.to_vec());
        };
        let mut out = Vec::with_capacity(input.len() * 3 + 4096);
        let mut pos = 0;
        while input.len() - pos >= self.chunk {
            let bufs = [input[pos..pos + self.chunk].to_vec()];
            let adapter = SequentialSliceOfVecs::new(&bufs, 1, self.chunk)
                .map_err(|e| Error::Resample(e.to_string()))?;
            let resampled = rs.process(&adapter, None)?;
            out.extend_from_slice(&resampled.take_data());
            pos += self.chunk;
        }
        if pos < input.len() {
            let frames = input.len() - pos;
            let bufs = [input[pos..].to_vec()];
            let adapter = SequentialSliceOfVecs::new(&bufs, 1, frames)
                .map_err(|e| Error::Resample(e.to_string()))?;
            let indexing = Indexing {
                input_offset: 0,
                output_offset: 0,
                partial_len: Some(frames),
                active_channels_mask: None,
            };
            let resampled = rs.process(&adapter, Some(&indexing))?;
            out.extend_from_slice(&resampled.take_data());
        }
        Ok(out)
    }

    /// Push whatever is left through the resampler (end of stream).
    pub(crate) fn flush(&mut self, pending: &mut Vec<f32>, out: &mut Vec<f32>) -> Result<()> {
        let Some(rs) = &mut self.inner else {
            out.append(pending);
            return Ok(());
        };
        if pending.is_empty() {
            return Ok(());
        }
        let frames = pending.len();
        let chunk = std::mem::take(pending);
        let bufs = [chunk];
        let adapter = SequentialSliceOfVecs::new(&bufs, 1, frames)
            .map_err(|e| Error::Resample(e.to_string()))?;
        let indexing = Indexing {
            input_offset: 0,
            output_offset: 0,
            partial_len: Some(frames),
            active_channels_mask: None,
        };
        let resampled = rs.process(&adapter, Some(&indexing))?;
        out.extend_from_slice(&resampled.take_data());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(bits: u16, float: bool, channels: u16, rate: u32) -> WaveFormat {
        WaveFormat::new(
            bits as usize,
            bits as usize,
            if float { SampleType::Float } else { SampleType::Int },
            rate as usize,
            channels as usize,
            None,
        )
    }

    #[test]
    fn convert_f32_stereo_downmix() {
        let conv = SampleConverter::new(&fmt(32, true, 2, 48_000)).unwrap();
        let mut q: VecDeque<u8> = VecDeque::new();
        for s in [0.5f32, -0.5, 0.25, 0.25, 1.0, 1.0] {
            q.extend(s.to_le_bytes());
        }
        let mut out = Vec::new();
        conv.convert_into(&mut q, 2, &mut out);
        assert!(q.is_empty());
        assert_eq!(out, vec![0.5, -0.5, 0.25, 0.25, 1.0, 1.0]);
        let mono = downmix_into(&out, 2);
        assert_eq!(mono, vec![0.0, 0.25, 1.0]);
    }

    #[test]
    fn convert_i16_and_i24() {
        let conv = SampleConverter::new(&fmt(16, false, 1, 48_000)).unwrap();
        let mut q: VecDeque<u8> = VecDeque::new();
        q.extend(i16::MAX.to_le_bytes());
        q.extend(i16::MIN.to_le_bytes());
        let mut out = Vec::new();
        conv.convert_into(&mut q, 1, &mut out);
        assert!((out[0] - 1.0).abs() < 1e-3);
        assert!((out[1] + 1.0).abs() < 1e-3);

        let conv = SampleConverter::new(&fmt(24, false, 1, 48_000)).unwrap();
        let mut q: VecDeque<u8> = VecDeque::new();
        q.extend([0xFF, 0xFF, 0x7F]); // max positive 24-bit
        q.extend([0x00, 0x00, 0x80]); // max negative 24-bit
        let mut out = Vec::new();
        conv.convert_into(&mut q, 1, &mut out);
        assert!((out[0] - 1.0).abs() < 1e-2, "got {}", out[0]);
        assert!((out[1] + 1.0).abs() < 1e-2, "got {}", out[1]);
    }

    #[test]
    fn convert_clamps_garbage() {
        let conv = SampleConverter::new(&fmt(32, true, 1, 48_000)).unwrap();
        let mut q: VecDeque<u8> = VecDeque::new();
        q.extend(f32::NAN.to_le_bytes());
        q.extend(9.0f32.to_le_bytes());
        let mut out = Vec::new();
        conv.convert_into(&mut q, 1, &mut out);
        assert_eq!(out, vec![0.0, 1.0]);
    }

    #[test]
    fn resampler_passthrough_at_48k() {
        let mut rs = MonoResampler::new(48_000, 48_000).unwrap();
        let mut pending = vec![0.1, 0.2, 0.3];
        let mut out = Vec::new();
        rs.process_complete(&mut pending, &mut out).unwrap();
        assert_eq!(out, vec![0.1, 0.2, 0.3]);
        assert!(pending.is_empty());
    }

    #[test]
    fn resampler_44k1_to_48k_ratio() {
        let mut rs = MonoResampler::new(44_100, 48_000).unwrap();
        // 3 s of a 440 Hz sine at 44.1 kHz.
        let input: Vec<f32> = (0..44_100 * 3)
            .map(|i| (i as f32 * 440.0 * 2.0 * std::f32::consts::PI / 44_100.0).sin() * 0.5)
            .collect();
        let mut pending = input;
        let mut out = Vec::new();
        rs.process_complete(&mut pending, &mut out).unwrap();
        rs.flush(&mut pending, &mut out).unwrap();
        let expected = 48_000 * 3;
        let err = (out.len() as i64 - expected as i64).abs();
        assert!(err < 1_500, "got {} samples, expected ~{expected}", out.len());
        // Signal must survive: peak stays near 0.5 (no silence/garbage).
        let peak = out.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
        assert!(peak > 0.4 && peak <= 0.55, "peak {peak}");
    }
}
