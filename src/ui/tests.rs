//! In-memory egui tests. No window, desktop input or saved preferences.
//! Only the opt-in live benchmark below starts the real Windows collectors.
use super::*;
use crate::telemetry::{
    gpu::GpuAdapter,
    host::{MemorySample, ProcessSample},
};
use eframe::App as _;

fn fixture() -> (egui::Context, App) {
    let ctx = egui::Context::default();
    let opts = Launch {
        size: [1760., 930.],
        view: String::new(),
        snapshot: Some("unused".into()),
        after: Duration::from_secs(30),
        still: true,
        counters_only: true,
        private: false,
    };
    let mut app = App::initialize(&ctx, opts, |_, _| Ok(Monitor::detached())).unwrap();
    app.capture = None;
    app.waiting_since = None;
    app.last_read = Some(Instant::now());
    let mut data = Sample::default();
    data.host.cpu_name = "Desktop processor".into();
    data.host.physical_cores = 16;
    data.host.cores = (0..32).map(|i| (30 + i * 29 % 70) as f32).collect();
    data.host.cpu_valid = true;
    data.host.cpu_pct = 66.5;
    data.host.uptime_secs = 32250;
    data.host.memory = MemorySample {
        used: 28 << 30,
        total: 64 << 30,
        cached: 17 << 30,
        commit_used: 42 << 30,
        commit_limit: 96 << 30,
    };
    data.host.network.valid = true;
    data.host.disk.valid = true;
    data.host.processes_valid = true;
    data.power.cpu_watts = Some(65.);
    data.gpu.adapters.push(GpuAdapter {
        name: "Desktop GPU".into(),
        dedicated: true,
        usage_pct: Some(66.5),
        vram_used: Some(4 << 30),
        vram_total: 16 << 30,
        power_w: Some(90.),
        ..Default::default()
    });
    data.host.processes = (0..620)
        .map(|i| ProcessSample {
            pid: i + 100,
            name: format!("Worker-{}.exe", i % 88),
            memory: (i as u64 + 1) << 20,
            rates_valid: true,
            cpu_pct: 0.1,
            read_bps: i as u64 * 2048,
            network_bps: Some(4096),
            disk_specific: true,
            threads: 14,
            ..Default::default()
        })
        .collect();
    app.sample = data;
    app.table.update(&mut app.sample.clone(), false);
    (ctx, app)
}

fn populate(app: &mut App, points: u64) {
    let start = app
        .byte
        .journal
        .latest()
        .map_or_else(Instant::now, |last| last + Duration::from_secs(1));
    for i in 0..points {
        let wave = |scale: f32| (i as f32 * scale).sin() * 0.5 + 0.5;
        let sample = &mut app.sample;
        sample.host.cpu_pct = wave(0.32) * 97.;
        sample.host.network.down_bps = (wave(0.12) * 200_000.) as u64;
        sample.host.network.up_bps = (wave(0.45) * 100_000.) as u64;
        sample.host.disk.read_bps = (wave(0.3) * 28_000_000.) as u64;
        sample.host.disk.write_bps = (wave(0.8) * 38_000_000.) as u64;
        sample.power.cpu_watts = Some(35. + 42. * wave(0.07));
        sample.gpu.adapters[0].usage_pct = Some(wave(0.2) * 81.);
        let at = start + Duration::from_millis(500 * i);
        app.history.push(at, sample);
        app.byte.journal.push(at, sample, i > 0);
    }
}

fn render(ctx: &Context, app: &mut App, size: Vec2, events: Vec<Event>) -> FullOutput {
    render_at_dpi(ctx, app, size, 1., events)
}

fn render_at_dpi(
    ctx: &Context,
    app: &mut App,
    size: Vec2,
    dpi: f32,
    events: Vec<Event>,
) -> FullOutput {
    let mut input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
        events,
        ..Default::default()
    };
    input
        .viewports
        .entry(ViewportId::ROOT)
        .or_default()
        .native_pixels_per_point = Some(dpi);
    let mut frame = eframe::Frame::_new_kittest();
    let mut output = ctx.run_ui(input, |ui| app.ui(ui, &mut frame));
    // This headless harness exercises CPU-side layout and tessellation only.
    output.textures_delta.clear();
    output
}

