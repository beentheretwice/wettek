//! Encoder/writer thread: mono f32 chunks in, `.opus` (Ogg Opus) file out.
//!
//! One writer per track. It owns the encoder, the Ogg muxer and the file, so
//! encoding cost and disk I/O never touch the audio callback path. The thread
//! ends when the capture side drops its sender; it then flushes the last
//! partial frame, writes the end-of-stream page (making the file a valid,
//! seekable Ogg Opus stream) and reports `TrackFinished` with real stats.
//!
//! Format choice: 48 kHz mono Opus, constrained VBR. Opus is the most
//! disk-efficient high-quality speech codec that every transcription tool
//! (whisper.cpp, faster-whisper, Vibe, ffmpeg) reads natively: ~14 MB/hour at
//! 32 kbps versus ~350 MB/hour for 48 kHz/16-bit PCM, at transparent quality
//! for speech.

use std::fs;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use opus_pure::{
    Application, MAX_PACKET_BYTES, OggOpusWriter, OpusEncoder, OpusHead, RateControl, Signal,
};

use crate::audio::OUT_RATE;
use crate::error::Result;
use crate::recorder::Event;
use crate::session::{TrackKind, TrackMeta};

/// Opus frame duration: 20 ms is the sweet spot for speech quality/bitrate.
const FRAME_SAMPLES: usize = (OUT_RATE as usize) / 50; // 960
/// Ask the muxer to flush pages early (~0.3-0.7 s of audio): a crash then
/// loses well under a second instead of a full default-sized page.
const PAGE_TARGET_BYTES: usize = 2048;

fn encoder_settings(kind: TrackKind) -> (Application, i32, Signal) {
    match kind {
        // Speech-optimized: SILK-leaning mode decisions, narrower excursions.
        TrackKind::Mic => (Application::Voip, 32_000, Signal::Voice),
        // System audio may carry music or shared video: keep full bandwidth.
        TrackKind::System => (Application::Audio, 48_000, Signal::Music),
    }
}

pub fn run_writer(
    kind: TrackKind,
    path: PathBuf,
    device: String,
    rx: crossbeam_channel::Receiver<Vec<f32>>,
    events: std::sync::mpsc::Sender<Event>,
    dropped: Arc<AtomicU64>,
    session_start: std::time::Instant,
) {
    let meta = match write_loop(kind, &path, &rx, &events, session_start) {
        Ok((duration_s, bitrate, start_offset_ms)) => {
            let bytes = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            TrackMeta {
                file: kind.file_name().to_string(),
                device,
                duration_s,
                bytes,
                sample_rate: OUT_RATE,
                bitrate_bps: bitrate,
                dropped_chunks: dropped.load(Ordering::Relaxed),
                start_offset_ms,
            }
        }
        Err(e) => {
            let _ = events.send(Event::TrackError(kind, e.to_string()));
            // Best effort: the file is still valid up to the last flushed page.
            let bytes = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            TrackMeta {
                file: kind.file_name().to_string(),
                device,
                duration_s: 0.0,
                bytes,
                sample_rate: OUT_RATE,
                bitrate_bps: 0,
                dropped_chunks: dropped.load(Ordering::Relaxed),
                start_offset_ms: 0,
            }
        }
    };
    let _ = events.send(Event::TrackFinished(kind, meta));
}

