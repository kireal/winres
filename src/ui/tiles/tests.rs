use super::*;
use crate::ui::{
    App, Dialog,
    tests::{click_at, click_label, fixture, key, labels, render},
};

#[test]
fn validated_layout_round_trip_and_damage_rejection() {
    let layout = "disk:S,-network:M,-cpu:L,memory:L,power:S,gpu:M";
    assert_eq!(Tiles::parse(layout).unwrap().encode(), layout);
    for bad in [
        layout.replace("disk", "cpu"),
        layout.replace("memory", "ram"),
        layout.replace("network:M", "network:X"),
        layout.replace(",gpu:M", ""),
        format!("{layout},gpu:L"),
    ] {
        assert!(Tiles::parse(&bad).is_none());
    }
}

#[test]
fn sizes_keep_headers_visible_and_reclaim_unused_rows() {
    let mut tiles = Tiles::default();
    for width in [913., 940., 968., 1370., 2100.] {
        let area = rect(10., 69., width, 329.);
        let default = Tiles::default().cells(area, 190., 9.);
        let cpu = ((width - 18.) * 0.4375).round();
        assert_eq!(default[0].1.width(), cpu);
        assert_eq!(default[1].1.width(), ((width - 18. - cpu) * 0.5).round());
        for i in 0..3 {
            assert_eq!(default[i].1.x_range(), default[i + 3].1.x_range());
        }
        for n in 0..=6 {
            for (i, tile) in tiles.0.iter_mut().enumerate() {
                tile.visible = i < n;
            }
            for a in Size::ALL {
                for b in Size::ALL {
                    tiles.0[1].size = a;
                    tiles.0[2].size = b;
                    let mut previous = 0.;
                    for size in Size::ALL {
                        tiles.0[0].size = size;
                        let height = tiles.height(190., 130., 9.);
                        assert_eq!(height < 329., n < 4);
                        let area = area.with_max_y(area.top() + height);
                        let cells = tiles.cells(area, 190., 9.);
                        assert_eq!(cells.len(), n);
                        for (i, &(_, r)) in cells.iter().enumerate() {
                            assert!(area.contains_rect(r));
                            assert!(r.width() >= 230. && r.height() >= 130.);
                            assert!(cells[..i].iter().all(|(_, other)| !r.intersects(*other)));
                        }
                        if n != 0 {
                            let measure = cells[0].1.area();
                            assert!(measure > previous, "{width} {n} {a:?} {b:?} {size:?}");
                            previous = measure;
                            assert_eq!(cells.last().unwrap().1.max, area.max);
                        }
                    }
                }
            }
        }
    }
}

fn draft(app: &App) -> Tiles {
    app.tile_editor.as_ref().unwrap().layout()
}

fn pointer(pos: Pos2, button: PointerButton, pressed: bool) -> Vec<Event> {
    vec![
        Event::PointerMoved(pos),
        Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        },
    ]
}

