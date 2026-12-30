//! In-memory egui tests. No window, desktop input or saved preferences.
//! Only the opt-in live benchmark below starts the real Windows collectors.
use super::*;
use crate::telemetry::{
    gpu::GpuAdapter,
    host::{MemorySample, ProcessSample},
};
use eframe::App as _;

mod dashboard_controls;
pub(super) mod guide_navigation;

/// Walk every built-in design and both local theme examples.
pub(super) fn designs() -> impl Iterator<Item = std::sync::Arc<theme::Design>> {
    Skin::ALL
        .into_iter()
        .map(Skin::design)
        .chain([guide_navigation::aurora(), guide_navigation::fluent()])
}

#[test]
fn native_taskbar_identity_is_preserved_when_switching_themes() {
    let icon = window_icon();
    assert_eq!((icon.width, icon.height), (96, 96));
    let viewer = eframe::icon_data::from_png_bytes(crate::APP_ICON).unwrap();
    assert_eq!((viewer.width, viewer.height), (512, 512));
    let ctx = egui::Context::default();
    for skin in Skin::ALL {
        skin.install(&ctx);
        assert_eq!(window_icon().rgba, icon.rgba);
    }
}

pub(super) fn fixture() -> (egui::Context, App) {
    fixture_with_still(true)
}
fn fixture_with_still(still: bool) -> (egui::Context, App) {
    launch_fixture(still, "")
}

