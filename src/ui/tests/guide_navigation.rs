//! Exercise the actual guide images, including smaller insets which can
//! otherwise keep the app icon even when the surrounding UI changes theme.
use super::*;

fn images(frame: &FullOutput) -> impl Iterator<Item = &Mesh> {
    frame.shapes.iter().filter_map(|shape| {
        let Shape::Mesh(mesh) = &shape.shape else {
            return None;
        };
        (mesh.texture_id != TextureId::default()
            && shape.clip_rect.contains_rect(mesh.calc_bounds()))
        .then_some(mesh.as_ref())
    })
}

/// Inspect the square inset itself. A matching portrait on the dashboard
/// behind a report should not be able to satisfy this check.
pub(in crate::ui) fn check_avatar(
    ctx: &Context,
    frame: &FullOutput,
    skin: Skin,
    edge: f32,
) -> (TextureId, Rect) {
    let (rect, brush) = frame
        .shapes
        .iter()
        .find_map(|item| {
            let Shape::Rect(shape) = &item.shape else {
                return None;
            };
            let brush = shape.brush.as_ref()?;
            (shape.rect.size() == Vec2::splat(edge) && item.clip_rect.contains_rect(shape.rect))
                .then_some((shape.rect, brush))
        })
        .expect("visible guide avatar");
    let id = brush.fill_texture_id;
    let active = palette(ctx);
    assert_eq!(active.id, skin);
    if let Some(art) = &active.portrait {
        assert_eq!(id, art.texture(ctx), "expected the active pack's portrait");
        assert_eq!(brush.uv, art.uv(1., 0));
        return (id, rect);
    }
    assert_eq!(
        ctx.tex_manager().read().meta(id).unwrap().name,
        skin.guide().name()
    );
    let uv = brush.uv;
    assert_eq!(uv.top(), 0., "insets should show the idle pose");
    assert_eq!(uv.bottom(), 0.2);
    assert!((uv.center().x - 0.5).abs() < 0.001, "centered portrait");
    assert!(
        (uv.width() * 160. - 56.).abs() < 0.01,
        "undistorted portrait"
    );
    (id, rect)
}

pub(in crate::ui) fn fluent() -> std::sync::Arc<theme::Design> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/theme-packs/fluent");
    let design = theme::pack::Source::open(&path).unwrap().design;
    assert_eq!(design.id, Skin::Studio);
    assert_eq!(design.guide.name(), "Pulse");
    assert_eq!(design.portrait.as_ref().unwrap().frames, 1);
    assert!(design.mark.is_some() && design.banner.is_none() && design.warnings().is_empty());
    std::sync::Arc::new(design)
}

pub(in crate::ui) fn aurora() -> std::sync::Arc<theme::Design> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/theme-packs/aurora");
    let design = theme::pack::Source::open(&path).unwrap().design;
    assert!(design.portrait.is_some() && design.banner.is_some() && design.warnings().is_empty());
    std::sync::Arc::new(design)
}