#[test]
fn settings_drag_resize_hide_restore_and_reset_at_small_size() {
    let (ctx, mut app) = fixture();
    let size = vec2(960., 630.);
    app.schedule.paused = true;
    app.table.expanded = true;
    app.dialog = Some(Dialog::Settings);
    click_label(&ctx, &mut app, size, "Edit Layout");
    assert!(app.tile_editor.is_some() && !app.table.expanded && app.dialog.is_none());
    let frame = render(&ctx, &mut app, size, vec![]);
    let at = |s| {
        labels(&frame)
            .find(|(name, _)| *name == s)
            .unwrap()
            .1
            .center()
    };
    let from = at("CPU");
    let to = at("NETWORK");
    render(
        &ctx,
        &mut app,
        size,
        pointer(from, PointerButton::Primary, true),
    );
    let moving = render(&ctx, &mut app, size, vec![Event::PointerMoved(to)]);
    assert!(labels(&moving).any(|(s, _)| s == "Position 5 of 6"));
    assert_eq!(draft(&app), Tiles::default());
    assert_eq!(app.tiles, Tiles::default());
    render(
        &ctx,
        &mut app,
        size,
        pointer(to, PointerButton::Primary, false),
    );
    assert_eq!(draft(&app).0[4].kind, Instrument::Cpu);
    assert_eq!(draft(&app).0[0].kind, Instrument::Gpu);
    let frame = render(&ctx, &mut app, size, vec![]);
    let small = labels(&frame)
        .find(|(name, _)| *name == "S")
        .unwrap()
        .1
        .center();
    click_at(&ctx, &mut app, size, small);
    assert_eq!(draft(&app).0[0].size, Size::Small);
    render(&ctx, &mut app, size, vec![]);
    let gpu = draft(&app).cells(rect(10., 112., 940., 286.), 147., 9.)[0].1;
    click_at(
        &ctx,
        &mut app,
        size,
        pos2(gpu.right() - 23., gpu.bottom() - 23.),
    );
    assert!(!draft(&app).0[0].visible);
    let frame = render(&ctx, &mut app, size, vec![]);
    let add_gpu = labels(&frame)
        .find(|(s, r)| *s == "GPU" && r.top() < 140.)
        .unwrap()
        .1;
    click_at(&ctx, &mut app, size, add_gpu.center());
    assert!(draft(&app).0[0].visible);
    assert_eq!(draft(&app).0[0].size, Size::Small);
    click_label(&ctx, &mut app, size, "Done");
    assert!(app.tile_editor.is_none() && app.schedule.paused);
    render(&ctx, &mut app, size, vec![]);
    click_at(&ctx, &mut app, size, pos2(60., 110.));
    assert_eq!(app.dialog, Some(Dialog::Instrument(Instrument::Gpu)));
    app.dialog = None;
    app.edit_layout();
    click_label(&ctx, &mut app, size, "Presets");
    click_label(&ctx, &mut app, size, "Reset");
    assert_eq!(draft(&app), Tiles::default());
    assert_eq!(app.tiles.0[0].kind, Instrument::Gpu);
    render(&ctx, &mut app, size, vec![key(Key::Escape)]);
    assert!(app.tile_editor.is_none() && app.schedule.paused);
}

#[test]
fn move_controls_skip_hidden_tiles_and_themes_preserve_the_order_and_sizes() {
    let (ctx, mut app) = fixture();
    let size = vec2(960., 630.);
    app.tiles = Tiles::parse("network:L,-cpu:M,gpu:S,memory:M,disk:L,-power:S").unwrap();
    app.edit_layout();
    let area = rect(10., 148., 940., 250.);
    for theme in Skin::ALL {
        app.dialog = Some(Dialog::Settings);
        click_label(&ctx, &mut app, size, theme.name());
        assert_eq!(app.theme.key, theme.into());
        app.dialog = None;
        let frame = render(&ctx, &mut app, size, vec![]);
        assert_eq!(labels(&frame).filter(|(s, _)| *s == "Size").count(), 4);
        assert!(app.tile_editor.is_some());
        assert_eq!(
            draft(&app).encode(),
            "network:L,-cpu:M,gpu:S,memory:M,disk:L,-power:S"
        );
        let first = draft(&app).cells(area, 121., 9.)[0].1.left_bottom();
        click_at(&ctx, &mut app, size, first + vec2(53., -23.));
        assert_eq!(
            draft(&app).encode(),
            "gpu:S,-cpu:M,network:L,memory:M,disk:L,-power:S"
        );
        render(&ctx, &mut app, size, vec![]);
        let moved = draft(&app).cells(area, 121., 9.)[1].1.left_bottom();
        click_at(&ctx, &mut app, size, moved + vec2(23., -23.));
        assert_eq!(
            draft(&app).encode(),
            "network:L,-cpu:M,gpu:S,memory:M,disk:L,-power:S"
        );
    }
}

#[test]
fn secondary_click_and_empty_layout_both_offer_editing() {
    let (ctx, mut app) = fixture();
    let size = vec2(960., 630.);
    render(&ctx, &mut app, size, vec![]);
    let at = pos2(85., 95.);
    for pressed in [true, false] {
        render(
            &ctx,
            &mut app,
            size,
            pointer(at, PointerButton::Secondary, pressed),
        );
    }
    click_label(&ctx, &mut app, size, "Edit Layout");
    assert!(app.tile_editor.is_some());
    click_label(&ctx, &mut app, size, "Presets");
    click_label(&ctx, &mut app, size, "Processes only");
    click_label(&ctx, &mut app, size, "Done");
    click_label(&ctx, &mut app, size, "Edit Layout");
    click_label(&ctx, &mut app, size, "MEMORY");
    assert!(draft(&app).0[2].visible);
    click_label(&ctx, &mut app, size, "Done");
    render(&ctx, &mut app, size, vec![key(Key::Num1)]);
    assert_eq!(app.dialog, Some(Dialog::Instrument(Instrument::Cpu)));
}