fn launch_fixture(still: bool, view: &str) -> (egui::Context, App) {
    let ctx = egui::Context::default();
    let opts = Launch {
        theme: None,
        size: [1760., 930.],
        view: view.into(),
        snapshot: Some("unused".into()),
        after: Duration::from_secs(30),
        still,
        counters_only: true,
        private: false,
    };
    let mut app = App::initialize(&ctx, opts, |_, _, _| Ok(Monitor::detached())).unwrap();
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

pub(super) fn render(ctx: &Context, app: &mut App, size: Vec2, events: Vec<Event>) -> FullOutput {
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

pub(super) fn click_label(ctx: &Context, app: &mut App, size: Vec2, label: &str) {
    render(ctx, app, size, vec![]);
    render(ctx, app, size, vec![]);
    let out = render(ctx, app, size, vec![]);
    let pos = labels(&out)
        .filter(|(text, _)| *text == label)
        .map(|(_, r)| r.center())
        .last()
        .unwrap_or_else(|| panic!("Missing {label} in {:?}", app.dialog));
    click_at(ctx, app, size, pos);
}

pub(super) fn click_at(ctx: &Context, app: &mut App, size: Vec2, pos: Pos2) {
    for pressed in [true, false] {
        render(
            ctx,
            app,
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
}

pub(super) fn key(k: Key) -> Event {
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
fn light_desktops_keep_readable_popups_and_exports_ignore_desktop_input() {
    let pal = Skin::Night.palette();
    let (ctx, mut app) = fixture();
    let mut raw = RawInput {
        system_theme: Some(Theme::Light),
        events: vec![Event::PointerMoved(pos2(700., 140.)), key(Key::G)],
        ..Default::default()
    };
    app.raw_input_hook(&ctx, &mut raw);
    assert_eq!(raw.events.len(), 2);
    app.capture = Some(Capture {
        deadline: Instant::now() + Duration::from_secs(30),
        destination: Some("unused".into()),
    });
    app.raw_input_hook(&ctx, &mut raw);
    assert!(raw.events.is_empty());
    let mut out = ctx.run_ui(raw, |ui| {
        assert_eq!(ui.ctx().theme(), Theme::Dark);
        assert_eq!(ui.visuals().window_fill, pal.raised);
        assert_eq!(ui.visuals().weak_text_color(), pal.dim);
        assert!(ui.ctx().pointer_hover_pos().is_none());
    });
    out.textures_delta.clear();
}

#[test]
fn covered_export_requests_one_screenshot_at_its_deadline_and_ignores_late_input() {
    let (ctx, mut app) = fixture();
    let mut frame = eframe::Frame::_new_kittest();
    let mut raw = RawInput::default();
    raw.viewports.entry(ViewportId::ROOT).or_default().occluded = Some(true);
    let mut tick = |app: &mut App| {
        let out = ctx.run_logic(&raw, |ctx| app.logic(ctx, &mut frame));
        let mut commands = out.viewport_commands.values().flatten();
        let screenshot = match commands.next() {
            Some(ViewportCommand::Screenshot(_)) => true,
            None => false,
            Some(other) => panic!("unexpected viewport command: {other:?}"),
        };
        assert!(commands.next().is_none());
        screenshot
    };
    assert!(!tick(&mut app));
    app.capture = Some(Capture {
        deadline: Instant::now() + Duration::from_secs(30),
        destination: Some("unused".into()),
    });
    assert!(!tick(&mut app));
    app.capture.as_mut().unwrap().deadline = Instant::now();
    assert!(tick(&mut app));
    assert!(!tick(&mut app));
    raw.events.push(Event::PointerMoved(pos2(123., 456.)));
    app.raw_input_hook(&ctx, &mut raw);
    assert!(raw.events.is_empty());
}

// Exercise only the covered window's logic, and drop the callback without
// delivering a real image or creating a file.
pub(super) fn check_delayed_snapshot(ctx: &Context, app: &mut App, finish: impl FnOnce()) {
    let mut raw = RawInput::default();
    raw.viewports.entry(ViewportId::ROOT).or_default().occluded = Some(true);
    app.capture = Some(Capture {
        deadline: Instant::now(),
        destination: Some("unused".into()),
    });
    let mut tick = || {
        let out = ctx.run_logic(&raw, |ctx| app.screenshot(ctx));
        out.viewport_commands
            .values()
            .flatten()
            .filter(|cmd| matches!(cmd, ViewportCommand::Screenshot(_)))
            .count()
    };
    assert_eq!(tick(), 0);
    finish();
    assert_eq!(tick(), 1);
    assert_eq!(tick(), 0);
}

#[test]
fn local_questions_stay_private_until_the_input_is_clear() {
    let (ctx, mut app) = launch_fixture(true, "byte");
    let size = vec2(1760., 930.);
    render(&ctx, &mut app, size, vec![]);
    assert!(app.can_mirror());
    ctx.memory_mut(|m| m.request_focus(byte::input_id()));
    render(
        &ctx,
        &mut app,
        size,
        vec![Event::Paste("CPU bursts".into())],
    );
    assert!(!app.can_mirror());
    render(&ctx, &mut app, size, vec![]);
    assert!(!app.can_mirror());
    render(&ctx, &mut app, size, vec![key(Key::Enter)]);
    render(&ctx, &mut app, size, vec![]);
    assert!(app.can_mirror());
    ctx.memory_mut(|m| m.request_focus(byte::input_id()));
    render(
        &ctx,
        &mut app,
        size,
        vec![Event::Paste("RAM".into()), key(Key::Enter)],
    );
    assert!(!app.can_mirror());
    render(&ctx, &mut app, size, vec![]);
    assert!(app.can_mirror());
}

#[test]
fn a_swarm_draft_pasted_and_submitted_in_one_frame_stays_private() {
    let (ctx, mut app) = launch_fixture(true, "swarm-overview");
    app.byte.enabled = true;
    let size = vec2(1760., 930.);
    render(&ctx, &mut app, size, vec![]);
    assert!(app.can_mirror());
    ctx.memory_mut(|m| m.request_focus(byte::input_id()));
    render(
        &ctx,
        &mut app,
        size,
        vec![Event::Paste("headroom".into()), key(Key::Enter)],
    );
    assert!(!app.byte.archive_visible());
    assert!(!app.can_mirror());
    render(&ctx, &mut app, size, vec![]);
    assert!(app.can_mirror());
}

#[test]
fn byte_handles_a_live_app_question_without_waiting_for_another_frame_of_telemetry() {
    let (ctx, mut app) = launch_fixture(true, "swarm-overview");
    app.byte.enabled = true;
    let size = vec2(1760., 930.);
    render(&ctx, &mut app, size, vec![]);
    ctx.memory_mut(|m| m.request_focus(byte::input_id()));
    render(
        &ctx,
        &mut app,
        size,
        vec![Event::Paste("CPU for Python now".into()), key(Key::Enter)],
    );
    let result = render(&ctx, &mut app, size, vec![]);
    assert!(app.byte.archive_visible());
    assert!(!app.can_mirror());
    assert!(
        labels(&result).any(|(s, _)| s.contains("No live leaders") && s.contains("wider window"))
    );
}

fn ctrl_key(k: Key) -> Event {
    let mut event = key(k);
    if let Event::Key { modifiers, .. } = &mut event {
        modifiers.ctrl = true;
        modifiers.command = true;
    }
    event
}

#[test]
fn windows_shortcuts_switch_scopes_and_focus_the_actual_byte_input() {
    for (size, docked) in [(vec2(960., 630.), false), (vec2(1760., 930.), true)] {
        let (ctx, mut app) = launch_fixture(true, "swarm-overview");
        render(&ctx, &mut app, size, vec![]);
        assert!(app.swarm.combined());
        render(&ctx, &mut app, size, vec![ctrl_key(Key::Num9)]);
        assert!(!app.swarm.combined());
        assert!(app.byte.enabled);
        assert_eq!(app.dialog, (!docked).then_some(Dialog::Guide));
        let out = render(&ctx, &mut app, size, vec![]);
        assert!(labels(&out).any(|(s, _)| s == "APP PATTERNS"));

        let (ctx, mut app) = launch_fixture(true, "dashboard");
        render(&ctx, &mut app, size, vec![]);
        assert!(!app.byte.enabled);
        render(&ctx, &mut app, size, vec![ctrl_key(Key::K)]);
        assert_eq!(app.table.pane, Pane::Swarm);
        render(&ctx, &mut app, size, vec![ctrl_key(Key::B)]);
        render(&ctx, &mut app, size, vec![]);
        assert!(app.byte.enabled);
        assert_eq!(app.dialog, (!docked).then_some(Dialog::Guide));
        assert!(
            ctx.memory(|m| m.has_focus(byte::input_id())),
            "focus at {size:?}"
        );
        render(&ctx, &mut app, size, vec![ctrl_key(Key::R)]);
        assert_ne!(app.dialog, Some(Dialog::Report));
    }
}

#[test]
fn guide_docks_or_overlays_and_does_not_capture_search_shortcuts() {
    let (ctx, mut app) = fixture();
    app.byte.enabled = false;
    let size = vec2(1760., 930.);
    populate(&mut app, 25);
    let _ = render(&ctx, &mut app, size, vec![]);
    assert!(!app.byte_docked(&ctx));
    let _ = render(&ctx, &mut app, size, vec![key(Key::B)]);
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
    assert!(app.table.pane == Pane::Containers);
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
    assert!(app.table.pane == Pane::Containers && app.containers.clear_filter());
    let _ = render(&ctx, &mut app, size, vec![key(Key::Escape)]);
    let _ = render(&ctx, &mut app, size, vec![]);
    let _ = render(&ctx, &mut app, size, vec![key(Key::F)]);
    assert!(app.table.expanded);
    let _ = render(&ctx, &mut app, size, vec![key(Key::Escape)]);
    assert!(!app.table.expanded && app.table.pane == Pane::Containers);
    let _ = render(&ctx, &mut app, size, vec![key(Key::Escape)]);
    assert!(app.table.pane == Pane::Processes);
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
fn grouped_launch_selects_the_dashboard_and_leaves_byte_closed() {
    let (_, app) = launch_fixture(false, "groups");
    assert!(app.table.grouped && !app.table.expanded);
    assert!(app.table.pane == Pane::Processes);
    assert!(!app.byte.enabled);
    assert!(!saves_view_preferences("groups"));
    assert!(saves_view_preferences(""));
}

#[test]
fn grouped_detail_opens_live_members_including_child_commands() {
    for size in [vec2(960., 630.), vec2(1760., 930.)] {
        let (ctx, mut app) = fixture();
        let mut sample = Sample::default();
        sample.host.processes_valid = true;
        sample.host.cores = vec![0.; 8];
        sample.power.cpu_watts = Some(10.);
        for (pid, name, owned) in [
            (110, "codex", true),
            (111, "Codex (Aperitif Renderer)", true),
            (112, "zsh", true),
            (113, "zsh", false),
        ] {
            sample.host.processes.push(ProcessSample {
                pid,
                name: name.into(),
                application: owned.then(|| "Codex".into()),
                memory: 1024,
                cpu_pct: 10.,
                rates_valid: true,
                disk_specific: true,
                read_bps: 1024,
                ..Default::default()
            });
        }
        app.table.update(&mut sample.clone(), false);
        let _ = render(&ctx, &mut app, size, vec![key(Key::G)]);
        assert!(app.table.grouped);
        app.dialog = Some(Dialog::Process(Identity::Group("codex".into())));
        for _ in 0..3 {
            let _ = render(&ctx, &mut app, size, vec![]);
        }
        let frame = render(&ctx, &mut app, size, vec![]);
        for label in [
            "3 processes",
            "2.40 cores",
            "3.0 KiB",
            "3.0 KiB/s",
            "3.00 W",
        ] {
            assert!(
                labels(&frame).any(|(s, _)| s == label),
                "missing {label} at {size:?}"
            );
        }
        let pos = labels(&frame)
            .find(|(s, _)| *s == "Show processes")
            .unwrap()
            .1
            .center();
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
        assert!(!app.table.grouped && app.dialog.is_none());
        assert_eq!(app.table.filter, "app:Codex");
        // A newly launched command appears under the live app filter.
        sample.host.processes[2].name = "cargo".into();
        app.table.update(&mut sample, false);
        let frame = render(&ctx, &mut app, size, vec![]);
        assert!(labels(&frame).any(|(s, _)| s == "cargo"));
        assert!(!labels(&frame).any(|(s, _)| s == "zsh"));
    }
}

#[test]
fn theme_switches_apply_while_paused_without_resetting_the_window_or_other_contexts() {
    let (other, _app) = fixture();
    let (ctx, mut app) = fixture();
    app.schedule.paused = true;
    app.table.filter = "Worker-1".into();
    app.window = 900;
    populate(&mut app, 30);
    let last = app.byte.journal.latest();
    for size in [vec2(960., 630.), vec2(1760., 930.)] {
        app.dialog = Some(Dialog::Settings);
        for theme in [
            Skin::Expanse,
            Skin::Winamp,
            Skin::Cascade,
            Skin::Studio,
            Skin::Night,
        ] {
            click_label(&ctx, &mut app, size, theme.name());
            assert_eq!(app.theme.key, theme.into());
            assert_eq!(palette(&ctx).id, theme);
            assert_eq!(palette(&other).id, Skin::Night);
            assert_eq!(app.dialog, Some(Dialog::Settings));
            assert_eq!(ctx.theme() == Theme::Light, theme.light());
            assert_eq!(ctx.global_style().visuals.panel_fill, theme.palette().base);
            assert!(app.schedule.paused && !app.motion && !app.byte_reactions);
            assert_eq!(app.table.filter, "Worker-1");
            assert_eq!(app.window, 900);
            assert_eq!(app.byte.journal.latest(), last);
        }
    }
}

#[test]
fn switching_theme_repaints_every_dashboard_trace_on_the_same_history() {
    let (ctx, mut app) = fixture();
    populate(&mut app, 121);
    app.schedule.paused = true;
    let pal = Skin::Winamp.palette();
    // Six panels, with two directions on Network and Disk. Power and
    // disk writes both use gold, and need their own separate LED meshes.
    let peaks = [
        pal.accent,
        pal.secondary,
        pal.memory,
        pal.warning,
        pal.network,
        pal.upload,
        pal.danger,
        pal.warning,
    ]
    .map(analyzer::peak_color);
    for size in [vec2(960., 630.), vec2(1760., 930.)] {
        for skin in [
            Skin::Winamp,
            Skin::Studio,
            Skin::Cascade,
            Skin::Expanse,
            Skin::Night,
        ] {
            app.theme = skin.design();
            skin.install(&ctx);
            let frame = render(&ctx, &mut app, size, vec![]);
            let mut expected = if skin == Skin::Winamp {
                peaks.to_vec()
            } else {
                vec![]
            };
            for shape in frame.shapes {
                if let Shape::Mesh(mesh) = shape.shape
                    && let Some(v) = mesh.vertices.iter().find(|v| peaks.contains(&v.color))
                {
                    let index = expected
                        .iter()
                        .position(|c| *c == v.color)
                        .unwrap_or_else(|| panic!("unexpected LED peak in {skin:?}"));
                    expected.swap_remove(index);
                }
            }
            assert!(
                expected.is_empty(),
                "missing {skin:?} peaks at {size:?}: {expected:?}"
            );
        }
    }
}

#[test]
fn all_dialogs_and_empty_frames_generate_finite_geometry() {
    for theme in Skin::ALL {
        check_geometry(theme);
    }
}

fn check_geometry(theme: Skin) {
    let (ctx, mut app) = fixture();
    app.theme = theme.design();
    theme.install(&ctx);
    for size in [vec2(960., 630.), vec2(1350., 790.), vec2(1760., 930.)] {
        for dialog in [
            None,
            Some(Dialog::Settings),
            Some(Dialog::Guide),
            Some(Dialog::Licenses),
            Some(Dialog::Recording {
                from_settings: false,
            }),
            Some(Dialog::Viewer),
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
    sample.host.processes[0].application = Some("Private app".into());
    sample.host.processes[1].application = Some("Private App".into());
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
    assert_eq!(after[0].app_name(), "App 001");
    assert_eq!(after[0].app_name(), after[1].app_name());
    assert_ne!(after[0].app_name(), after[2].app_name());
    let before_groups = crate::process::group(&before, &sample.gpu.engines);
    let after_groups = crate::process::group(&after, &sample.gpu.engines);
    assert_eq!(before_groups.len(), after_groups.len());
    for (original, masked) in before_groups.iter().zip(after_groups) {
        assert_ne!(original.name, masked.name);
        assert_eq!(original.members, masked.members);
        assert_eq!(original.memory, masked.memory);
    }
    assert_ne!(before[0].pid, after[0].pid);
}

#[test]
#[ignore = "Run optimized with --ignored --nocapture to measure CPU-side UI work"]
fn measure_dashboard_frames() {
    let (ctx, mut app) = fixture();
    populate(&mut app, 7204);
    for skin in Skin::ALL {
        app.theme = skin.design();
        app.theme.install(&ctx);
        measure_theme_frames(&ctx, &mut app, skin);
    }
}

fn measure_theme_frames(ctx: &Context, app: &mut App, skin: Skin) {
    for (w, h) in [(1760., 930.), (3840., 2160.)] {
        let physical = vec2(w, h);
        let scale = display_scale(physical);
        let size = physical / scale;
        // The backend sends a size measured at the previous pass's zoom.
        for _ in 0..3 {
            let measured = physical / ctx.zoom_factor();
            let _ = render(ctx, app, measured, vec![]);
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
                let result = render(ctx, app, size, vec![]);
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
                "{skin:?} {w}x{h} {seconds:>3}s animate={animate} CPU prepare + tessellate · median {} us · p95 {} us · {shape_count} shapes · {vertices} vertices · {batches} batches",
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
        theme: None,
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
        // The live sampler re-evaluates System motion on each observation.
        // Pin this benchmark so it measures both modes on every desktop.
        app.motion_override = Some(motion);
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
        assert_eq!(app.motion, motion);
        assert!(if motion {
            frames > ticks
        } else {
            frames == ticks
        });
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
            theme: None,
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
    assert!(app.table.pane == Pane::Containers && observed);
    app.schedule.paused = true;
    app.logic(&ctx, &mut frame);
    assert!(app.container_feed.loading());
}

#[test]
fn bottom_charts_use_the_panel_width_and_header_values_do_not_collide() {
    for theme in Skin::ALL {
        check_chart_headers(theme);
    }
}

fn check_chart_headers(theme: Skin) {
    let pal = theme.palette();
    let (ctx, mut app) = fixture();
    app.theme = theme.design();
    theme.install(&ctx);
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
                Shape::Rect(rect) if rect.fill == pal.inset && rect.rect.top() >= 235. => {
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
                            "{name} and {} overlap at {width} in {theme:?}",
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
    app.table.pane = Pane::Containers;
    let mut frame = eframe::Frame::_new_kittest();
    app.logic(&ctx, &mut frame);
    assert_eq!(app.containers.snapshot_counts(), (1, 0));
    app.table.pane = Pane::Processes;
    app.logic(&ctx, &mut frame);
    assert_eq!(app.containers.snapshot_counts(), (0, 0));
}

// Inspect the actual painted geometry. A helper that changes size one pass
// after a width change would be missed by testing the layout function alone.
fn readout_bounds(frame: &FullOutput) -> Rect {
    let pal = Skin::Night.palette();
    frame
        .shapes
        .iter()
        .fold(Rect::NOTHING, |bounds, item| match &item.shape {
            Shape::Rect(s) if s.fill == pal.readout_edge => bounds.union(s.rect),
            _ => bounds,
        })
}

pub(super) fn labels(frame: &FullOutput) -> impl Iterator<Item = (&str, Rect)> {
    text_in(&frame.shapes)
}

// Inspect the rendered sprite and its overlay in the full window. A test of
// the portrait alone would miss a switch disabled by the enclosing panel.
fn portrait(frame: &FullOutput) -> (Rect, usize, usize) {
    let (area, pose) = frame
        .shapes
        .iter()
        .find_map(|item| {
            let Shape::Mesh(mesh) = &item.shape else {
                return None;
            };
            if mesh.texture_id == TextureId::default() || mesh.vertices.len() != 4 {
                return None;
            }
            let r = mesh.calc_bounds();
            (r.width() >= 280. && (r.height() - r.width() * 56. / 160.).abs() < 1.)
                .then(|| (r, (mesh.vertices[0].uv.y * 5.).round() as usize))
        })
        .expect("Byte's portrait should be on screen");
    let overlay = frame
        .shapes
        .iter()
        .filter_map(|item| match &item.shape {
            Shape::Mesh(m) if item.clip_rect == area && m.texture_id == TextureId::default() => {
                Some(m.vertices.len())
            }
            _ => None,
        })
        .sum();
    (area, pose, overlay)
}

#[test]
fn portraits_introduce_each_guide_and_return_to_updates_with_motion_off() {
    for size in [vec2(1510., 930.), vec2(960., 680.)] {
        let (ctx, mut app) = launch_fixture(true, "byte");
        if size.x < 1300. {
            app.dialog = Some(Dialog::Guide);
        }
        // The compact guide spends its first frame measuring the modal.
        render(&ctx, &mut app, size, vec![]);
        for theme in Skin::ALL {
            app.theme = theme.design();
            theme.install(&ctx);
            let guide = theme.guide();
            let idle = render(&ctx, &mut app, size, vec![]);
            let area = portrait(&idle).0;
            click_at(&ctx, &mut app, size, area.center());
            let greeting = render(&ctx, &mut app, size, vec![]);
            assert!(
                labels(&greeting).any(|(s, _)| s == guide.hello()),
                "{theme:?} at {size:?}"
            );
            assert_eq!(portrait(&greeting).1, 0);
            click_at(&ctx, &mut app, size, area.center());
            let resumed = render(&ctx, &mut app, size, vec![]);
            assert!(!labels(&resumed).any(|(s, _)| s == guide.hello()));
        }
    }
}

#[test]
fn byte_reacts_independently_of_smooth_charts_in_both_layouts() {
    for size in [vec2(1510., 1220.), vec2(960., 630.)] {
        let (ctx, mut app) = fixture_with_still(false);
        app.motion = false;
        app.byte_reactions = true;
        app.schedule.millis = 5000;
        app.window = 3600;
        app.byte.enabled = true;
        if size.x < 1300. {
            app.dialog = Some(Dialog::Guide);
        }
        for _ in 0..3 {
            let _ = render(&ctx, &mut app, size, vec![Event::PointerGone]);
        }
        let (area, _, idle) = portrait(&render(&ctx, &mut app, size, vec![]));
        let pos = area.center();
        let moved = |p| vec![Event::PointerMoved(p)];
        let (_, pose, waving) = portrait(&render(&ctx, &mut app, size, moved(pos)));
        assert_eq!(pose, 1, "Byte should wave at {size:?}");
        assert!(waving > idle);
        let press = |pressed| {
            vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }]
        };
        let _ = render(&ctx, &mut app, size, press(true));
        let (_, pose, greeting) = portrait(&render(&ctx, &mut app, size, press(false)));
        assert_eq!(pose, 1);
        assert!(greeting > waving, "click should add the heart");
        assert_eq!(app.transition, 1.);
        assert_eq!(app.schedule.millis, 5000);
    }
}

#[test]
fn byte_reactions_can_be_switched_off_without_changing_charts() {
    let (ctx, mut app) = fixture_with_still(false);
    let size = vec2(960., 630.);
    app.motion = true;
    app.byte_reactions = true;
    app.dialog = Some(Dialog::Settings);
    for _ in 0..3 {
        let _ = render(&ctx, &mut app, size, vec![]);
    }
    let settings = render(&ctx, &mut app, size, vec![]);
    let line = labels(&settings)
        .find(|(s, _)| *s == "Byte reactions")
        .unwrap()
        .1
        .center()
        .y;
    let pos = labels(&settings)
        .find(|(s, r)| *s == "Off" && (r.center().y - line).abs() < 2.)
        .unwrap()
        .1
        .center();
    assert!(app.byte_reactions);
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
    assert!(app.motion && !app.byte_reactions);
    app.dialog = Some(Dialog::Guide);
    for _ in 0..3 {
        let _ = render(&ctx, &mut app, size, vec![]);
    }
    let (area, _, _) = portrait(&render(&ctx, &mut app, size, vec![]));
    let (_, pose, overlay) = portrait(&render(
        &ctx,
        &mut app,
        size,
        vec![Event::PointerMoved(area.center())],
    ));
    assert_eq!((pose, overlay), (0, 0));
    let (_, still) = fixture_with_still(true);
    assert!(!still.motion && !still.byte_reactions);
}

#[test]
fn byte_keeps_the_selected_app_when_greeted_and_can_return_to_highlights() {
    use crate::patterns::{Finding, Kind, Reports};
    let (ctx, mut app) = fixture_with_still(false);
    let size = vec2(1300., 630.);
    app.motion = true;
    app.byte_reactions = true;
    app.byte.enabled = true;
    populate(&mut app, 122);
    let mut reports = Reports::default();
    for report in &mut reports {
        report.covered = 60.;
        for (pid, name, mean) in [(122, "Render.exe", 30.), (123, "PaintBox.exe", 19.)] {
            report.findings.push(Finding {
                name: name.into(),
                pid,
                started: 1,
                observed: 60.,
                kind: Kind::SustainedCpu { mean },
            });
        }
    }
    app.byte.set_patterns(reports);
    let _ = render(&ctx, &mut app, size, vec![]);
    let idle = render(&ctx, &mut app, size, vec![]);
    let at = |frame: &FullOutput, label: &str| {
        labels(frame)
            .find(|(s, _)| *s == label)
            .unwrap_or_else(|| panic!("missing {label}"))
            .1
            .center()
    };
    let mut click = |pos| {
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
        render(&ctx, &mut app, size, vec![Event::PointerGone])
    };
    let patterns = click(at(&idle, "APP PATTERNS"));
    assert!(labels(&patterns).any(|(s, _)| s.starts_with("Running apps only")));
    let selected = click(at(&patterns, "PaintBox.exe"));
    let shows_choice = |frame: &FullOutput| {
        labels(frame).any(|(s, _)| s.contains("PaintBox.exe (123)") && s.contains("19.0%"))
    };
    assert!(shows_choice(&selected));
    let greeted = click(pos2(1145., 155.));
    assert!(shows_choice(&greeted));
    let highlights = click(at(&greeted, "HIGHLIGHTS"));
    assert!(labels(&highlights).any(|(s, _)| s == "Avg load"));
    assert!(!shows_choice(&highlights));
}

fn readout_labels(frame: &FullOutput, card: Rect) -> Vec<(&str, Rect)> {
    let pal = Skin::Night.palette();
    // Discard text painted under the card, e.g. a neighbouring graph's scale.
    let first = frame
        .shapes
        .iter()
        .position(|item| {
            matches!(
                &item.shape, Shape::Rect(s) if s.fill == pal.readout_edge
            )
        })
        .unwrap();
    text_in(&frame.shapes[first..])
        .filter(|(_, r)| card.contains(r.center()))
        .collect()
}

fn text_in(shapes: &[epaint::ClippedShape]) -> impl Iterator<Item = (&str, Rect)> {
    shapes.iter().filter_map(|item| {
        let Shape::Text(s) = &item.shape else {
            return None;
        };
        Some((s.galley.text(), Rect::from_min_size(s.pos, s.galley.size())))
    })
}

#[test]
fn readout_stays_fixed_across_units_gaps_and_latest_sample() {
    let pal = Skin::Night.palette();
    let (ctx, mut app) = fixture();
    let t = Instant::now();
    for (sec, rate) in [
        (0, Some(0)),
        (1, Some(0)),
        (2, Some(12 << 10)),
        (3, None),
        (4, Some(103 << 20)),
        (5, Some(8 << 30)),
    ] {
        let net = &mut app.sample.host.network;
        net.valid = rate.is_some();
        net.down_bps = rate.unwrap_or(0);
        app.history.push(t + Duration::from_secs(sec), &app.sample);
    }
    let size = vec2(960., 630.);
    let _ = render(&ctx, &mut app, size, vec![]);
    let initial = render(&ctx, &mut app, size, vec![]);
    let graph = initial
        .shapes
        .iter()
        .find_map(|item| match &item.shape {
            Shape::Rect(s) if s.fill == pal.inset && s.rect.contains(pos2(540., 346.)) => {
                Some(s.rect)
            }
            _ => None,
        })
        .unwrap();
    let mut bounds = None;
    for (fraction, expected) in [
        (0.1, "0 B/s"),
        (0.3, "12.0 KiB/s"),
        (0.54, "No sample"),
        (0.7, "103.0 MiB/s"),
        (0.97, "8.00 GiB/s"),
        (0.12, "0 B/s"),
    ] {
        let cursor = pos2(graph.left() + fraction * graph.width(), graph.center().y);
        let frame = render(&ctx, &mut app, size, vec![Event::PointerMoved(cursor)]);
        let card = readout_bounds(&frame);
        assert!(card.is_positive() && !card.intersects(graph));
        assert_eq!(card, *bounds.get_or_insert(card));
        let readings = readout_labels(&frame, card);
        assert!(
            readings.iter().any(|(s, _)| *s == expected),
            "{expected} missing: {readings:?}"
        );
        assert!(readings.iter().all(|(_, r)| card.contains_rect(*r)));
        assert_eq!(readings.len(), 5);
        if expected == "No sample" {
            assert_eq!(
                readings.iter().filter(|(s, _)| *s == format::DASH).count(),
                2
            );
        }
    }
    let gone = render(&ctx, &mut app, size, vec![Event::PointerGone]);
    assert_eq!(readout_bounds(&gone), Rect::NOTHING);
    let pos = graph.center();
    for pressed in [true, false] {
        let frame = render(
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
        assert_eq!(readout_bounds(&frame), Rect::NOTHING);
    }
    assert_eq!(app.dialog, Some(Dialog::Instrument(Instrument::Network)));
}

#[test]
fn detail_readouts_keep_stats_in_place_for_all_instruments() {
    let (ctx, mut app) = fixture();
    ctx.global_style_mut(|s| s.animation_time = 0.);
    app.sample.power.cpu_temp_c = Some(64.);
    app.sample.power.temp_source = Some("Sensor");
    populate(&mut app, 122);
    let size = vec2(960., 630.);
    for kind in Instrument::ALL {
        app.dialog = Some(Dialog::Instrument(kind));
        for _ in 0..3 {
            let _ = render(&ctx, &mut app, size, vec![Event::PointerGone]);
        }
        let columns = |output: &FullOutput| {
            labels(output)
                .filter(|(s, _)| matches!(*s, "Current" | "Minimum" | "Average" | "Peak"))
                .map(|(_, r)| r)
                .collect::<Vec<_>>()
        };
        let idle = render(&ctx, &mut app, size, vec![]);
        let stats = columns(&idle);
        assert_eq!(stats.len(), 4);
        let mut previous = None;
        for x in [69., 197., 704., 893.] {
            let pos = pos2(x, 154.);
            let output = render(&ctx, &mut app, size, vec![Event::PointerMoved(pos)]);
            let slot = readout_bounds(&output);
            assert!(
                slot.is_positive() && !slot.contains(pos),
                "Missing readout for {kind:?} at {pos:?}"
            );
            assert_eq!(slot, *previous.get_or_insert(slot));
            assert_eq!(columns(&output), stats);
            assert!(stats.iter().all(|r| !r.intersects(slot)));
            let rows = readout_labels(&output, slot);
            assert_eq!(
                rows.len(),
                if kind == Instrument::Power { 4 } else { 3 },
                "{kind:?}: {rows:?}"
            );
            assert!(rows.iter().all(|(_, r)| slot.contains_rect(*r)));
        }
    }
}

#[test]
fn core_readout_stays_in_its_header_and_detail_scrubbing_works() {
    let (ctx, mut app) = fixture();
    ctx.global_style_mut(|s| s.animation_time = 0.);
    populate(&mut app, 122);
    app.sample.host.core_clocks = vec![3750; app.sample.host.cores.len()];
    let size = vec2(960., 630.);
    app.dialog = Some(Dialog::Instrument(Instrument::Cpu));
    let _ = render(&ctx, &mut app, size, vec![]);
    let idle = render(&ctx, &mut app, size, vec![]);
    let core = labels(&idle)
        .find(|(s, r)| *s == "00" && r.center().y > 400.)
        .unwrap()
        .1;
    let frame = render(
        &ctx,
        &mut app,
        size,
        vec![Event::PointerMoved(core.center())],
    );
    let header = readout_bounds(&frame);
    assert!(header.is_positive() && header.height() <= 26. && header.bottom() <= core.top());
    assert!(
        readout_labels(&frame, header)
            .iter()
            .any(|(s, _)| *s == "Logical CPU 0")
    );
    let rows = readout_labels(&frame, header);
    assert!(rows.iter().any(|(s, _)| *s == "3.75 GHz"));
    assert!(rows.iter().all(|(_, r)| header.contains_rect(*r)));
    for (s, r) in labels(&idle) {
        assert!(!r.intersects(header), "core readout covers {s}");
    }
    let pos = pos2(330., 154.);
    let pressed = render(
        &ctx,
        &mut app,
        size,
        vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    let dragged = render(
        &ctx,
        &mut app,
        size,
        vec![Event::PointerMoved(pos2(730., 154.))],
    );
    let column = readout_bounds(&pressed);
    assert!(column.is_positive());
    assert_eq!(column, readout_bounds(&dragged));
    assert_ne!(
        readout_labels(&pressed, column)[0].0,
        readout_labels(&dragged, column)[0].0
    );
}

#[test]
fn cpu_and_power_graphs_share_width_above_and_below_the_thread_strip() {
    let pal = Skin::Night.palette();
    let (ctx, mut app) = fixture();
    populate(&mut app, 12);
    app.sample.host.core_clocks = vec![3890; 32];
    for size in [vec2(960., 630.), vec2(1760., 930.)] {
        let idle = render(&ctx, &mut app, size, vec![Event::PointerGone]);
        let graphs: Vec<_> = idle
            .shapes
            .iter()
            .filter_map(|item| match &item.shape {
                Shape::Rect(s)
                    if s.fill == pal.inset
                        && s.rect.left() < 40.
                        && s.rect.width() > 350.
                        && s.rect.height() > 40. =>
                {
                    Some(s.rect)
                }
                _ => None,
            })
            .collect();
        let [cpu, power] = graphs.as_slice() else {
            panic!("Expected two full-width graphs, got {graphs:?}");
        };
        assert_eq!(cpu.x_range(), power.x_range());
        let (_, title) = labels(&idle)
            .find(|(s, _)| *s == "Load per thread")
            .unwrap();
        let y = title.center().y + 17.;
        assert!(cpu.bottom() < title.top() && y < power.top());
        let mut value_edge = None;
        for (i, pct) in [(0, 0.), (15, 9.2), (16, 86.), (31, 100.)] {
            app.sample.host.cores[i] = pct;
            let x = cpu.left() + cpu.width() * (i as f32 + 0.5) / 32.;
            let frame = render(&ctx, &mut app, size, vec![Event::PointerMoved(pos2(x, y))]);
            assert_eq!(readout_bounds(&frame), Rect::NOTHING);
            let row: Vec<_> = labels(&frame)
                .filter(|(_, r)| {
                    cpu.x_range().contains(r.center().x)
                        && (r.center().y - title.center().y).abs() < 2.
                })
                .collect();
            let (_, id) = row
                .iter()
                .find(|(s, _)| {
                    *s == if cpu.width() < 430. {
                        format!("CPU {i:02}")
                    } else {
                        format!("Logical CPU {i:02}")
                    }
                })
                .unwrap();
            let (_, value) = row
                .iter()
                .find(|(s, _)| *s == format!("{pct:.1}%"))
                .unwrap();
            assert_eq!(value.right(), *value_edge.get_or_insert(value.right()));
            assert!(id.right() < value.left());
            let (_, clock) = row
                .iter()
                .find(|(s, _)| *s == "3.89 GHz")
                .expect("thread clock");
            assert!(value.right() < clock.left());
            assert!(
                row.iter()
                    .filter(|(s, _)| s.starts_with("Avg") || s.starts_with("Peak"))
                    .all(|(_, r)| r.left() > clock.right())
            );
        }
    }
}

#[test]
fn missing_cpu_temperature_keeps_layout_for_one_poll_only() {
    let (_, mut app) = fixture();
    let start = Instant::now();
    for (second, temp, visible) in [
        (0, Some(40.), true),
        (1, None, true),
        (2, None, false),
        (3, Some(41.), true),
        (30, None, false),
    ] {
        app.sample.power.temp_source = temp.map(|_| "CPU probe");
        app.sample.power.cpu_temp_c = temp;
        app.history
            .push(start + Duration::from_secs(second), &app.sample);
        assert_eq!(
            app.history.recent_temperature_source(),
            visible.then_some("CPU probe")
        );
    }
}

#[test]
fn missing_cpu_temperature_removes_the_plot_row_and_instructions() {
    let pal = Skin::Night.palette();
    let (ctx, mut app) = fixture();
    ctx.global_style_mut(|s| s.animation_time = 0.);
    let size = vec2(1350., 790.);
    app.sample.power.temp_source = Some("CPU probe");
    for temperature in [None, Some(65.), None] {
        app.sample.power.cpu_temp_c = temperature;
        populate(&mut app, 6);
        app.dialog = None;
        let home = render(&ctx, &mut app, size, vec![]);
        assert!(!labels(&home).any(|(s, _)| s == "—°C"));
        assert_eq!(
            labels(&home).any(|(s, _)| s == "65°C"),
            temperature.is_some()
        );
        app.dialog = Some(Dialog::Instrument(Instrument::Cpu));
        let _ = render(&ctx, &mut app, size, vec![]);
        let detail = render(&ctx, &mut app, size, vec![]);
        assert!(
            !labels(&detail)
                .any(|(s, _)| s.contains("Shared Memory") || s.contains("No CPU temperature"))
        );
        assert_eq!(
            labels(&detail).any(|(s, _)| s == "CPU temperature"),
            temperature.is_some()
        );
        assert_eq!(
            labels(&detail).any(|(s, _)| s.contains("CPU probe")),
            temperature.is_some()
        );
        let wide = detail.shapes.iter().any(|s| {
            matches!(&s.shape, Shape::Rect(r)
            if r.fill == pal.inset && r.rect.width() > 800. && r.rect.height() > 140.)
        });
        assert_eq!(wide, temperature.is_none());
    }
}

#[test]
fn isolated_peak_speaks_in_dock_and_in_compact_card_without_changing_conversation() {
    use crate::history::Metric;
    use chart::marker::{self, Scope};
    for width in [960., 1760.] {
        let (ctx, mut app) = fixture();
        let size = vec2(width, if width > 1000. { 930. } else { 630. });
        let start = Instant::now();
        for i in 0..=60 {
            let sample = &mut app.sample;
            let peak = i == 41;
            sample.host.cpu_pct = if peak { 82.7 } else { 4. };
            sample.host.processes[0].cpu_pct = if peak { 65.3 } else { 0.1 };
            sample.host.processes[0].name = if peak {
                "Compile".into()
            } else {
                "Other".into()
            };
            sample.host.network.down_bps = if i == 30 { 33 << 20 } else { 0 };
            sample.host.disk.write_bps = if i == 34 { 450 << 20 } else { 0 };
            sample.gpu.adapters[0].usage_pct = Some(if i == 25 { 92.3 } else { 0. });
            let at = start + Duration::from_secs(i);
            app.history.push(at, sample);
            app.byte.journal.push(at, sample, i > 0);
        }
        let _ = render(&ctx, &mut app, size, vec![]);
        let initial = render(&ctx, &mut app, size, vec![]);
        let inspect = |s: &str| {
            labels(&initial)
                .find(|(t, _)| *t == s)
                .unwrap_or_else(|| panic!("no {s} label at {width}"))
                .1
                .center()
        };
        for (label, metric, needle) in [
            ("82.7%", Metric::Cpu, "Compile led"),
            ("92.3%", Metric::Gpu((0, 0)), "GPU hit"),
            ("33.0 MiB/s", Metric::Download, "received"),
            ("450.0 MiB/s", Metric::Write, "written"),
        ] {
            let center = inspect(label);
            let shown = render(&ctx, &mut app, size, vec![Event::PointerMoved(center)]);
            let hover = marker::current(&ctx)
                .unwrap_or_else(|| panic!("no hover at {center:?} for {label}"));
            assert_eq!(hover.spike.metric, metric);
            assert!(hover.scope == Scope::Local);
            assert!(
                labels(&shown).any(|(s, _)| s.contains(needle)),
                "no {needle} at {width}"
            );
            let description = app.byte.describe(hover);
            assert!(description.contains("Quiet periods"));
            assert_eq!(description.contains("Compile"), metric == Metric::Cpu);
            for scope in [Scope::Swarm, Scope::Remote] {
                let foreign = app.byte.describe(marker::Highlight { scope, ..hover });
                assert!(!foreign.contains("Compile"));
            }
            if metric == Metric::Cpu {
                let mut moved = hover;
                moved.spike.at += Duration::from_millis(1);
                assert!(!app.byte.describe(moved).contains("Compile"));
                // A long paused timestamp needs its own line in the compact card.
                let paused = marker::Highlight {
                    scope: Scope::Swarm,
                    age: 3599.,
                    ..hover
                };
                let mut out = ctx.run_ui(RawInput::default(), |ui| {
                    app.byte.spike_card(ui.ctx(), paused, true);
                });
                out.textures_delta.clear();
                let name = labels(&out).find(|(s, _)| *s == "BYTE").unwrap().1;
                let time = labels(&out)
                    .find(|(s, _)| *s == "Swarm · 59m 59s before pause")
                    .unwrap()
                    .1;
                assert!(name.bottom() < time.top());
            }
            let gone = render(&ctx, &mut app, size, vec![Event::PointerGone]);
            assert!(marker::current(&ctx).is_none());
            assert!(!labels(&gone).any(|(s, _)| s.contains("Quiet periods")));
        }
    }
}

#[test]
fn a_second_click_in_the_clear_history_slot_is_safe() {
    let (ctx, mut app) = fixture();
    let size = vec2(960., 630.);
    app.dialog = Some(Dialog::Recording {
        from_settings: false,
    });
    render(&ctx, &mut app, size, vec![]);
    let out = render(&ctx, &mut app, size, vec![]);
    let pos = labels(&out)
        .find(|(s, _)| *s == "Clear history")
        .unwrap()
        .1
        .center();
    click_at(&ctx, &mut app, size, pos);
    let out = render(&ctx, &mut app, size, vec![]);
    assert!(app.confirm_clear);
    assert!(labels(&out).any(|(s, r)| s == "Delete all" && r.right() < pos.x - 70.));
    click_at(&ctx, &mut app, size, pos);
    assert!(!app.confirm_clear && app.recorder.clear_status().is_none());
}

#[test]
fn byte_input_and_quick_questions_stay_put_while_the_answer_changes() {
    let (ctx, mut app) = fixture();
    let size = vec2(1440., 900.);
    app.private = true;
    app.byte.enabled = true;
    let positions = |app: &mut App| {
        let out = render(&ctx, app, size, vec![]);
        let input = ctx.read_response(byte::input_id()).unwrap().rect;
        let prompts = ["Recap", "Task CPU", "Task RAM", "By agent", "Full list"].map(|name| {
            labels(&out)
                .find(|(s, _)| *s == name)
                .unwrap_or_else(|| panic!("missing {name}"))
                .1
        });
        (input, prompts)
    };
    render(&ctx, &mut app, size, vec![]);
    let fixed = positions(&mut app);
    for i in [1, 2, 3, 0] {
        click_at(&ctx, &mut app, size, fixed.1[i].center());
        assert_eq!(positions(&mut app), fixed);
        assert_eq!(app.byte.wants_tasks(), i != 0);
    }
    render(&ctx, &mut app, size, vec![key(Key::Space)]);
    assert!(app.schedule.paused);
    assert_eq!(positions(&mut app), fixed);
}

#[test]
fn closing_to_tray_falls_back_to_the_taskbar_and_never_traps_quit_or_snapshots() {
    for capturing in [false, true] {
        let (ctx, mut app) = fixture();
        let size = vec2(1760., 930.);
        render(&ctx, &mut app, size, vec![]);
        if capturing {
            app.capture = Some(crate::ui::Capture {
                deadline: Instant::now() + Duration::from_secs(30),
                destination: None,
            });
        }
        render(&ctx, &mut app, size, vec![ctrl_key(Key::W)]);
        assert_eq!(app.hide_requested, !capturing);
        let mut frame = eframe::Frame::_new_kittest();
        let out = ctx.run_ui(RawInput::default(), |ui| app.logic(ui.ctx(), &mut frame));
        assert_eq!(
            out.viewport_output[&ViewportId::ROOT]
                .commands
                .contains(&ViewportCommand::Minimized(true)),
            !capturing
        );
        assert!(!app.hide_requested);
        let mut input = RawInput::default();
        input
            .viewports
            .entry(ViewportId::ROOT)
            .or_default()
            .events
            .push(ViewportEvent::Close);
        let out = ctx.run_ui(input, |ui| app.logic(ui.ctx(), &mut frame));
        assert!(
            !out.viewport_output[&ViewportId::ROOT]
                .commands
                .contains(&ViewportCommand::CancelClose)
        );
        if !capturing {
            let quit = render(&ctx, &mut app, size, vec![ctrl_key(Key::Q)]);
            assert!(
                quit.viewport_output[&ViewportId::ROOT]
                    .commands
                    .contains(&ViewportCommand::Close)
            );
        }
    }
}

#[test]
fn a_chart_opens_the_whole_process_list_ranked_by_its_resource() {
    use crate::process::Column;
    for size in [vec2(960., 630.), vec2(1300., 720.), vec2(1760., 930.)] {
        for (kind, column) in [
            (Instrument::Cpu, Column::Cpu),
            (Instrument::Gpu, Column::Gpu),
            (Instrument::Memory, Column::Ram),
            (Instrument::Power, Column::Power),
            (Instrument::Network, Column::Net),
            (Instrument::Disk, Column::Read),
        ] {
            let (ctx, mut app) = fixture();
            app.local_tree = Some(crate::ui::tree::Panel::usage());
            app.table.search("nothing-matches".into());
            app.table.sort.desc = false;
            app.dialog = Some(Dialog::Instrument(kind));
            render(&ctx, &mut app, size, vec![]);
            render(&ctx, &mut app, size, vec![]);
            let out = render(&ctx, &mut app, size, vec![]);
            let bounds = |s: &str| {
                labels(&out)
                    .filter(|(t, _)| *t == s)
                    .last()
                    .unwrap_or_else(|| panic!("missing {s} for {column:?} at {size:?}"))
                    .1
            };
            let title = bounds(kind.style(Skin::Night.palette()).0);
            assert!(title.right() + 8. < bounds("Top processes").left());
            assert!(bounds("Top processes").right() < bounds("30s").left());
            click_label(&ctx, &mut app, size, "Top processes");
            assert!(app.dialog.is_none() && app.local_tree.is_none());
            assert_eq!(app.table.pane, Pane::Processes);
            assert_eq!((app.table.sort.column, app.table.sort.desc), (column, true));
            assert!(app.table.filter.is_empty());
        }
    }
}

#[test]
fn a_chart_opened_over_swarm_returns_to_this_pcs_processes() {
    let (ctx, mut app) = fixture();
    let size = vec2(1440., 800.);
    app.set_dashboard(true);
    app.dialog = Some(Dialog::Instrument(Instrument::Memory));
    click_label(&ctx, &mut app, size, "Top processes");
    assert!(!app.swarm.combined());
    assert_eq!(app.table.pane, Pane::Processes);
}

#[test]
fn byte_opens_the_process_it_names() {
    use crate::patterns::{Finding, Kind, Reports};
    for size in [vec2(960., 630.), vec2(1300., 630.), vec2(1760., 930.)] {
        let (ctx, mut app) = fixture();
        app.byte.enabled = true;
        if size.x < 1300. {
            app.dialog = Some(Dialog::Guide);
        }
        populate(&mut app, 122);
        let mut reports = Reports::default();
        for report in &mut reports {
            report.covered = 60.;
            report.findings.push(Finding {
                name: "Render.exe".into(),
                pid: 122,
                started: 1,
                observed: 60.,
                kind: Kind::SustainedCpu { mean: 30. },
            });
        }
        app.byte.set_patterns(reports);
        app.byte.open_patterns();
        render(&ctx, &mut app, size, vec![]);
        let out = render(&ctx, &mut app, size, vec![]);
        let (_, name) = labels(&out)
            .filter(|(s, _)| *s == "Render.exe")
            .last()
            .unwrap();
        let (_, detail) = labels(&out)
            .find(|(s, r)| s.contains("  ·  ") && r.left() == name.left() && r.top() > name.top())
            .unwrap();
        let (_, value) = labels(&out)
            .find(|(_, r)| r.left() > name.right() && (r.center().y - name.center().y).abs() < 3.)
            .unwrap();
        assert!(detail.right() < value.right() - 17.);
        click_at(
            &ctx,
            &mut app,
            size,
            pos2(value.right() - 5., detail.center().y),
        );
        assert_eq!(app.dialog, Some(Dialog::Process(Identity::Process(122, 1))));
    }
}

#[test]
fn a_named_highlight_opens_one_match_or_filters_to_every_instance() {
    let (_, mut app) = fixture();
    populate(&mut app, 122);
    let name = app.table.active()[0].name.clone();
    let shared = app.table.active().iter().filter(|r| r.name == name).count() > 1;
    app.dialog = Some(Dialog::Guide);
    app.follow(crate::ui::byte::Lead::Name(name.clone()));
    assert_eq!(matches!(app.dialog, Some(Dialog::Process(_))), !shared);
    app.dialog = Some(Dialog::Guide);
    app.follow(crate::ui::byte::Lead::Name("Closed app".into()));
    assert!(app.dialog.is_none());
    assert_eq!(app.table.filter, "Closed app");
}