#[test]
fn local_picker_pages_reload_edits_and_keep_the_active_pack_on_error() {
    use std::fs;
    let dir = theme::pack::root().unwrap();
    fs::create_dir(&dir).unwrap();
    for i in 1..=6 {
        let path = dir.join(format!("sky-{i}"));
        fs::create_dir(&path).unwrap();
        let file = serde_json::json!({"schema_version":1,"id":format!("sky-{i}"),
            "name":format!("Sky {i}"),"base":"studio"});
        fs::write(path.join("theme.json"), file.to_string()).unwrap();
    }
    let (ctx, mut app) = launch_fixture(true, "settings");
    assert!(app.preferences.is_none());
    let size = vec2(1370., 840.);
    let select = |app: &mut App, text| click_label(&ctx, app, size, text);
    select(&mut app, "Local (6)");
    select(&mut app, "→");
    select(&mut app, "Sky 6");
    assert_eq!(app.theme.key.key(), "sky-6");
    let path = dir.join("sky-6/theme.json");
    let updated = serde_json::json!({"schema_version":1, "id":"sky-6", "name":"Sky 6",
        "base":"studio", "guide":{"name":"Pip"}});
    fs::write(&path, updated.to_string()).unwrap();
    select(&mut app, "Sky 6");
    assert_eq!(app.theme.guide.name(), "Pip");
    fs::write(&path, b"{").unwrap();
    select(&mut app, "Sky 6");
    assert!(app.theme_error.is_some());
    assert_eq!(app.theme.guide.name(), "Pip");
    let frame = render(&ctx, &mut app, size, vec![]);
    assert!(labels(&frame).any(|(s, _)| s == "Unavailable"));
    // The same card must retry a repaired file, even if the revision
    // matches the last good design. No navigation or restart required.
    fs::write(&path, updated.to_string()).unwrap();
    select(&mut app, "sky-6");
    assert!(app.theme_error.is_none());
    assert_eq!(app.theme.guide.name(), "Pip");
    select(&mut app, "←");
    // Changes to a neighboring card wait for a reload of that card or page.
    fs::write(dir.join("sky-3/theme.json"), b"{").unwrap();
    select(&mut app, "Sky 2");
    assert!(app.theme_error.is_none());
    assert_eq!(app.theme.key.key(), "sky-2");
    let frame = render(&ctx, &mut app, size, vec![]);
    assert!(labels(&frame).any(|(s, _)| s == "Sky 3"));
    select(&mut app, "Sky 3");
    assert!(app.theme_error.is_some());
    assert_eq!(app.theme.key.key(), "sky-2");
    select(&mut app, "Built-in");
    select(&mut app, Skin::Night.name());
    assert_eq!(app.theme.key, Skin::Night.into());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn long_guide_name_fits_the_toolbar_and_leaves_room_for_the_process_note() {
    use crate::patterns::{Finding, Kind, Reports};
    let (ctx, mut app) = fixture();
    let process = &app.table.rows[0];
    let (pid, started) = (process.pid, process.started);
    let mut reports = Reports::default();
    for report in &mut reports {
        report.findings.push(Finding {
            name: process.name.clone(),
            pid,
            started,
            observed: 60.,
            kind: Kind::SustainedCpu { mean: 30. },
        });
    }
    app.byte.set_patterns(reports);
    let note = app.byte.process_note(pid, started).unwrap();
    app.dialog = Some(Dialog::Process(Identity::Process(pid, started)));
    let mut design = theme::Design::builtin(Skin::Studio);
    std::sync::Arc::make_mut(&mut design.guide).name = "Moonbeam".into();
    app.theme = std::sync::Arc::new(design);
    app.theme.install(&ctx);
    let size = vec2(1370., 840.);
    render(&ctx, &mut app, size, vec![]);
    let frame = render(&ctx, &mut app, size, vec![]);
    let toggle = ctx
        .read_response(ViewportId::ROOT.root_ui_id().with("toggle-byte"))
        .unwrap();
    assert!(frame.shapes.iter().any(|s| {
        matches!(&s.shape, Shape::Text(t) if t.galley.text() == "Moonbeam"
            && !t.galley.elided && toggle.rect.contains_rect(Rect::from_min_size(t.pos, t.galley.size())))
    }));
    let (_, text) = labels(&frame).find(|(s, _)| *s == note).unwrap();
    let (_, name) = labels(&frame)
        .find(|(s, r)| *s == "Moonbeam" && (r.center().y - text.center().y).abs() < 1.)
        .unwrap();
    assert!(text.left() >= name.right() + 8.);
}

#[test]
fn studio_packs_keep_their_mark_and_header_on_the_toolbar_rail_and_sidebar() {
    use std::fs;
    let dir = theme::pack::root().unwrap();
    fs::create_dir(&dir).unwrap();
    let night = theme::pack::preset(Skin::Night);
    for file in ["mark.png", "skyline.png"] {
        fs::write(dir.join(file), night.file(file).unwrap()).unwrap();
    }
    let data = serde_json::json!({"schema_version":1, "id":"sky", "name":"Sky",
        "base":"studio", "header":"skyline.png", "mark":"mark.png"});
    fs::write(dir.join("theme.json"), data.to_string()).unwrap();
    let (ctx, mut app) = fixture();
    app.theme = std::sync::Arc::new(theme::pack::Source::open(&dir).unwrap().design);
    fs::remove_dir_all(dir).unwrap();
    app.theme.install(&ctx);
    app.byte.enabled = false;
    let mark = app.theme.mark.as_ref().unwrap().texture(&ctx);
    let header = app.theme.banner.as_ref().unwrap().texture(&ctx);
    for size in [vec2(960., 630.), vec2(1024., 720.), vec2(1370., 840.)] {
        render(&ctx, &mut app, size, vec![]);
        let frame = render(&ctx, &mut app, size, vec![]);
        assert!(
            images(&frame).any(|m| m.texture_id == mark),
            "mark at {size:?}"
        );
        let banner = images(&frame)
            .find(|m| m.texture_id == header)
            .unwrap_or_else(|| panic!("banner at {size:?}"))
            .calc_bounds();
        let speed = ctx
            .read_response(ViewportId::ROOT.root_ui_id().with("speed"))
            .unwrap();
        assert!(banner.right() <= speed.rect.left());
    }
}

#[test]
fn custom_guide_and_banner_replace_the_ones_on_the_open_dashboard() {
    let (ctx, mut app) = launch_fixture(true, "byte");
    app.byte.enabled = true;
    app.private = true;
    let size = vec2(1760., 930.);
    render(&ctx, &mut app, size, vec![]);
    app.theme = aurora();
    app.theme.install(&ctx);
    let frame = render(&ctx, &mut app, size, vec![]);
    let portrait = app.theme.portrait.as_ref().unwrap().texture(&ctx);
    let header = app.theme.banner.as_ref().unwrap().texture(&ctx);
    assert!(images(&frame).any(|m| m.texture_id == portrait));
    assert!(images(&frame).any(|m| m.texture_id == header));
    assert!(labels(&frame).any(|(s, _)| s == "LUMI"));
    assert!(!labels(&frame).any(|(s, _)| s == "BYTE" || s == "VEGA"));
}

fn check_guide(ctx: &Context, frame: &FullOutput, skin: Skin) -> TextureId {
    let area = portrait(frame).0;
    let id = images(frame)
        .find(|m| m.calc_bounds() == area)
        .unwrap()
        .texture_id;
    let guide = skin.guide();
    assert_eq!(
        ctx.tex_manager().read().meta(id).unwrap().name,
        guide.name()
    );
    assert!(labels(frame).any(|(s, r)| s == guide.title()
        && r.center().x >= area.left()
        && r.bottom() <= area.top()));
    id
}

#[test]
fn settings_repaints_the_open_guide_and_the_agent_board_uses_its_texture() {
    let (ctx, mut app) = launch_fixture(true, "settings");
    app.byte.enabled = true;
    let size = vec2(1760., 930.);
    app.private = true;
    app.schedule.paused = true;
    let mut portraits = std::collections::HashMap::new();
    for skin in Skin::ALL {
        click_label(&ctx, &mut app, size, skin.name());
        let frame = render(&ctx, &mut app, size, vec![]);
        let id = check_guide(&ctx, &frame, skin);
        assert!(portraits.insert(id, skin).is_none());
        // The selected swatch and the dock must share one sprite sheet.
        assert_eq!(images(&frame).filter(|m| m.texture_id == id).count(), 2);
        let reactions = format!("{} reactions", skin.guide().name());
        assert!(labels(&frame).any(|(s, _)| s == reactions));
        let shortcut = format!("Show or hide {}", skin.guide().name());
        assert!(labels(&frame).any(|(s, _)| s == shortcut));
    }

    render(&ctx, &mut app, size, vec![key(Key::Escape)]);
    click_label(&ctx, &mut app, size, "Swarm");
    let frame = render(&ctx, &mut app, size, vec![]);
    let pos = labels(&frame)
        .find(|(s, _)| *s == "Agents")
        .unwrap()
        .1
        .center();
    // The board is discarded when its sheet closes. Inject synthetic data
    // in the opening frame so the click never reads a real local job.
    app.agents = Some(agents::Board::empty_fixture());
    let mut events = vec![Event::PointerMoved(pos)];
    events.extend([true, false].map(|pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }));
    render(&ctx, &mut app, size, events);
    assert_eq!(app.dialog, Some(Dialog::Agents));
    // A live theme command can arrive while a sheet is still open.
    for skin in Skin::ALL {
        app.theme = skin.design();
        skin.install(&ctx);
        let frame = render(&ctx, &mut app, size, vec![]);
        let id = check_guide(&ctx, &frame, skin);
        assert_eq!(portraits[&id], skin);
        assert!(labels(&frame).any(|(s, _)| s == "NO RECENT JOBS"));
        assert_eq!(check_avatar(&ctx, &frame, skin, 48.).0, id);
    }
}