fn key(k: Key) -> Event {
    Event::Key {
        key: k,
        physical_key: Some(k),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

#[test]
fn workspace_scales_for_snap_and_4k_without_double_applying_dpi() {
    for (w, h) in [
        (740., 480.),
        (960., 540.),
        (970., 650.),
        (1440., 930.),
        (3440., 1392.),
        (3840., 2160.),
    ] {
        let size = vec2(w, h);
        let scale = display_scale(size);
        assert!(w / scale >= 950. && h / scale >= 620.);
        if w >= 3440. {
            assert!(scale >= 1.375);
        }
    }
    assert_eq!(display_scale(vec2(1760., 930.)), 1.);
}

#[test]
fn monitor_dpi_and_window_size_changes_settle_after_one_zoom_pass() {
    let (ctx, mut app) = fixture();
    let uhd = vec2(3840., 2160.);
    for (physical, dpi) in [
        (vec2(1760., 930.), 1.),
        (uhd, 1.),
        (uhd, 1.5),
        (uhd, 2.),
        (vec2(740., 480.), 1.),
    ] {
        let logical = physical / dpi;
        for _ in 0..3 {
            let measured = logical / ctx.zoom_factor();
            let _ = render_at_dpi(&ctx, &mut app, measured, dpi, vec![]);
        }
        let scale = display_scale(logical);
        assert!((ctx.zoom_factor() - scale).abs() < 0.01);
        assert!((ctx.pixels_per_point() - dpi * scale).abs() < 0.01);
        assert!((ctx.content_rect().size() * ctx.pixels_per_point() - physical).length() < 1.);
    }
}

#[test]
fn guide_docks_or_overlays_and_does_not_capture_search_shortcuts() {
    let (ctx, mut app) = fixture();
    let size = vec2(1760., 930.);
    populate(&mut app, 25);
    let _ = render(&ctx, &mut app, size, vec![]);
    assert!(app.byte_docked(&ctx));
    let _ = render(&ctx, &mut app, size, vec![key(Key::B)]);
    assert!(!app.byte_docked(&ctx));
    let _ = render(&ctx, &mut app, vec2(1050., 680.), vec![key(Key::B)]);
    assert_eq!(app.dialog, Some(Dialog::Guide));
    let _ = render(&ctx, &mut app, vec2(1050., 680.), vec![key(Key::B)]);
    assert_eq!(app.dialog, None);
    app.byte.enabled = true;
    app.table.search("Worker".into());
    let _ = render(&ctx, &mut app, size, vec![]);
    ctx.memory_mut(|m| m.request_focus(byte::input_id()));
    let _ = render(&ctx, &mut app, size, vec![Event::Text("CPU 30m".into())]);
    let _ = render(&ctx, &mut app, size, vec![key(Key::Enter)]);
    assert_eq!(app.byte.window, 1800);
    assert_eq!(app.dialog, None);
    ctx.memory_mut(|m| m.request_focus(byte::input_id()));
    let _ = render(&ctx, &mut app, size, vec![Event::Text("test".into())]);
    let _ = render(&ctx, &mut app, size, vec![key(Key::Escape)]);
    assert_eq!(app.table.filter, "Worker");
}

#[test]
fn container_shortcuts_are_scoped_and_leave_process_state_intact() {
    let (ctx, mut app) = fixture();
    let size = vec2(1390., 800.);
    app.table.search("Worker".into());
    let sort = app.table.sort;
    let grouped = app.table.grouped;
    let _ = render(&ctx, &mut app, size, vec![]);
    let _ = render(&ctx, &mut app, size, vec![key(Key::C)]);
    assert!(app.table.containers);
    for k in [Key::S, Key::R, Key::G, Key::W, Key::ArrowDown, Key::Enter] {
        let _ = render(&ctx, &mut app, size, vec![key(k)]);
    }
    assert_eq!(app.dialog, None);
    assert_eq!(app.table.sort, sort);
    assert_eq!(app.table.grouped, grouped);
    let _ = render(
        &ctx,
        &mut app,
        size,
        vec![key(Key::Slash), Event::Text("/".into())],
    );
    assert!(ctx.memory(|m| m.has_focus(containers::search_id())));
    let _ = render(
        &ctx,
        &mut app,
        size,
        vec![key(Key::C), Event::Text("cache".into())],
    );
    assert!(app.table.containers && app.containers.clear_filter());
    let _ = render(&ctx, &mut app, size, vec![key(Key::Escape)]);
    let _ = render(&ctx, &mut app, size, vec![]);
    let _ = render(&ctx, &mut app, size, vec![key(Key::F)]);
    assert!(app.table.expanded);
    let _ = render(&ctx, &mut app, size, vec![key(Key::Escape)]);
    assert!(!app.table.expanded && app.table.containers);
    let _ = render(&ctx, &mut app, size, vec![key(Key::Escape)]);
    assert!(!app.table.containers);
    assert_eq!(app.table.filter, "Worker");
}

#[test]
fn all_instrument_headers_settings_and_footer_accept_half_hour_and_hour_clicks() {
    let (ctx, mut app) = fixture();
    app.byte.enabled = false;
    let size = vec2(1180., 766.);
    populate(&mut app, 64);
    let mut gpu = app.sample.gpu.adapters[0].clone();
    gpu.name = "Additional adapter with an unusually long display name".into();
    gpu.luid += 1;
    app.sample.gpu.adapters.push(gpu);
    for dialog in Instrument::ALL
        .into_iter()
        .map(|k| Some(Dialog::Instrument(k)))
        .chain([Some(Dialog::Settings), None])
    {
        app.dialog = dialog.clone();
        let _ = render(&ctx, &mut app, size, vec![]);
        let _ = render(&ctx, &mut app, size, vec![]);
        for (label, seconds) in [("30m", 1800), ("1h", 3600)] {
            let out = render(&ctx, &mut app, size, vec![]);
            let pos = out
                .shapes
                .iter()
                .find_map(|shape| {
                    let Shape::Text(text) = &shape.shape else {
                        return None;
                    };
                    let center = text.pos + text.galley.size() * 0.5;
                    (text.galley.text() == label && (center.y < size.y * 0.5) == dialog.is_some())
                        .then_some(center)
                })
                .unwrap_or_else(|| panic!("Missing range {label} in {dialog:?}"));
            for pressed in [true, false] {
                let _ = render(
                    &ctx,
                    &mut app,
                    size,
                    vec![
                        Event::PointerMoved(pos),
                        Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                );
            }
            assert_eq!(app.window, seconds, "Could not click {label} in {dialog:?}");
            assert_eq!(app.dialog, dialog);
            assert_eq!(app.byte.window, 900);
        }
    }
}

#[test]
fn all_dialogs_and_empty_frames_generate_finite_geometry() {
    let (ctx, mut app) = fixture();
    for size in [vec2(960., 630.), vec2(1350., 790.), vec2(1760., 930.)] {
        for dialog in [
            None,
            Some(Dialog::Settings),
            Some(Dialog::Guide),
            Some(Dialog::Licenses),
        ]
        .into_iter()
        .chain(
            Instrument::ALL
                .into_iter()
                .map(|i| Some(Dialog::Instrument(i))),
        ) {
            app.dialog = dialog;
            let output = render(&ctx, &mut app, size, vec![]);
            let mesh = ctx.tessellate(output.shapes, output.pixels_per_point);
            assert!(!mesh.is_empty());
            for item in mesh {
                if let epaint::Primitive::Mesh(m) = item.primitive {
                    assert!(m.is_valid());
                    assert!(
                        m.vertices
                            .iter()
                            .all(|v| v.pos.is_finite() && v.uv.is_finite())
                    );
                }
            }
        }
        populate(&mut app, 4);
    }
}

#[test]
fn privacy_mask_preserves_gpu_and_power_totals() {
    let (_, app) = fixture();
    let mut sample = app.sample;
    sample.host.processes[0].pid = 7722;
    let reading = crate::telemetry::gpu::ProcessGpu {
        usage_pct: Some(8.0),
        ..Default::default()
    };
    sample.gpu.processes.insert(7722, reading);
    sample.gpu.adapters[0].processes.insert(7722, reading);
    let before = crate::process::take_rows(&mut sample.clone());
    anonymize(&mut sample);
    let after = crate::process::take_rows(&mut sample);
    assert_eq!(before[0].gpu, after[0].gpu);
    assert_eq!(before[0].cpu_watts, after[0].cpu_watts);
    assert_eq!(before[0].gpu_watts, after[0].gpu_watts);
    assert_ne!(before[0].name, after[0].name);
    assert_ne!(before[0].pid, after[0].pid);
}

#[test]
#[ignore = "Run optimized with --ignored --nocapture to measure CPU-side UI work"]
fn measure_dashboard_frames() {
    let (ctx, mut app) = fixture();
    populate(&mut app, 7204);
    for (w, h) in [(1760., 930.), (3840., 2160.)] {
        let physical = vec2(w, h);
        let scale = display_scale(physical);
        let size = physical / scale;
        // The backend sends a size measured at the previous pass's zoom.
        for _ in 0..3 {
            let measured = physical / ctx.zoom_factor();
            let _ = render(&ctx, &mut app, measured, vec![]);
        }
        for (seconds, animate) in [
            (60, false),
            (60, true),
            (900, false),
            (900, true),
            (1800, true),
            (3600, false),
            (3600, true),
        ] {
            app.window = seconds;
            app.motion = animate;
            let mut time = vec![];
            let mut shape_count = 0;
            let mut vertices = 0;
            let mut batches = 0;
            for i in 0..112 {
                app.last_read = Some(Instant::now() - Duration::from_millis(20 + (i % 7) * 29));
                let begin = Instant::now();
                let result = render(&ctx, &mut app, size, vec![]);
                assert!((result.pixels_per_point - scale).abs() < 0.01);
                shape_count = result.shapes.len();
                let output = ctx.tessellate(result.shapes, result.pixels_per_point);
                let elapsed = begin.elapsed().as_micros();
                if i >= 12 {
                    time.push(elapsed);
                }
                vertices = output
                    .iter()
                    .map(|item| match &item.primitive {
                        epaint::Primitive::Mesh(mesh) => mesh.vertices.len(),
                        _ => 0,
                    })
                    .sum::<usize>();
                batches = output.len();
            }
            time.sort_unstable();
            eprintln!(
                "{w}x{h} {seconds:>3}s animate={animate} CPU prepare + tessellate · median {} us · p95 {} us · {shape_count} shapes · {vertices} vertices · {batches} batches",
                time[50], time[95]
            );
        }
    }
}

/// Count CPU seconds for this process, including all sampler and worker threads.
fn process_seconds() -> f64 {
    use windows_sys::Win32::{
        Foundation::FILETIME,
        System::Threading::{GetCurrentProcess, GetProcessTimes},
    };
    let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: pseudo-handle for this process and four valid FILETIME outputs.
    let ok = unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    };
    assert_ne!(ok, 0);
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    (ticks(kernel) + ticks(user)) as f64 / 10_000_000.
}

#[test]
#[ignore = "Run by itself in release mode to measure headless CPU use with live counters"]
fn measure_live_monitor() {
    let ctx = egui::Context::default();
    let opts = Launch {
        size: [1760., 930.],
        view: "byte".into(),
        snapshot: Some("unused".into()),
        after: Duration::from_secs(100),
        still: false,
        counters_only: false,
        private: false,
    };
    let mut app = App::new(&ctx, opts).unwrap();
    app.capture = None;
    let mut frame = eframe::Frame::_new_kittest();
    let size = vec2(1760., 930.);
    let threads = std::thread::available_parallelism().unwrap().get();
    // Use a repeatable schedule. Run the normal sensor pipeline and render a
    // 215 ms transition with the same 29 ms pacing as the interactive app.
    // No native window, GL context, vsync or presentation is involved.
    for (motion, duration, warm_up) in [(true, 4, true), (true, 20, false), (false, 12, false)] {
        app.motion = motion;
        let mut last = app.last_read;
        let mut frames = 0;
        let mut ticks = 0;
        let mut collection = 0.;
        let mut drawing = false;
        let start = Instant::now();
        let cpu = process_seconds();
        while start.elapsed() < Duration::from_secs(duration) {
            app.logic(&ctx, &mut frame);
            if last != app.last_read {
                last = app.last_read;
                ticks += 1;
                collection += app.sample.collection_ms;
                drawing = true;
            }
            if drawing {
                let o = render(&ctx, &mut app, size, vec![]);
                let meshes = ctx.tessellate(o.shapes, o.pixels_per_point);
                assert!(!meshes.is_empty());
                frames += 1;
                drawing = app.transition < 1.;
            }
            std::thread::sleep(Duration::from_millis(29));
        }
        let used = process_seconds() - cpu;
        let elapsed = start.elapsed().as_secs_f64();
        if warm_up {
            continue;
        }
        assert!(ticks > 0 && !app.table.rows.is_empty());
        assert!(app.byte_docked(&ctx) && app.byte.journal.report(900).covered > 0.);
        assert!(app.table.rows.iter().any(|r| r.pid == std::process::id()));
        let machine = 100. * used / elapsed / threads as f64;
        let rows = app.table.rows.len();
        let sensors = collection / ticks as f32;
        eprintln!(
            "live motion={motion} {elapsed:.2}s · {ticks} ticks · {frames} frames · {rows} processes · {sensors:.2} ms collection elapsed · {used:.4} CPU seconds · {machine:.3}% of {threads} logical CPUs"
        );
    }
}

#[test]
#[ignore = "Opt in to live read-only container and hardware sampling without a desktop window"]
fn live_container_view() {
    let ctx = egui::Context::default();
    let mut app = App::new(
        &ctx,
        Launch {
            size: [1760., 930.],
            view: "containers".into(),
            snapshot: Some("unused".into()),
            after: Duration::from_secs(100),
            still: true,
            counters_only: false,
            private: true,
        },
    )
    .unwrap();
    app.capture = None;
    let mut frame = eframe::Frame::_new_kittest();
    let start = Instant::now();
    let mut last = None;
    let mut observed = false;
    while start.elapsed() < Duration::from_secs(12) {
        app.logic(&ctx, &mut frame);
        if last != app.last_read {
            last = app.last_read;
            let size = vec2(1760., 930.);
            let out = render(&ctx, &mut app, size, vec![]);
            assert!(!ctx.tessellate(out.shapes, out.pixels_per_point).is_empty());
            let (rows, rates) = app.containers.snapshot_counts();
            let p = &app.sample.power;
            eprintln!(
                "WSL active={} · rows={rows} · CPU+IO rates={rates} · HWiNFO={} · CPU °C={:?} · system W={:?} · source={:?}",
                app.wsl_running,
                p.sharing.label(),
                p.cpu_temp_c,
                p.total_watts,
                p.total_source
            );
            if !app.container_feed.loading() {
                observed = true;
            }
            if observed && (rows == 0 || rates > 0) {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    assert!(app.table.containers && observed);
    app.schedule.paused = true;
    app.logic(&ctx, &mut frame);
    assert!(app.container_feed.loading());
}

#[test]
fn bottom_charts_use_the_panel_width_and_header_values_do_not_collide() {
    let (ctx, mut app) = fixture();
    populate(&mut app, 60);
    app.sample.power.cpu_watts = Some(153.7);
    app.sample.gpu.adapters[0].power_w = Some(528.6);
    app.sample.host.network.down_bps = (1 << 30) - 1;
    app.sample.host.network.up_bps = 103 << 20;
    app.sample.host.disk.read_bps = 1023 << 20;
    app.sample.host.disk.write_bps = 12 << 30;
    for width in [913., 940., 975., 1120., 1240., 1394., 1500., 1720., 2060.] {
        let size = vec2(width, 329.);
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            ..Default::default()
        };
        let mut result = ctx.run_ui(input, |ui| {
            app.dashboard()
                .show(ui, Rect::from_min_size(Pos2::ZERO, size), 190., 9.);
        });
        result.textures_delta.clear();
        let mut plots = vec![];
        let mut labels = vec![];
        for item in result.shapes {
            match item.shape {
                Shape::Rect(rect) if rect.fill == INSET && rect.rect.top() >= 235. => {
                    plots.push(rect.rect)
                }
                Shape::Text(text)
                    if (201.0..236.0).contains(&text.pos.y) && !text.galley.text().is_empty() =>
                {
                    let r = Rect::from_min_size(text.pos, text.galley.size());
                    assert!(
                        r.left() >= 0. && r.right() <= width,
                        "{} clipped at {width}",
                        text.galley.text()
                    );
                    for (other, name) in &labels {
                        assert!(
                            !r.shrink2(vec2(0.6, 3.)).intersects(*other),
                            "{name} and {} overlap at {width}",
                            text.galley.text()
                        );
                    }
                    labels.push((r.shrink2(vec2(0.6, 3.)), text.galley.text().to_owned()));
                }
                _ => {}
            }
        }
        assert_eq!(plots.len(), 3);
        assert!(
            labels.iter().any(|(_, s)| s == "CPU + GPU"),
            "Power scope missing at {width}"
        );
        let total: f32 = plots.iter().map(Rect::width).sum();
        assert!(total >= width - 115., "Lost plot width at {width}");
        assert!(
            plots
                .iter()
                .all(|p| p.top() == plots[0].top() && p.bottom() == plots[0].bottom())
        );
    }
}

#[test]
fn changing_to_processes_while_paused_clears_the_container_snapshot() {
    let (ctx, mut app) = fixture();
    app.containers.set(vec![crate::containers::Engine {
        rows: vec![crate::containers::Container::default()],
        ..Default::default()
    }]);
    app.schedule.paused = true;
    app.table.containers = true;
    let mut frame = eframe::Frame::_new_kittest();
    app.logic(&ctx, &mut frame);
    assert_eq!(app.containers.snapshot_counts(), (1, 0));
    app.table.containers = false;
    app.logic(&ctx, &mut frame);
    assert_eq!(app.containers.snapshot_counts(), (0, 0));
}
