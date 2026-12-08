

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod diarize;
mod motion;
mod humantime;
mod i18n;
mod install;
mod proc;
mod error;
mod recorder;
mod search;
mod session;
mod settings;
mod setup;
mod summarize;
mod transcribe;
mod transcript;
mod ui_theme;
mod vibe;
mod voices;
mod writer;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use recorder::{Event, Recorder, State};

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let root = arg_value(&args, "--dir").map(PathBuf::from).unwrap_or_else(|| {
        let base =
            std::env::var("APPDATA").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("."));
        base.join("notes").join("recordings")
    });
    std::fs::create_dir_all(&root).ok();

    if args.iter().any(|a| a == "--list-devices") {
        let (mics, systems) = audio::scan_devices();
        println!("capture (microphones):");
        for d in &mics {
            println!("  {} {}", if d.is_default { "*" } else { " " }, d.name);
        }
        println!("render (loopback targets):");
        for d in &systems {
            println!("  {} {}", if d.is_default { "*" } else { " " }, d.name);
        }
        return Ok(());
    }

    if let Some(pos) = args.iter().position(|a| a == "--transcribe") {
        let Some(dir) = args.get(pos + 1) else {
            eprintln!("usage: WettekNotes --transcribe <session-dir> [--model NAME] [--language CODE] [--no-diarize]");
            std::process::exit(2);
        };
        let opts = transcribe::TranscribeOptions {
            model: arg_value(&args, "--model").unwrap_or_else(|| "small".into()),
            language: arg_value(&args, "--language"),
            ..Default::default()
        };
        let mut log = |l: String| eprintln!("[transcribe] {l}");
        let diarize_enabled = !args.iter().any(|a| a == "--no-diarize");
        return match transcribe::transcribe_session_auto(std::path::Path::new(dir), &opts, diarize_enabled, &mut log) {
            Ok((md, _)) => {
                println!("transcript: {}", md.display());
                Ok(())
            }
            Err(e) => {
                eprintln!("transcription failed: {e}");
                std::process::exit(1);
            }
        };
    }

    if let Some(pos) = args.iter().position(|a| a == "--voices" || a == "voices") {
        voices_cli(&args, pos); return Ok(());
    }

    if let Some(pos) = args.iter().position(|a| a == "--summarize") {
        let Some(dir) = args.get(pos + 1) else {
            eprintln!("usage: WettekNotes --summarize <session-dir>");
            std::process::exit(2);
        };
        let st = settings::Settings::load();
        let mut log = |l: String| eprintln!("[summarize] {l}");
        return match summarize::summarize_session(std::path::Path::new(dir), &st, &mut log) {
            Ok(p) => {
                println!("summary: {}", p.display());
                Ok(())
            }
            Err(e) => {
                eprintln!("summarize failed: {e}");
                std::process::exit(1);
            }
        };
    }

    if let Some(pos) = args.iter().position(|a| a == "--import-vibe") {
        let src = args.get(pos + 1).map(PathBuf::from).unwrap_or_else(default_vibe_root);
        let mut log = |l: String| println!("[import] {l}");
        let dirs = vibe::scan_vibe_root(&src);
        println!("[import] {} vibe session(s) in {}", dirs.len(), src.display());
        let (mut imported, mut skipped, mut failed) = (0, 0, 0);
        for d in &dirs {
            match vibe::import_session(d, &root, &mut log) {
                Ok(Some(_)) => imported += 1,
                Ok(None) => skipped += 1,
                Err(e) => {
                    eprintln!("[import] FAILED {}: {e}", d.display());
                    failed += 1;
                }
            }
        }
        println!("[import] done: {imported} imported, {skipped} skipped, {failed} failed");
        std::process::exit(if failed > 0 { 1 } else { 0 });
    }

    if let Some(pos) = args.iter().position(|a| a == "--selftest") {
        let secs = args
            .get(pos + 1)
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(5);
        let code = selftest(&root, secs);
        std::process::exit(code);
    }

    let options = eframe::NativeOptions {
        viewport: egui_viewport(),
        ..Default::default()
    };
    eframe::run_native(
        "Notes",
        options,
        Box::new(move |cc| {
            ui_theme::apply(&cc.egui_ctx);
            Ok(Box::new(app::WettekApp::new(root)))
        }),
    )
}