#[test]
fn guide_stays_in_sync_across_instruments_and_swarm_tabs() {
    let (ctx, mut app) = launch_fixture(true, "byte");
    app.private = true;
    populate(&mut app, 12);
    let size = vec2(1760., 930.);
    for skin in Skin::ALL {
        app.theme = skin.design();
        skin.install(&ctx);
        let frame = render(&ctx, &mut app, size, vec![]);
        let id = check_guide(&ctx, &frame, skin);
        let check = |app: &mut App| {
            let frame = render(&ctx, app, size, vec![]);
            assert_eq!(check_guide(&ctx, &frame, skin), id);
        };
        let (_, toggle) = labels(&frame)
            .find(|(s, _)| *s == skin.guide().name())
            .unwrap();
        click_at(&ctx, &mut app, size, toggle.center());
        let hidden = render(&ctx, &mut app, size, vec![]);
        assert!(!images(&hidden).any(|m| m.texture_id == id));
        click_label(&ctx, &mut app, size, skin.guide().name());
        check(&mut app);
        for kind in Instrument::ALL {
            let title = kind.style(skin.palette()).0;
            let frame = render(&ctx, &mut app, size, vec![]);
            // Skip the analyzer label in the title bar.
            let (_, r) = labels(&frame)
                .find(|(s, r)| *s == title && r.center().y > 80.)
                .unwrap();
            click_at(&ctx, &mut app, size, r.center());
            assert_eq!(app.dialog, Some(Dialog::Instrument(kind)), "{skin:?}");
            check(&mut app);
            render(&ctx, &mut app, size, vec![key(Key::Escape)]);
        }
        for (name, pane) in [
            ("Containers", Pane::Containers),
            ("Swarm", Pane::Swarm),
            ("Processes", Pane::Processes),
        ] {
            click_label(&ctx, &mut app, size, name);
            assert_eq!(app.table.pane, pane);
            check(&mut app);
            if pane == Pane::Swarm {
                click_label(&ctx, &mut app, size, "Trees");
                assert_eq!(app.dialog, Some(Dialog::Tree));
                for tab in ["Usage", "Tasks", "Tree"] {
                    click_label(&ctx, &mut app, size, tab);
                    check(&mut app);
                    let panel = app.tree.as_ref().unwrap();
                    assert_eq!(panel.is_usage(), tab == "Usage");
                    assert_eq!(panel.is_tasks(), tab != "Tree");
                }
                render(&ctx, &mut app, size, vec![key(Key::Escape)]);
                assert_eq!(app.dialog, None);
            }
        }
        let frame = render(&ctx, &mut app, size, vec![]);
        let (_, scope) = labels(&frame).find(|(s, _)| *s == "Swarm").unwrap();
        click_at(&ctx, &mut app, size, scope.center());
        assert!(app.swarm.combined());
        for tab in ["Usage", "Tasks", "More", "Process trees"] {
            click_label(&ctx, &mut app, size, tab);
            check(&mut app);
            match tab {
                "Usage" => assert!(app.card_tree.as_ref().unwrap().is_usage()),
                "Tasks" => assert!(app.card_tree.as_ref().unwrap().is_tasks()),
                _ => (),
            }
        }
        assert!(
            app.card_tree
                .as_ref()
                .is_some_and(|t| !t.is_tasks() && !t.is_usage())
        );
        let local = if skin == Skin::Studio {
            "Overview"
        } else {
            "This PC"
        };
        let frame = render(&ctx, &mut app, size, vec![]);
        let (_, scope) = labels(&frame).find(|(s, _)| *s == local).unwrap();
        click_at(&ctx, &mut app, size, scope.center());
        assert!(!app.swarm.combined());
        check(&mut app);
    }
}

