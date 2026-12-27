#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(target_os = "windows"))]
compile_error!("WinRes uses Windows performance counters and DXGI. Build on Windows.");

mod containers;
mod history;
mod icons;
mod insights;
mod patterns;
mod process;
mod telemetry;

mod ui;

use eframe::egui;
use std::{path::PathBuf, time::Duration};

struct Launch {
    size: [f32; 2],
    snapshot: Option<PathBuf>,
    after: Duration,
    view: String,
    counters_only: bool,
    still: bool,
    private: bool,
}
impl Launch {
    fn read() -> Self {
        let mut opts = Self {
            size: [1760.0, 930.0],
            snapshot: None,
            after: Duration::from_secs(10),
            view: String::new(),
            counters_only: false,
            still: false,
            private: false,
        };
        let mut args = std::env::args_os().skip(1);
        while let Some(key) = args.next() {
            match key.to_str() {
                Some("--snapshot") => opts.snapshot = args.next().map(PathBuf::from),
                Some("--after") => {
                    if let Some(seconds) = args.next().and_then(|v| v.to_str()?.parse::<u64>().ok())
                    {
                        opts.after = Duration::from_secs(seconds.clamp(1, 900));
                    }
                }
                Some("--counters-only") => opts.counters_only = true,
                Some("--still") => opts.still = true,
                Some("--private") => opts.private = true,
                Some("--view") => {
                    opts.view = args
                        .next()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_ascii_lowercase()
                }
                Some("--size") => {
                    if let Some(value) = args.next()
                        && let Some((w, h)) = value.to_string_lossy().split_once('x')
                        && let (Ok(w), Ok(h)) = (w.parse::<u32>(), h.parse::<u32>())
                    {
                        opts.size = [w.clamp(740, 8000) as f32, h.clamp(480, 5000) as f32];
                    }
                }
                _ => {}
            }
        }
        opts
    }
}

fn main() -> eframe::Result {
    let launch = Launch::read();
    let capture = launch.snapshot.is_some();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("WinRes")
            .with_icon(ui::window_icon())
            .with_inner_size(launch.size)
            .with_min_inner_size([740.0, 480.0])
            .with_clamp_size_to_monitor_size(!capture)
            .with_decorations(false)
            .with_resizable(true)
            .with_active(!capture)
            .with_mouse_passthrough(capture)
            .with_window_level(if capture {
                egui::WindowLevel::AlwaysOnBottom
            } else {
                egui::WindowLevel::Normal
            }),
        centered: true,
        persist_window: false,
        ..Default::default()
    };
    let result = eframe::run_native(
        "WinRes",
        options,
        Box::new(move |cc| Ok(Box::new(ui::App::new(&cc.egui_ctx, launch)?))),
    );
    // A GUI executable has no console. Explain startup failures, including
    // unsupported OpenGL drivers, even when the renderer has not initialized.
    if !capture && let Err(error) = &result {
        use windows_sys::{
            Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW},
            core::w,
        };
        let text: Vec<u16> = format!(
            "WinRes could not open its window.\n\n{error}\n\n\
             If the error mentions OpenGL, check your display driver and graphics support."
        )
        .encode_utf16()
        .chain([0])
        .collect();
        // SAFETY: Both strings remain valid and NUL-terminated for the synchronous call.
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                w!("WinRes"),
                MB_OK | MB_ICONERROR,
            );
        }
    }
    result
}