/// Primary-monitor work area in logical points (physical px / system DPI).
pub(crate) fn work_area_logical() -> Option<(f32, f32, f32, f32)> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETWORKAREA, SystemParametersInfoW};
        let mut rc: RECT = unsafe { std::mem::zeroed() };
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                &mut rc as *mut RECT as *mut core::ffi::c_void,
                0,
            )
        };
        if ok == 0 {
            return None;
        }
        let s = dpi_scale();
        Some((
            rc.left as f32 / s,
            rc.top as f32 / s,
            rc.right as f32 / s,
            rc.bottom as f32 / s,
        ))
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[cfg(windows)]
fn dpi_scale() -> f32 {
    use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
    let dpi = unsafe { GetDpiForSystem() };
    if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 }
}

/// Optical centering per proportional-layout-system: horizontally centered,
/// top edge on the 38.2% vertical axis of the work area.
pub(crate) fn centered_position(w: f32, h: f32) -> Option<[f32; 2]> {
    let (l, t, r, b) = work_area_logical()?;
    Some([l + (r - l - w) * 0.5, t + (b - t - h) * 0.382])
}

/// Phi window init: the 440dp width is the utility form factor (documented
/// exception in DESIGN.md); height follows the 1.618 aspect, capped at 85%
/// of the work-area height. Restored sessions override via eframe
/// persistence; off-screen restores are re-clamped in the first frame.
/// Window/taskbar icon drawn in code: dark square + accent waveform bars.
fn app_icon() -> eframe::egui::IconData {
    const S: usize = 64;
    let mut rgba = vec![0u8; S * S * 4];
    for px in rgba.chunks_exact_mut(4) {
        px.copy_from_slice(&[0x1C, 0x1C, 0x1E, 0xFF]);
    }
    let (ax, ay) = (46.0f32, 10.0f32);
    let (bx, by) = (18.0f32, 38.0f32);
    let (dx, dy) = (bx - ax, by - ay);
    let len2 = dx * dx + dy * dy;
    for y in 0..S {
        for x in 0..S {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let t = ((px - ax) * dx + (py - ay) * dy) / len2;
            let tc = t.clamp(0.0, 1.0);
            let (cx, cy) = (ax + dx * tc, ay + dy * tc);
            let dist = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
            let half_w = if tc > 0.75 { 4.5 * (1.0 - (tc - 0.75) / 0.25) } else { 4.5 };
            let i = (y * S + x) * 4;
            if (0.0..=1.0).contains(&t) && dist <= half_w {
                let col: [u8; 4] = if tc > 0.85 {
                    [0xE8, 0xE8, 0xED, 0xFF]
                } else {
                    [0x0A, 0x84, 0xFF, 0xFF]
                };
                rgba[i..i + 4].copy_from_slice(&col);
            }
            if (50..54).contains(&y) && (14..50).contains(&x) {
                rgba[i..i + 4].copy_from_slice(&[0x40, 0x9C, 0xFF, 0xFF]);
            }
        }
    }
    eframe::egui::IconData { rgba, width: S as u32, height: S as u32 }
}

fn egui_viewport() -> eframe::egui::ViewportBuilder {
    const W: f32 = 440.0;
    let height = match work_area_logical() {
        Some((_, t, _, b)) => (W * 1.618).min((b - t) * 0.85),
        None => 620.0,
    };
    let mut vb = eframe::egui::ViewportBuilder::default()
        .with_inner_size([W, height])
        .with_min_inner_size([380.0, 460.0])
        .with_title("Notes")
        .with_icon(std::sync::Arc::new(app_icon()));
    if let Some(p) = centered_position(W, height) {
        vb = vb.with_position(p);
    }
    vb
}