#[test]
fn clicking_the_guide_button_opens_the_selected_portrait_in_compact_windows() {
    let (ctx, mut app) = fixture();
    let size = vec2(960., 630.);
    for skin in Skin::ALL {
        app.theme = skin.design();
        skin.install(&ctx);
        click_label(&ctx, &mut app, size, skin.guide().name());
        assert_eq!(app.dialog, Some(Dialog::Guide));
        let frame = render(&ctx, &mut app, size, vec![]);
        check_guide(&ctx, &frame, skin);
        click_at(&ctx, &mut app, size, portrait(&frame).0.center());
        let frame = render(&ctx, &mut app, size, vec![]);
        assert!(labels(&frame).any(|(s, _)| s == skin.guide().hello()));
        click_at(&ctx, &mut app, size, portrait(&frame).0.center());
        render(&ctx, &mut app, size, vec![key(Key::Escape)]);
        assert_eq!(app.dialog, None);
    }
}

#[test]
fn closing_history_returns_to_its_opener_across_themes_and_scopes() {
    let (ctx, mut app) = fixture();
    let size = vec2(1370., 840.);
    app.private = true;
    app.schedule.paused = true;
    let root = ViewportId::ROOT.root_ui_id();
    for combined in [false, true] {
        app.set_dashboard(combined);
        for via_settings in [false, true] {
            for close in ["button", "escape", "outside"] {
                app.theme = Skin::Studio.design();
                app.theme.install(&ctx);
                render(&ctx, &mut app, size, vec![]);
                if via_settings {
                    click_label(&ctx, &mut app, size, "Settings");
                    click_label(&ctx, &mut app, size, "History");
                } else {
                    let link = ctx
                        .read_response(root.with(("studio-link", Glyph::Time)))
                        .unwrap();
                    click_at(&ctx, &mut app, size, link.rect.center());
                }
                // A live switch while History is open must not change its destination.
                if close == "escape" {
                    app.theme = Skin::Night.design();
                    app.theme.install(&ctx);
                }
                render(&ctx, &mut app, size, vec![]);
                let frame = render(&ctx, &mut app, size, vec![]);
                let title = labels(&frame)
                    .find(|(s, _)| *s == "HISTORY")
                    .expect("History open")
                    .1;
                match close {
                    "button" => {
                        // The close icon is opposite the title in this centered sheet.
                        let x = size.x - title.left() + 20.;
                        click_at(&ctx, &mut app, size, pos2(x, title.center().y));
                    }
                    "escape" => {
                        render(&ctx, &mut app, size, vec![key(Key::Escape)]);
                    }
                    _ => click_at(&ctx, &mut app, size, pos2(3., 3.)),
                }
                assert_eq!(
                    app.dialog,
                    via_settings.then_some(Dialog::Settings),
                    "close={close} via_settings={via_settings} swarm={combined}"
                );
                assert_eq!(app.swarm.combined(), combined);
                assert!(app.schedule.paused);
                if via_settings {
                    render(&ctx, &mut app, size, vec![]);
                    render(&ctx, &mut app, size, vec![key(Key::Escape)]);
                    assert!(app.dialog.is_none());
                }
            }
        }
    }
}