fn write_loop(
    kind: TrackKind,
    path: &PathBuf,
    rx: &crossbeam_channel::Receiver<Vec<f32>>,
    events: &std::sync::mpsc::Sender<Event>,
    session_start: std::time::Instant,
) -> Result<(f64, i32, u64)> {
    let (application, bitrate, signal) = encoder_settings(kind);
    let mut encoder = OpusEncoder::new(OUT_RATE as i32, 1, application)?;
    encoder.bitrate_bps = bitrate;
    encoder.complexity = 10; // mono 48 kHz is cheap; take the quality
    encoder.rate_control = RateControl::ConstrainedVbr;
    encoder.signal_type = Some(signal);

    let head = OpusHead::for_encoder(&encoder, OUT_RATE);
    let file = fs::File::create(path)?;
    let mut ogg = OggOpusWriter::new(BufWriter::new(file), head)?;
    ogg.set_page_target(PAGE_TARGET_BYTES);

    let mut packet = vec![0u8; MAX_PACKET_BYTES];
    let mut pending: Vec<f32> = Vec::with_capacity(FRAME_SAMPLES * 8);
    let mut written_samples: u64 = 0;
    let mut approx_bytes: u64 = 0;
    let mut last_progress = Instant::now();
    let mut last_level = Instant::now();

    let mut first_chunk_ms: Option<u64> = None;

    // `recv` blocks; the channel disconnects when capture exits -> finalize.
    while let Ok(chunk) = rx.recv() {
        if first_chunk_ms.is_none() {
            first_chunk_ms = Some(session_start.elapsed().as_millis() as u64);
        }
        // Live input level for the UI, ~15 Hz.
        if last_level.elapsed() >= Duration::from_millis(66) {
            let peak = chunk.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
            let _ = events.send(Event::Level(kind, peak));
            last_level = Instant::now();
        }

        pending.extend_from_slice(&chunk);
        while pending.len() >= FRAME_SAMPLES {
            let rest = pending.split_off(FRAME_SAMPLES);
            let frame = std::mem::replace(&mut pending, rest);
            encode_frame(&mut encoder, &mut ogg, &frame, &mut packet)?;
            written_samples += FRAME_SAMPLES as u64;
            approx_bytes += packet_len_estimate(&packet) as u64;
        }

        if last_progress.elapsed() >= Duration::from_millis(500) {
            let secs = written_samples as f64 / OUT_RATE as f64;
            let _ = events.send(Event::Progress(kind, secs, approx_bytes));
            last_progress = Instant::now();
        }
    }

    // Final partial frame: zero-pad to one full frame (<= 20 ms of silence).
    if !pending.is_empty() {
        pending.resize(FRAME_SAMPLES, 0.0);
        encode_frame(&mut encoder, &mut ogg, &pending, &mut packet)?;
        pending.clear();
    }

    // End-of-stream page; without this the file is a truncated stream.
    let mut sink = ogg.finish()?;
    sink.flush()?;

    let duration_s = written_samples as f64 / OUT_RATE as f64;
    Ok((duration_s, bitrate, first_chunk_ms.unwrap_or(0)))
}

/// Sample rates Opus accepts natively (no resampling needed on import).
pub const OPUS_RATES: [u32; 5] = [8_000, 12_000, 16_000, 24_000, 48_000];

/// One-shot encode of mono f32 samples into an Ogg Opus file at `rate`
/// (must be one of OPUS_RATES). Used by imports. Returns (duration_s, bytes).
pub fn encode_samples_at(
    kind: TrackKind,
    path: &std::path::Path,
    samples: &[f32],
    rate: u32,
) -> Result<(f64, u64)> {
    if !OPUS_RATES.contains(&rate) {
        return Err(crate::error::Error::Device(format!("unsupported opus rate {rate}")));
    }
    let frame_samples = (rate as usize) / 50; // 20 ms
    let (application, bitrate, signal) = encoder_settings(kind);
    let mut encoder = OpusEncoder::new(rate as i32, 1, application)?;
    encoder.bitrate_bps = bitrate;
    encoder.complexity = 10;
    encoder.rate_control = RateControl::ConstrainedVbr;
    encoder.signal_type = Some(signal);

    let head = OpusHead::for_encoder(&encoder, rate);
    let file = fs::File::create(path)?;
    let mut ogg = OggOpusWriter::new(BufWriter::new(file), head)?;
    ogg.set_page_target(PAGE_TARGET_BYTES);

    let mut packet = vec![0u8; MAX_PACKET_BYTES];
    let mut written: u64 = 0;
    for frame in samples.chunks_exact(frame_samples) {
        encode_frame_n(&mut encoder, &mut ogg, frame, &mut packet)?;
        written += frame_samples as u64;
    }
    let rem = samples.len() % frame_samples;
    if rem > 0 {
        let mut tail = samples[samples.len() - rem..].to_vec();
        tail.resize(frame_samples, 0.0);
        encode_frame_n(&mut encoder, &mut ogg, &tail, &mut packet)?;
    }
    let mut sink = ogg.finish()?;
    sink.flush()?;
    let bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    Ok((written as f64 / rate as f64, bytes))
}

