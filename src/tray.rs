use std::sync::mpsc::Sender;

use crate::i18n::{Lang, T, tr};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCommand {
    Open,
    ToggleRecord,
    PauseResume,
    Stop,
    ToggleAutoRecord,
    ToggleAutostart,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TraySnapshot {
    pub recording: bool,
    pub paused: bool,
    pub auto_record: bool,
    pub autostart: bool,
    pub lang: Lang,
}

pub fn command_from_id(id: &str) -> Option<TrayCommand> {
    match id {
        "open" => Some(TrayCommand::Open),
        "record" => Some(TrayCommand::ToggleRecord),
        "pause" => Some(TrayCommand::PauseResume),
        "stop" => Some(TrayCommand::Stop),
        "auto_record" => Some(TrayCommand::ToggleAutoRecord),
        "autostart" => Some(TrayCommand::ToggleAutostart),
        "quit" => Some(TrayCommand::Quit),
        _ => None,
    }
}

pub fn record_key(s: &TraySnapshot) -> T {
    if s.recording { T::TrayStop } else { T::TrayRecord }
}

pub fn pause_key(s: &TraySnapshot) -> T {
    if s.paused { T::TrayResume } else { T::TrayPause }
}

pub fn record_enabled(s: &TraySnapshot) -> bool {
    !s.recording
}

pub fn pause_stop_enabled(s: &TraySnapshot) -> bool {
    s.recording
}

pub struct TrayHandles {
    _icon: tray_icon::TrayIcon,
    record: tray_icon::menu::MenuItem,
    pause: tray_icon::menu::MenuItem,
    stop: tray_icon::menu::MenuItem,
    auto_record: tray_icon::menu::CheckMenuItem,
    autostart: tray_icon::menu::CheckMenuItem,
}

pub fn build(tx: Sender<TrayCommand>, ctx: eframe::egui::Context, snap: &TraySnapshot) -> Result<TrayHandles, String> {
    use tray_icon::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};

    let rgba = crate::icon::draw(32);
    let icon = tray_icon::Icon::from_rgba(rgba, 32, 32).map_err(|e| e.to_string())?;
    let menu = Menu::new();
    let open = MenuItem::with_id("open", tr(snap.lang, T::TrayOpen), true, None);
    let record = MenuItem::with_id("record", tr(snap.lang, record_key(snap)), record_enabled(snap), None);
    let pause = MenuItem::with_id("pause", tr(snap.lang, pause_key(snap)), pause_stop_enabled(snap), None);
    let stop = MenuItem::with_id("stop", tr(snap.lang, T::TrayStop), pause_stop_enabled(snap), None);
    let auto_record = CheckMenuItem::with_id(
        "auto_record",
        tr(snap.lang, T::TrayAutoRecord),
        true,
        snap.auto_record,
        None,
    );
    let autostart = CheckMenuItem::with_id(
        "autostart",
        tr(snap.lang, T::TrayAutostart),
        true,
        snap.autostart,
        None,
    );
    let quit = MenuItem::with_id("quit", tr(snap.lang, T::TrayQuit), true, None);

    for item in [
        &open as &dyn tray_icon::menu::IsMenuItem,
        &record,
        &pause,
        &stop,
    ] {
        menu.append(item).map_err(|e| e.to_string())?;
    }
    menu.append(&PredefinedMenuItem::separator()).map_err(|e| e.to_string())?;
    menu.append(&auto_record).map_err(|e| e.to_string())?;
    menu.append(&autostart).map_err(|e| e.to_string())?;
    menu.append(&PredefinedMenuItem::separator()).map_err(|e| e.to_string())?;
    menu.append(&quit).map_err(|e| e.to_string())?;

    let _icon = tray_icon::TrayIconBuilder::new()
        .with_tooltip("Notes")
        .with_icon(icon)
        .with_menu(Box::new(menu))
        .build()
        .map_err(|e| e.to_string())?;

    let dbl_tx = tx.clone();
    let dbl_ctx = ctx.clone();
    tray_icon::TrayIconEvent::set_event_handler(Some(move |event| {
        if matches!(event, tray_icon::TrayIconEvent::DoubleClick { .. }) {
            let _ = dbl_tx.send(TrayCommand::Open);
            dbl_ctx.request_repaint();
        }
    }));

    let rx = tray_icon::menu::MenuEvent::receiver();
    let pump_ctx = ctx.clone();
    std::thread::Builder::new()
        .name("tray-menu-pump".into())
        .spawn(move || {
            while let Ok(ev) = rx.recv() {
                if let Some(cmd) = command_from_id(&ev.id.0) {
                    let _ = tx.send(cmd);
                    pump_ctx.request_repaint();
                }
            }
        })
        .map_err(|e| e.to_string())?;

    Ok(TrayHandles { _icon, record, pause, stop, auto_record, autostart })
}

impl TrayHandles {
    pub fn sync(&self, snap: &TraySnapshot) {
        self.record.set_text(tr(snap.lang, record_key(snap)));
        self.record.set_enabled(record_enabled(snap));
        self.pause.set_text(tr(snap.lang, pause_key(snap)));
        self.pause.set_enabled(pause_stop_enabled(snap));
        self.stop.set_enabled(pause_stop_enabled(snap));
        self.auto_record.set_checked(snap.auto_record);
        self.autostart.set_checked(snap.autostart);
    }
}

pub fn restore_window(ctx: &eframe::egui::Context) {
    ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Visible(true));
    ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Focus);
    #[cfg(windows)]
    win32_restore();
}

#[cfg(windows)]
fn win32_restore() {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, IsWindowVisible, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW,
    };
    let title: Vec<u16> = "Notes".encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let hwnd: HWND = FindWindowW(std::ptr::null(), title.as_ptr());
        if hwnd == 0 {
            return;
        }
        if IsWindowVisible(hwnd) == 0 {
            ShowWindow(hwnd, SW_SHOW);
        } else {
            ShowWindow(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(recording: bool, paused: bool) -> TraySnapshot {
        TraySnapshot { recording, paused, auto_record: false, autostart: false, lang: Lang::En }
    }

    #[test]
    fn maps_menu_ids_and_rejects_unknown() {
        assert_eq!(command_from_id("open"), Some(TrayCommand::Open));
        assert_eq!(command_from_id("record"), Some(TrayCommand::ToggleRecord));
        assert_eq!(command_from_id("pause"), Some(TrayCommand::PauseResume));
        assert_eq!(command_from_id("stop"), Some(TrayCommand::Stop));
        assert_eq!(command_from_id("quit"), Some(TrayCommand::Quit));
        assert_eq!(command_from_id("bogus"), None);
    }

    #[test]
    fn quick_action_state_machine() {
        let idle = snap(false, false);
        assert_eq!(record_key(&idle), T::TrayRecord);
        assert!(record_enabled(&idle));
        assert!(!pause_stop_enabled(&idle));

        let rec = snap(true, false);
        assert_eq!(record_key(&rec), T::TrayStop);
        assert_eq!(pause_key(&rec), T::TrayPause);
        assert!(!record_enabled(&rec));
        assert!(pause_stop_enabled(&rec));

        let paused = snap(true, true);
        assert_eq!(pause_key(&paused), T::TrayResume);
        assert!(pause_stop_enabled(&paused));
    }
}