#[test]
fn launching_history_directly_does_not_open_settings_on_exit() {
    let (ctx, mut app) = launch_fixture(true, "history");
    let size = vec2(1100., 720.);
    for _ in 0..2 {
        render(&ctx, &mut app, size, vec![]);
    }
    assert!(matches!(app.dialog, Some(Dialog::Recording { .. })));
    render(&ctx, &mut app, size, vec![key(Key::Escape)]);
    assert!(app.dialog.is_none());
}

#[test]
fn studio_settings_routes_keep_the_active_guide() {
    let (ctx, mut app) = launch_fixture(true, "byte");
    app.private = true;
    let size = vec2(1760., 930.);
    app.theme = Skin::Studio.design();
    app.theme.install(&ctx);
    click_label(&ctx, &mut app, size, "Settings");
    for (label, target) in [
        (
            "History",
            Dialog::Recording {
                from_settings: true,
            },
        ),
        ("Viewer", Dialog::Viewer),
        ("Licenses", Dialog::Licenses),
        ("Swarm", Dialog::Swarm),
    ] {
        assert_eq!(app.dialog, Some(Dialog::Settings));
        click_label(&ctx, &mut app, size, label);
        for skin in Skin::ALL {
            app.theme = skin.design();
            skin.install(&ctx);
            let frame = render(&ctx, &mut app, size, vec![]);
            assert_eq!(app.dialog.as_ref(), Some(&target));
            check_guide(&ctx, &frame, skin);
        }
        click_at(&ctx, &mut app, size, pos2(5., 5.));
    }
    assert_eq!(app.dialog, None);
}