fn encode_frame_n(
    encoder: &mut OpusEncoder,
    ogg: &mut OggOpusWriter<BufWriter<fs::File>>,
    frame: &[f32],
    packet: &mut [u8],
) -> Result<()> {
    let n = encoder.encode(frame, frame.len(), packet)?;
    ogg.write_packet(&packet[..n])?;
    Ok(())
}

fn encode_frame(
    encoder: &mut OpusEncoder,
    ogg: &mut OggOpusWriter<BufWriter<fs::File>>,
    frame: &[f32],
    packet: &mut [u8],
) -> Result<()> {
    debug_assert_eq!(frame.len(), FRAME_SAMPLES);
    let n = encoder.encode(frame, FRAME_SAMPLES, packet)?;
    ogg.write_packet(&packet[..n])?;
    Ok(())
}

/// The packet buffer is reused; encoded length isn't returned to the caller of
/// `write_packet`, so estimate conservatively for the live size readout.
/// Real sizes come from `fs::metadata` at finish time.
fn packet_len_estimate(_packet: &[u8]) -> usize {
    // 32-48 kbps at 50 packets/s -> 80-120 B/packet; use 100 B as the average.
    100
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    /// Full pipeline: chunks in -> valid Ogg Opus out, decodable by opus-pure
    /// itself, with ~1 s of audio and sane metadata.
    #[test]
    fn writer_produces_decodable_ogg() {
        let dir = std::env::temp_dir().join(format!("wettek-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("mic.opus");

        let (tx, rx) = crossbeam_channel::bounded::<Vec<f32>>(8);
        let (etx, erx) = mpsc::channel::<Event>();
        let dropped = Arc::new(AtomicU64::new(0));
        let path2 = path.clone();
        let t0 = std::time::Instant::now();
        std::thread::sleep(std::time::Duration::from_millis(120)); // fake init delay
        let handle = std::thread::spawn(move || {
            run_writer(TrackKind::Mic, path2, "test-mic".into(), rx, etx, dropped, t0);
        });

        // 1 s of 440 Hz sine at 48 kHz, in 100 ms chunks.
        let samples: Vec<f32> = (0..48_000)
            .map(|i| (i as f32 * 440.0 * 2.0 * std::f32::consts::PI / 48_000.0).sin() * 0.4)
            .collect();
        for chunk in samples.chunks(4_800) {
            tx.send(chunk.to_vec()).unwrap();
        }
        drop(tx); // capture ended -> writer finalizes
        handle.join().unwrap();

        // Collect the TrackFinished meta.
        let mut meta = None;
        while let Ok(ev) = erx.try_recv() {
            if let Event::TrackFinished(TrackKind::Mic, m) = ev {
                meta = Some(m);
            }
        }
        let meta = meta.expect("no TrackFinished event");
        assert!((meta.duration_s - 1.0).abs() < 0.05, "duration {}", meta.duration_s);
        assert!(meta.bytes > 500, "file too small: {}", meta.bytes);
        assert!(
            meta.start_offset_ms >= 100,
            "offset {} should reflect pre-first-chunk delay",
            meta.start_offset_ms
        );

        // Decode it back.
        let file = fs::File::open(&path).unwrap();
        let mut reader = opus_pure::OggOpusReader::new(std::io::BufReader::new(file)).unwrap();
        let mut decoder = opus_pure::OpusDecoder::new(48_000, 1).unwrap();
        let mut decoded_total = 0usize;
        let mut buf = vec![0.0f32; opus_pure::MAX_PACKET_SAMPLES];
        while let Some(pkt) = reader.read_packet().unwrap() {
            let n = decoder.decode(&pkt.data, opus_pure::MAX_PACKET_SAMPLES, &mut buf).unwrap();
            decoded_total += n;
        }
        let decoded_secs = decoded_total as f64 / 48_000.0;
        assert!(
            (decoded_secs - 1.0).abs() < 0.15,
            "decoded {decoded_secs}s, expected ~1s"
        );

        fs::remove_dir_all(&dir).ok();
    }
}