/// voices add <name> <audio> | voices list | voices remove <name>
fn voices_cli(args: &[String], pos: usize) {
    let mut store = voices::VoiceStore::load();
    match args.get(pos + 1).map(|s| s.as_str()) {
        Some("add") => {
            let (Some(name), Some(audio)) = (args.get(pos + 2), args.get(pos + 3)) else {
                eprintln!("usage: WettekNotes voices add <name> <audio-file>");
                std::process::exit(2);
            };
            let Some(models) = diarize::find_models_dir() else {
                eprintln!("diarization models missing: run tools/get-models.ps1");
                std::process::exit(1);
            };
            let work = std::env::temp_dir().join(format!("wettek-voice-{}", std::process::id()));
            std::fs::create_dir_all(&work).ok();
            let samples = match transcribe::decode_to_16k(std::path::Path::new(audio), &work) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("decode failed: {e}");
                    std::process::exit(1);
                }
            };
            let mut d = match diarize::Diarizer::load(&models) {
                Ok(d) => d,
                Err(e) => {
                    eprintln!("model load failed: {e}");
                    std::process::exit(1);
                }
            };
            match d.embed_samples(&samples) {
                Ok(emb) => {
                    store.enroll(name, emb);
                    if let Err(e) = store.save() {
                        eprintln!("save failed: {e}");
                        std::process::exit(1);
                    }
                    println!("enrolled '{name}' ({} voices total)", store.voices.len());
                }
                Err(e) => {
                    eprintln!("embed failed: {e}");
                    std::process::exit(1);
                }
            }
            let _ = std::fs::remove_dir_all(&work);
        }
        Some("list") => {
            if store.voices.is_empty() {
                println!("no enrolled voices");
            }
            for v in &store.voices {
                println!("{} ({} samples, {})", v.name, v.samples, v.created_at.get(..10).unwrap_or(""));
            }
        }
        Some("remove") => {
            let Some(name) = args.get(pos + 2) else {
                eprintln!("usage: WettekNotes voices remove <name>");
                std::process::exit(2);
            };
            if store.remove(name) {
                store.save().ok();
                println!("removed '{name}'");
            } else {
                eprintln!("voice '{name}' not found");
                std::process::exit(1);
            }
        }
        _ => {
            eprintln!("usage: WettekNotes voices <add <name> <audio> | list | remove <name>>");
            std::process::exit(2);
        }
    }
}