#[test]
fn studio_guide_settings_and_layout_remain_reachable_as_the_sidebar_collapses() {
    let (ctx, mut app) = fixture();
    let root = ViewportId::ROOT.root_ui_id();
    app.theme = Skin::Studio.design();
    app.theme.install(&ctx);
    let guide = app.theme.guide.clone();
    // The minimum physical window scales to a larger logical surface.
    // Check both the icon rail and the narrower toolbar fallback.
    for window in [
        vec2(740., 480.),
        vec2(960., 630.),
        vec2(1024., 720.),
        vec2(1300., 810.),
        vec2(1370., 840.),
    ] {
        for _ in 0..2 {
            render(&ctx, &mut app, window / ctx.zoom_factor(), vec![]);
        }
        let size = window / ctx.zoom_factor();
        if !app.byte_docked(&ctx) {
            click_label(&ctx, &mut app, size, guide.name());
            if size.x < 1300. {
                assert_eq!(app.dialog, Some(Dialog::Guide), "{window:?}");
            } else {
                assert!(app.byte_docked(&ctx), "{window:?}");
                // Docking can move Settings from the wide sidebar to the icon rail.
                render(&ctx, &mut app, size, vec![]);
            }
        }
        let frame = render(&ctx, &mut app, size, vec![]);
        check_guide(&ctx, &frame, Skin::Studio);
        if app.dialog.is_some() {
            render(&ctx, &mut app, size, vec![key(Key::Escape)]);
            render(&ctx, &mut app, size, vec![]);
        }
        let settings = ctx
            .read_response(root.with(("studio-link", Glyph::Settings)))
            .or_else(|| ctx.read_response(root.with("settings")))
            .expect("settings button");
        assert!(ctx.content_rect().contains_rect(settings.rect));
        click_at(&ctx, &mut app, size, settings.rect.center());
        assert_eq!(app.dialog, Some(Dialog::Settings), "{window:?}");
        for (action, finish) in [("Edit Layout", "Cancel"), ("Layout", "Done")] {
            click_label(&ctx, &mut app, size, action);
            assert!(
                app.tile_editor.is_some() && app.dialog.is_none(),
                "{action} at {window:?}"
            );
            click_label(&ctx, &mut app, size, finish);
            assert!(app.tile_editor.is_none(), "{finish} at {window:?}");
        }
    }
}

#[test]
fn static_portraits_dont_advertise_animations_or_erase_the_saved_motion_choice() {
    let (ctx, mut app) = fixture();
    let size = vec2(1540., 910.);
    app.dialog = Some(Dialog::Settings);
    app.reactions_override = Some(true);
    app.byte_reactions = true;
    for design in [fluent(), aurora(), Skin::Cascade.design()] {
        app.theme = design.clone();
        design.install(&ctx);
        render(&ctx, &mut app, size, vec![]);
        let frame = render(&ctx, &mut app, size, vec![]);
        let animated = design.key == Skin::Cascade.into();
        let label = format!("{} reactions", design.guide.name());
        assert_eq!(labels(&frame).any(|(s, _)| s == label), animated);
        assert_eq!(labels(&frame).any(|(s, _)| s == "Static image"), !animated);
        assert!(app.byte_reactions && app.reactions_override == Some(true));
    }
}