#[test]
fn narrow_tiles_fit_readings_in_either_row_in_every_theme() {
    let (ctx, mut app) = fixture();
    app.sample.power.cpu_watts = Some(153.7);
    app.sample.power.cpu_temp_c = Some(102.);
    app.sample.host.freq_mhz = 4250;
    app.sample.host.cpu_pct = 100.;
    app.sample.gpu.adapters[0].power_w = Some(528.6);
    app.sample.host.network.down_bps = (1 << 30) - 1;
    app.sample.host.network.up_bps = 103 << 20;
    app.sample.host.disk.read_bps = 1023 << 20;
    app.sample.host.disk.write_bps = 12 << 30;
    app.history.push(std::time::Instant::now(), &app.sample);
    for theme in Skin::ALL {
        theme.install(&ctx);
        for height in [130., 190., 224.] {
            let area = rect(0., 0., 940., height * 2. + 9.);
            for _ in 0..6 {
                app.tiles.0.rotate_left(1);
                for (i, tile) in app.tiles.0.iter_mut().enumerate() {
                    tile.size = if i % 3 == 0 { Size::Small } else { Size::Large };
                }
                let input = RawInput {
                    screen_rect: Some(area),
                    ..Default::default()
                };
                let mut frame = ctx.run_ui(input, |ui| {
                    app.dashboard().show(ui, area, height, 9.);
                });
                frame.textures_delta.clear();
                let mut seen = Vec::new();
                for (text, r) in labels(&frame).filter(|(s, _)| !s.is_empty()) {
                    assert!(
                        app.tiles
                            .panels(area, height, 9.)
                            .any(|(_, panel)| panel.expand(1.).contains_rect(r)),
                        "{text} {r:?} in {theme:?}"
                    );
                    let ink = r.shrink2(vec2(0.7, 3.));
                    for &(name, other) in &seen {
                        assert!(
                            !ink.intersects(other),
                            "{text:?} {ink:?} overlaps {name:?} {other:?} in {theme:?}"
                        );
                    }
                    seen.push((text, ink));
                }
            }
        }
    }
}

#[test]
fn editing_leaves_room_for_processes_and_all_restore_buttons_after_zoom() {
    let (ctx, mut app) = fixture();
    app.edit_layout();
    app.byte.enabled = true;
    for window in [vec2(740., 480.), vec2(1300., 810.), vec2(3840., 2160.)] {
        for _ in 0..3 {
            render(&ctx, &mut app, window / ctx.zoom_factor(), vec![]);
        }
        let size = window / ctx.zoom_factor();
        app.tile_editor = Some(Editor::new(Tiles::default()));
        let frame = render(&ctx, &mut app, size, vec![]);
        assert_eq!(labels(&frame).filter(|(s, _)| *s == "Size").count(), 6);
        assert!(labels(&frame).any(|(s, _)| s.contains("Worker-")));
        for tile in &mut app.tile_editor.as_mut().unwrap().draft.layout.0 {
            tile.visible = false;
        }
        let frame = render(&ctx, &mut app, size, vec![]);
        let toolbar = labels(&frame).find(|(s, _)| *s == "Add back").unwrap().1;
        let names: Vec<_> = labels(&frame)
            .filter(|(_, r)| (r.center().y - toolbar.center().y).abs() < 2.)
            .collect();
        for tile in app.tiles.0 {
            let title = tile.kind.style(&palette(&ctx)).0;
            let r = names.iter().find(|(s, _)| *s == title).unwrap().1;
            assert!(r.left() > toolbar.right() && r.right() < size.x);
        }
    }
}

fn shortcut(k: Key, mods: Modifiers) -> Event {
    let mut event = key(k);
    if let Event::Key { modifiers, .. } = &mut event {
        *modifiers = mods;
    }
    event
}

