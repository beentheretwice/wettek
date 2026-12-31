

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
pub mod asr;
pub mod tiny_asr;
pub mod autostart;
pub mod tray;
pub mod bench;
pub mod meeting;
pub mod observers;
mod citations;
mod audio;
pub mod diarize;
mod motion;
mod native_ui;
mod humantime;
mod icon;
mod i18n;
mod install;
pub mod linked;
mod player;
mod proc;
mod error;
mod recorder;
mod search;
mod session;
mod settings;
mod silence;
mod setup;
mod summarize;
mod tasks;
mod transcribe;
mod tune;
mod transcript;
mod ui_theme;
mod voices;
mod writer;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use recorder::{Event, Recorder, State};

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if let Some(sfx) = arg_value(&args, "--instance-suffix") {
        // SAFETY: set once at process startup before any threads are spawned.
        unsafe { std::env::set_var("WETTEK_INSTANCE_SUFFIX", sfx) };
    }
    let root = arg_value(&args, "--dir").map(PathBuf::from).unwrap_or_else(|| {
        if let Some(dir) = settings::test_instance_dir() {
            return dir.join("recordings");
        }
        let base =
            std::env::var("APPDATA").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("."));
        base.join("WettekNotes").join("recordings")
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
        let mut opts = transcribe::TranscribeOptions {
            model: arg_value(&args, "--model").unwrap_or_else(|| "small".into()),
            language: arg_value(&args, "--language"),
            ..Default::default()
        };
        opts.asr_engine = arg_value(&args, "--asr-engine").unwrap_or_else(|| {
            settings::Settings::load().asr_engine
        });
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


    if let Some(pos) = args.iter().position(|a| a == "--selftest") {
        let secs = args
            .get(pos + 1)
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(5);
        let code = selftest(&root, secs);
        std::process::exit(code);
    }

    if let Some(pos) = args.iter().position(|a| a == "--summarize-dir") {
        let dir = args.get(pos + 1).cloned().unwrap_or_default();
        let base = args.get(pos + 2).cloned();
        let model = args.get(pos + 3).cloned();
        let code = summarize_once(&root, &dir, base.as_deref(), model.as_deref());
        std::process::exit(code);
    }

    let test_instance = settings::instance_suffix().is_some();
    let start_hidden = !test_instance
        && (args.iter().any(|a| a == autostart::AUTOSTART_ARG)
            || settings::Settings::load().launch_at_startup);
    if !proc::ensure_single_gui_instance(settings::instance_suffix().as_deref()) {
        return Ok(());
    }
    let options = eframe::NativeOptions {
        viewport: egui_viewport().with_visible(!start_hidden),
        ..Default::default()
    };
    eframe::run_native(
        "WettekNotes",
        options,
        Box::new(move |cc| {
            let startup_settings = settings::Settings::load();
            let mode = ui_theme::UiTheme::from_name(&startup_settings.theme);
            native_ui::apply(&cc.egui_ctx, mode);
            Ok(Box::new(app::WettekApp::new(root, cc.egui_ctx.clone(), start_hidden)))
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
fn app_icon() -> eframe::egui::IconData {
    eframe::egui::IconData { rgba: icon::draw(64), width: 64, height: 64 }
}

fn egui_viewport() -> eframe::egui::ViewportBuilder {
    const W: f32 = 633.6;
    let height = match work_area_logical() {
        Some((_, t, _, b)) => (W * 1.618).min((b - t) * 0.85),
        None => 620.0,
    };
    let mut vb = eframe::egui::ViewportBuilder::default()
        .with_inner_size([W, height])
        .with_min_inner_size([547.2, 460.0])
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


fn arg_value(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

/// Headless acceptance helper: run the real `summarize_session` pipeline on an
/// existing session dir (transcript.json + transcript.md required). Optional
/// second arg overrides the LLM base URL (e.g. a loopback llama-server).
fn summarize_once(root: &std::path::PathBuf, dir: &str, base: Option<&str>, model: Option<&str>) -> i32 {
    let _ = root;
    let path = std::path::PathBuf::from(dir);
    if !path.join("transcript.json").is_file() {
        eprintln!("--summarize-dir: no transcript.json in {}", path.display());
        return 2;
    }
    let mut settings = settings::Settings::load();
    if let Some(base) = base {
        settings.llm_base_url = base.to_string();
    }
    if let Some(model) = model {
        settings.llm_model = model.to_string();
    }
    let mut log = |line: String| println!("[summarize] {line}");
    match crate::summarize::summarize_session(&path, &settings, &mut log) {
        Ok(out) => {
            println!("[summarize] wrote {}", out.display());
            0
        }
        Err(e) => {
            eprintln!("[summarize] FAILED: {e}");
            1
        }
    }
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

    if let Err(e) = rec.start(root, None, None, None, None) {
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
