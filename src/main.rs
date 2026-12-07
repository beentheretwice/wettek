//! wettek — minimalist two-track meeting recorder (mic + system audio).
//!
//! Usage:
//!   wettek                  GUI
//!   wettek --selftest [s]   record N seconds (default 5) headless, print stats
//!   wettek --list-devices   print capture/render devices
//!   wettek --dir PATH       use PATH as the recordings root (default ./recordings)

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod diarize;
mod motion;
mod proc;
mod error;
mod recorder;
mod search;
mod session;
mod settings;
mod summarize;
mod transcribe;
mod transcript;
mod ui_theme;
mod vibe;
mod writer;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use recorder::{Event, Recorder, State};

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let root = arg_value(&args, "--dir")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("recordings"));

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
            eprintln!("usage: wettek --transcribe <session-dir> [--model NAME] [--language CODE] [--no-diarize]");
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


    if let Some(pos) = args.iter().position(|a| a == "--summarize") {
        let Some(dir) = args.get(pos + 1) else {
            eprintln!("usage: wettek --summarize <session-dir>");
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
        "wettek",
        options,
        Box::new(move |cc| {
            ui_theme::apply(&cc.egui_ctx);
            Ok(Box::new(app::WettekApp::new(root)))
        }),
    )
}

fn egui_viewport() -> eframe::egui::ViewportBuilder {
    eframe::egui::ViewportBuilder::default()
        .with_inner_size([440.0, 620.0])
        .with_min_inner_size([380.0, 460.0])
        .with_title("wettek")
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

    // Wait for the device scan so we can print what we found.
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
    // Exercise the pause path too: pause at 40%, resume 1.5 s later. Written
    // durations must then be ~1.5 s shorter than wall time.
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
                    // Wall time minus the ~1.5 s pause, with 1 s of slack.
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