#[test]
fn keyboard_edit_history_is_scoped_reversible_and_independent_of_pause() {
    let (ctx, mut app) = fixture();
    let size = vec2(960., 630.);
    let original = app.tiles;
    let press = |app: &mut App, event| {
        render(&ctx, app, size, vec![event]);
    };
    press(&mut app, shortcut(Key::L, Modifiers::COMMAND));
    press(&mut app, key(Key::ArrowRight));
    press(&mut app, shortcut(Key::ArrowRight, Modifiers::SHIFT));
    assert_eq!(draft(&app).0[2].kind, Instrument::Gpu);
    let moved = draft(&app);
    press(&mut app, key(Key::Minus));
    assert_eq!(draft(&app).0[2].size, Size::Small);
    press(&mut app, key(Key::Backspace));
    assert!(!draft(&app).0[2].visible);
    press(&mut app, shortcut(Key::Z, Modifiers::COMMAND));
    assert!(draft(&app).0[2].visible);
    press(&mut app, shortcut(Key::Y, Modifiers::COMMAND));
    assert!(!draft(&app).0[2].visible);
    press(&mut app, shortcut(Key::Z, Modifiers::COMMAND));
    assert!(draft(&app).0[2].visible);
    press(
        &mut app,
        shortcut(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT),
    );
    assert!(!draft(&app).0[2].visible);
    click_label(&ctx, &mut app, size, "Undo");
    click_label(&ctx, &mut app, size, "Undo");
    assert_eq!(draft(&app), moved);
    press(&mut app, key(Key::Plus));
    assert!(app.tile_editor.as_ref().unwrap().future.is_empty());
    assert_eq!(draft(&app).0[2].size, Size::Large);
    press(&mut app, key(Key::Space));
    assert!(app.schedule.paused);
    let before = draft(&app);
    press(&mut app, key(Key::F));
    assert!(app.table.expanded);
    assert_eq!(app.tiles, original);
    press(&mut app, key(Key::F));
    assert_eq!(draft(&app), before);
    press(&mut app, key(Key::Escape));
    assert!(app.tile_editor.is_none() && app.schedule.paused);
    assert_eq!(app.tiles, original);
    click_label(&ctx, &mut app, size, "Layout");
    press(&mut app, key(Key::Minus));
    let last = draft(&app);
    press(&mut app, shortcut(Key::Enter, Modifiers::COMMAND));
    assert!(app.tile_editor.is_none() && app.dialog.is_none());
    assert_eq!(app.tiles, last);
    assert_ne!(app.tiles, original);
}

#[test]
fn a_drag_previews_real_history_and_records_only_the_drop() {
    let (ctx, mut app) = fixture();
    let size = vec2(960., 630.);
    let start = std::time::Instant::now();
    for i in 0..12 {
        app.history
            .push(start + std::time::Duration::from_secs(i), &app.sample);
    }
    app.edit_layout();
    let initial = render(&ctx, &mut app, size, vec![]);
    assert!(labels(&initial).any(|(s, _)| s == "66.5%"));
    let cpu = app.tiles.cells(rect(10., 112., 940., 286.), 147., 9.)[0].1;
    let from = pos2(cpu.right() - 5., cpu.center().y);
    render(
        &ctx,
        &mut app,
        size,
        pointer(from, PointerButton::Primary, true),
    );
    for (dx, label) in [(110., "Size M"), (190., "Size S"), (95., "Size M")] {
        let frame = render(
            &ctx,
            &mut app,
            size,
            vec![Event::PointerMoved(from - vec2(dx, 0.))],
        );
        assert!(labels(&frame).any(|(s, _)| s == label), "{label}");
        assert_eq!(draft(&app), Tiles::default());
        assert!(app.tile_editor.as_ref().unwrap().past.is_empty());
    }
    render(
        &ctx,
        &mut app,
        size,
        pointer(from - vec2(95., 0.), PointerButton::Primary, false),
    );
    assert_eq!(draft(&app).0[0].size, Size::Medium);
    assert_eq!(app.tile_editor.as_ref().unwrap().past.len(), 1);
    click_label(&ctx, &mut app, size, "Undo");
    assert_eq!(draft(&app), Tiles::default());
    click_label(&ctx, &mut app, size, "Redo");
    assert_eq!(draft(&app).0[0].size, Size::Medium);
    let before = draft(&app);
    render(
        &ctx,
        &mut app,
        size,
        pointer(cpu.center(), PointerButton::Primary, true),
    );
    let away = pos2(542., 301.);
    render(&ctx, &mut app, size, vec![Event::PointerMoved(away)]);
    render(&ctx, &mut app, size, vec![key(Key::Escape)]);
    render(
        &ctx,
        &mut app,
        size,
        pointer(away, PointerButton::Primary, false),
    );
    assert_eq!(draft(&app), before);
    click_label(&ctx, &mut app, size, "Cancel");
    assert_eq!(app.tiles, Tiles::default());
    assert_eq!(app.history.elapsed_seconds(), 11);
}