/// Default Vibe data root on this machine: %USERPROFILE%\vibe.
fn default_vibe_root() -> PathBuf {
    std::env::var("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("vibe")
}

fn arg_value(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

/// Headless end-to-end check: record both tracks for `secs` seconds, then
/// finalize and report. Exercises the exact same code paths as the GUI.
fn selftest(root: &PathBuf, secs: u64) -> i32 {
    println!("[selftest] recordings root: {}", root.display());
    let mut rec = Recorder::new();
    rec.scan_devices_async();

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut devices_seen = false;
    while Instant::now() < deadline && !devices_seen {
        for ev in rec.poll() {
            if let Event::DevicesScanned { mics, systems } = ev {
                println!("[selftest] mics: {}", mics.len());
                for m in &mics {
                    println!("    {} {}", if m.is_default { "*" } else { " " }, m.name);
                }
                println!("[selftest] render devices: {}", systems.len());
                for s in &systems {
                    println!("    {} {}", if s.is_default { "*" } else { " " }, s.name);
                }
                devices_seen = true;
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    if let Err(e) = rec.start(root, None, None) {
        eprintln!("[selftest] FAILED to start: {e}");
        return 1;
    }

    let pause_plan = if secs >= 4 {
        Some((Duration::from_secs_f64(secs as f64 * 0.4), Duration::from_millis(1500)))
    } else {
        None
    };
    println!("[selftest] recording {secs}s… (pause plan: {pause_plan:?})");

    let start = Instant::now();
    let mut peaks = std::collections::HashMap::new();
    let mut started = std::collections::HashMap::new();
    let mut errors = Vec::new();
    let mut stopped = false;

    while start.elapsed() < Duration::from_secs(secs) || !stopped {
        for ev in rec.poll() {
            match ev {
                Event::TrackStarted(kind, dev) => {
                    println!("[selftest] {kind:?} started: {dev}");
                    started.insert(kind, dev);
                }
                Event::TrackError(kind, msg) => {
                    eprintln!("[selftest] {kind:?} ERROR: {msg}");
                    errors.push(msg);
                }
                Event::Level(kind, peak) => {
                    let e = peaks.entry(kind).or_insert(0.0f32);
                    *e = e.max(peak);
                }
                Event::Error(msg) => eprintln!("[selftest] session error: {msg}"),
                Event::Stopped => stopped = true,
                _ => {}
            }
        }
        if let Some((at, hold)) = pause_plan {
            let elapsed = start.elapsed();
            if elapsed >= at && elapsed < at + hold && !rec.is_paused() {
                rec.set_paused(true);
                println!("[selftest] paused at {:.1}s", elapsed.as_secs_f64());
            } else if elapsed >= at + hold && rec.is_paused() {
                rec.set_paused(false);
                println!("[selftest] resumed at {:.1}s", elapsed.as_secs_f64());
            }
        }
        if start.elapsed() >= Duration::from_secs(secs) && matches!(rec.state(), State::Recording { .. }) {
            rec.stop();
            println!("[selftest] stopping…");
        }
        if start.elapsed() > Duration::from_secs(secs + 15) {
            eprintln!("[selftest] TIMEOUT waiting for finalize");
            return 2;
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    let dir = rec.session_dir().cloned();
    rec.shutdown();

    println!("[selftest] results:");
    let mut ok = errors.is_empty() && started.len() == 2;
    for (kind, dev) in &started {
        let peak = peaks.get(kind).copied().unwrap_or(0.0);
        println!("  {kind:?} ({dev}): peak level {peak:.3}");
    }
    if let Some(dir) = dir {
        for kind in session::TrackKind::ALL {
            let p = dir.join(kind.file_name());
            match std::fs::metadata(&p) {
                Ok(m) => println!("  {} -> {} bytes", p.display(), m.len()),
                Err(_) => {
                    eprintln!("  MISSING: {}", p.display());
                    ok = false;
                }
            }
        }
        match std::fs::read_to_string(dir.join("meta.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<session::SessionMeta>(&s).ok())
        {
            Some(meta) => {
                println!(
                    "  meta: {} tracks, paused {:.1}s, durations {:?}",
                    meta.tracks.len(),
                    meta.paused_s,
                    meta.tracks.iter().map(|(k, t)| (*k, t.duration_s)).collect::<Vec<_>>()
                );
                if pause_plan.is_some() {

                    let expected = secs as f64 - 1.5;
                    for (_, t) in &meta.tracks {
                        if (t.duration_s - expected).abs() > 1.0 {
                            eprintln!(
                                "  BAD DURATION: {:.2}s, expected ~{expected:.1}s (pause not excluded?)",
                                t.duration_s
                            );
                            ok = false;
                        }
                    }
                    if meta.paused_s < 1.0 {
                        eprintln!("  BAD PAUSE ACCOUNTING: paused_s={:.2}", meta.paused_s);
                        ok = false;
                    }
                }
            }
            None => {
                eprintln!("  MISSING/corrupt meta.json");
                ok = false;
            }
        }
    }
    println!("[selftest] {}", if ok { "OK" } else { "FAILED" });
    if ok { 0 } else { 1 }
}
