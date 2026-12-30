#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(target_os = "windows"))]
compile_error!("WinRes uses Windows performance counters and DXGI. Build on Windows.");

mod agent_data;
mod archive;
mod config_lock;
mod containers;
mod control;
mod history;
mod icons;
mod insights;
mod patterns;
mod platform;
mod process;
mod swarm;
mod telemetry;
mod viewer;

mod ui;

use eframe::egui;
use std::{path::PathBuf, time::Duration};

const APP_ICON: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/icon.png"));

/// Resolve the same profile for the GUI and for CLI calls from any directory.
fn support_dir() -> std::io::Result<PathBuf> {
    let path = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(std::io::ErrorKind::NotFound)?);
    if !path.is_absolute() {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    Ok(path.join("WinRes"))
}

struct Launch {
    theme: Option<ui::ThemeKey>,
    size: [f32; 2],
    snapshot: Option<PathBuf>,
    after: Duration,
    view: String,
    counters_only: bool,
    still: bool,
    private: bool,
}
impl Launch {
    fn read(mut args: impl Iterator<Item = std::ffi::OsString>) -> Result<Self, &'static str> {
        let mut opts = Self {
            theme: None,
            size: [1760.0, 930.0],
            snapshot: None,
            after: Duration::from_secs(10),
            view: String::new(),
            counters_only: false,
            still: false,
            private: false,
        };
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
                Some("--theme") => {
                    opts.theme = Some(
                        args.next()
                            .and_then(|v| ui::ThemeKey::available(v.to_str()?))
                            .ok_or(ui::Skin::USAGE)?,
                    );
                }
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
        Ok(opts)
    }
}

fn main() -> eframe::Result {
    if let Some(first) = std::env::args_os().nth(1)
        && let Some(flag) = first.to_str()
        && (!flag.starts_with('-') || matches!(flag, "-V" | "--version" | "--help" | "-h"))
    {
        platform::console();
        if let Some(code) = control::command().or_else(archive::cli::command) {
            std::process::exit(code);
        }
    }
    if std::env::args_os().nth(1).is_none() && control::restore_hidden() {
        return Ok(());
    }
    let launch = Launch::read(std::env::args_os().skip(1)).unwrap_or_else(|error| {
        platform::console();
        eprintln!("{error}");
        std::process::exit(2)
    });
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