#[test]
fn context_actions_target_the_clicked_tile_and_can_be_canceled() {
    let (ctx, mut app) = fixture();
    let size = vec2(960., 630.);
    for command in ["Hide NETWORK", "Large"] {
        render(&ctx, &mut app, size, vec![]);
        for down in [true, false] {
            render(
                &ctx,
                &mut app,
                size,
                pointer(pos2(510., 308.), PointerButton::Secondary, down),
            );
        }
        click_label(&ctx, &mut app, size, command);
        let tile = draft(&app).0[4];
        if command == "Large" {
            assert_eq!(tile.size, Size::Large);
        } else {
            assert!(!tile.visible);
        }
        assert_eq!(app.tiles, Tiles::default());
        click_label(&ctx, &mut app, size, "Cancel");
        assert!(app.tile_editor.is_none());
        assert_eq!(app.tiles, Tiles::default());
    }
}

#[test]
fn keyboard_can_restore_any_hidden_tile_and_text_inputs_keep_shortcuts() {
    let (ctx, mut app) = fixture();
    let size = vec2(960., 630.);
    app.edit_layout();
    render(&ctx, &mut app, size, vec![key(Key::Delete)]);
    render(&ctx, &mut app, size, vec![key(Key::Delete)]);
    let before = draft(&app);
    assert!(!before.0[0].visible && !before.0[1].visible);
    render(&ctx, &mut app, size, vec![key(Key::A)]);
    render(&ctx, &mut app, size, vec![key(Key::Tab)]);
    render(&ctx, &mut app, size, vec![key(Key::Enter)]);
    assert!(!draft(&app).0[0].visible && draft(&app).0[1].visible);
    assert!(app.dialog.is_none());
    app.table.search("typing".into());
    app.table.focus();
    render(&ctx, &mut app, size, vec![]);
    let before = draft(&app);
    render(&ctx, &mut app, size, vec![key(Key::Backspace)]);
    assert_eq!(draft(&app), before);
}

#[test]
fn preview_controls_and_values_fit_all_themes_and_tile_counts() {
    let (ctx, mut app) = fixture();
    let size = vec2(960., 630.);
    app.sample.host.cpu_pct = 100.;
    app.sample.host.network.down_bps = 982 << 20;
    app.sample.host.disk.read_bps = (1 << 30) - 1;
    app.history.push(std::time::Instant::now(), &app.sample);
    for theme in Skin::ALL {
        app.theme = theme.design();
        theme.install(&ctx);
        for count in 0..=6 {
            let mut layout = Tiles::parse("network:S,cpu:L,memory:L,disk:S,power:L,gpu:L").unwrap();
            for tile in &mut layout.0[count..] {
                tile.visible = false;
            }
            app.tile_editor = Some(Editor::new(layout));
            let frame = render(&ctx, &mut app, size, vec![]);
            let top = labels(&frame)
                .find(|(s, _)| *s == "Processes")
                .unwrap()
                .1
                .top();
            let mut seen = vec![];
            for (text, r) in
                labels(&frame).filter(|(s, r)| !s.is_empty() && r.top() >= 68. && r.bottom() < top)
            {
                let ink = r.shrink2(vec2(0.7, 3.));
                for &(name, other) in &seen {
                    assert!(
                        !ink.intersects(other),
                        "{text:?} {ink:?} overlaps {name:?} {other:?} in {theme:?} ({count} tiles)"
                    );
                }
                assert!(r.left() >= 0. && r.right() <= size.x);
                seen.push((text, ink));
            }
            assert_eq!(seen.iter().filter(|(s, _)| *s == "Size").count(), count);
        }
    }
}
