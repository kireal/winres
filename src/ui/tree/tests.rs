use super::*;
use crate::{
    process::Identity,
    telemetry::host::ProcessSample,
    ui::tests::{click_at, click_label, fixture, key, labels, render},
};
use eframe::egui::Key as K;

fn family() -> (Context, App) {
    let (ctx, mut app) = fixture();
    // This fixture already supplies anonymized samples. Never open a real board.
    app.private = true;
    app.sample.host.processes = [
        (51, 1, "claude"),
        (52, 51, "agent"),
        (53, 52, "bash"),
        (54, 53, "data-loader"),
        (55, 1, "browser"),
    ]
    .into_iter()
    .map(|(pid, parent_pid, name)| ProcessSample {
        pid,
        parent_pid,
        started: u64::from(pid),
        name: name.into(),
        cpu_pct: 3.,
        rates_valid: true,
        memory: 1 << 20,
        ..Default::default()
    })
    .collect();
    app.table.update(&mut app.sample.clone(), false);
    (ctx, app)
}

#[test]
fn a_tree_fits_the_local_table_and_restores_the_users_list_grouping() {
    for size in [vec2(960., 630.), vec2(1760., 930.)] {
        let (ctx, mut app) = family();
        app.table.toggle_grouping();
        click_label(&ctx, &mut app, size, "Tree");
        let frame = render(&ctx, &mut app, size, vec![]);
        assert!(!app.can_mirror());
        assert!(labels(&frame).any(|(s, _)| s == "Process"));
        let panel = app.local_tree.as_ref().unwrap();
        assert_eq!(
            panel.machines[0]
                .visible
                .iter()
                .map(|r| r.depth)
                .collect::<Vec<_>>(),
            [0, 1, 2, 3, 0]
        );
        render(&ctx, &mut app, size, vec![key(K::F)]);
        assert!(app.table.expanded);
        let frame = render(&ctx, &mut app, size, vec![key(K::G)]);
        let panel = app.local_tree.as_ref().unwrap();
        assert_eq!(panel.groups.items.len(), 1);
        assert!(labels(&frame).any(|(s, _)| s == "Data load"));
        render(&ctx, &mut app, size, vec![key(K::T)]);
        assert!(app.local_tree.is_none() && app.table.grouped && app.can_mirror());
    }
}

#[test]
fn local_tasks_are_reachable_in_the_compact_process_table() {
    let (ctx, mut app) = family();
    let size = vec2(960., 630.);
    click_label(&ctx, &mut app, size, "Tree");
    render(&ctx, &mut app, size, vec![]);
    // The detached test monitor reports STOPPED. Freeze a synthetic live
    // observation so this exercises the compact task rows as well.
    let panel = app.local_tree.as_mut().unwrap();
    panel.machines[0].contributes = true;
    panel.frozen = true;
    click_label(&ctx, &mut app, size, "Tasks");
    let out = render(&ctx, &mut app, size, vec![]);
    assert!(app.local_tree.as_ref().unwrap().is_tasks());
    assert!(labels(&out).any(|(text, _)| text == "Data load"));
    click_label(&ctx, &mut app, size, "Tree");
    assert!(!app.local_tree.as_ref().unwrap().is_tasks());
    let process = labels(&out)
        .find(|(s, _)| *s == "Process")
        .unwrap()
        .1
        .center();
    click_at(&ctx, &mut app, size, process);
    assert!(app.local_tree.is_none());
}

#[test]
fn a_frozen_search_does_not_change_the_table_or_trigger_shortcuts() {
    let (ctx, mut app) = family();
    let size = vec2(1760., 930.);
    app.table.expanded = true;
    render(&ctx, &mut app, size, vec![]);
    render(&ctx, &mut app, size, vec![key(K::T)]);
    click_label(&ctx, &mut app, size, "More");
    click_label(&ctx, &mut app, size, "Agent tools");
    assert_eq!(
        app.local_tree.as_ref().unwrap().machines[0].visible.len(),
        4
    );
    click_label(&ctx, &mut app, size, "More");
    click_label(&ctx, &mut app, size, "Freeze");
    app.sample.host.processes.clear();
    app.table.update(&mut app.sample.clone(), false);
    render(
        &ctx,
        &mut app,
        size,
        vec![key(K::Slash), Event::Text("/".into())],
    );
    render(
        &ctx,
        &mut app,
        size,
        vec![key(K::T), key(K::G), Event::Text("load".into())],
    );
    let panel = app.local_tree.as_ref().unwrap();
    assert!(panel.frozen && !panel.filter.agents && !panel.filter.grouped);
    assert_eq!(panel.filter.query, "load");
    assert_eq!(panel.machines[0].visible.len(), 4);
    click_label(&ctx, &mut app, size, "More");
    click_label(&ctx, &mut app, size, "Freeze");
    render(&ctx, &mut app, size, vec![]);
    let m = &app.local_tree.as_ref().unwrap().machines[0];
    assert!(m.visible.is_empty());
    assert_eq!(app.table.filter, "");
}

#[test]
fn process_inspector_focus_cannot_follow_a_reused_pid() {
    let (ctx, mut app) = family();
    let size = vec2(1120., 710.);
    app.dialog = Some(Dialog::Process(Identity::Process(54, 54)));
    click_label(&ctx, &mut app, size, "Show tree");
    assert_eq!(app.dialog, Some(Dialog::Tree));
    render(&ctx, &mut app, size, vec![]);
    assert_eq!(app.tree.as_ref().unwrap().machines[0].visible.len(), 4);
    app.sample.host.processes[3].started = 555;
    app.table.update(&mut app.sample.clone(), false);
    let out = render(&ctx, &mut app, size, vec![]);
    assert!(labels(&out).any(|(s, _)| s == "Focused process no longer present"));
    render(&ctx, &mut app, size, vec![key(K::Slash)]);
    assert!(app.tree.as_ref().unwrap().filter.focus.is_none());
}

#[test]
fn private_parent_aliases_reject_newer_parents_and_missing_processes() {
    assert_eq!(
        masked_parents([(50, 0, 10), (40, 50, 12), (60, 50, 5), (70, 3, 18)].into_iter()),
        [0, 100, 0, 0]
    );
}

#[test]
fn local_process_modes_keep_the_same_targets_through_counts_filters_and_drills() {
    for (size, byte, full) in [
        (vec2(960., 630.), false, false),
        (vec2(1360., 850.), true, false),
        (vec2(1760., 930.), false, true),
    ] {
        let (ctx, mut app) = family();
        app.byte.enabled = byte;
        app.table.expanded = full;
        let render_bar = |out: &FullOutput| {
            let y = labels(out)
                .find(|(s, _)| *s == "Processes")
                .unwrap()
                .1
                .center()
                .y;
            ["Process", "Tree", "Usage", "Tasks", "More"].map(|label| {
                labels(out)
                    .find(|(s, r)| *s == label && (r.center().y - y).abs() < 1.)
                    .unwrap_or_else(|| panic!("missing {label} at {size:?}"))
                    .1
            })
        };
        let draw = |app: &mut App| render(&ctx, app, size, vec![]);
        draw(&mut app);
        let initial = render_bar(&draw(&mut app));
        assert!(initial.windows(2).all(|w| w[0].right() < w[1].left()));
        let search = |id| ctx.read_response(id).unwrap().rect;
        let field = search(crate::ui::table::search_id());
        assert!(field.width() >= 55. && field.right() < initial[0].left());
        let mut sample = app.sample.clone();
        sample.host.processes = (1..=1320)
            .map(|pid| ProcessSample {
                pid,
                started: pid.into(),
                name: "worker".into(),
                ..Default::default()
            })
            .collect();
        app.table.update(&mut sample, false);
        app.table.search("worker".into());
        assert_eq!(render_bar(&draw(&mut app)), initial);
        assert_eq!(search(crate::ui::table::search_id()), field);
        app.table.update(&mut app.sample.clone(), false);
        app.table.toggle_grouping();
        assert_eq!(render_bar(&draw(&mut app)), initial);
        for index in [3, 3, 2, 1, 0, 2, 0, 1, 3, 0] {
            let pos = initial[index].center();
            for pressed in [true, false] {
                let out = render(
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
                assert_eq!(render_bar(&out), initial);
            }
            assert_eq!(render_bar(&draw(&mut app)), initial);
            assert_eq!(View::current(app.local_tree.as_ref()), VIEWS[index]);
            let id = if index == 0 {
                crate::ui::table::search_id()
            } else {
                search_id(true)
            };
            assert_eq!(search(id), field);
            assert!(app.table.grouped && app.table.filter == "worker");
            if index == 1 {
                let t = app.local_tree.as_ref().unwrap();
                assert!(!t.filter.grouped && t.machines[0].visible.len() == 5);
            }
        }
        click_at(&ctx, &mut app, size, initial[4].center());
        click_label(&ctx, &mut app, size, "Group apps");
        assert!(!app.table.grouped);
        assert_eq!(render_bar(&draw(&mut app)), initial);
    }
}

#[test]
fn tree_search_escapes_before_the_sheet_and_shortcuts_ignore_the_hidden_list() {
    let (ctx, mut app) = family();
    let size = vec2(1320., 820.);
    let sort = app.table.sort;
    click_label(&ctx, &mut app, size, "Tasks");
    render(&ctx, &mut app, size, vec![key(K::S), key(K::W), key(K::R)]);
    assert_eq!(app.table.sort, sort);
    render(&ctx, &mut app, size, vec![key(K::T)]);
    assert_eq!(View::current(app.local_tree.as_ref()), View::Tree);
    for inline in [true, false] {
        if !inline {
            app.dialog = Some(Dialog::Tree);
            render(&ctx, &mut app, size, vec![]);
        }
        render(&ctx, &mut app, size, vec![key(K::Slash)]);
        render(&ctx, &mut app, size, vec![Event::Text("loader".into())]);
        let query = |app: &App| {
            let panel = if inline { &app.local_tree } else { &app.tree };
            panel.as_ref().unwrap().filter.query.clone()
        };
        assert_eq!(query(&app), "loader");
        render(&ctx, &mut app, size, vec![key(K::Escape)]);
        assert_eq!(query(&app), "");
        assert_eq!(app.dialog.is_some(), !inline);
    }
}

#[test]
fn only_the_expanded_panel_refreshes_and_the_dashboard_keeps_its_history() {
    let (ctx, mut app) = family();
    let size = vec2(1360., 850.);
    app.local_tree = Some(Panel::usage());
    let draw = |app: &mut App| render(&ctx, app, size, vec![]);
    draw(&mut app);
    let rev = app.table.revision;
    let mut expanded = Panel::usage();
    expanded.groups = app.local_tree.as_ref().unwrap().groups.expanded();
    app.tree = Some(expanded);
    app.dialog = Some(Dialog::Tree);
    app.table.update(&mut app.sample.clone(), false);
    draw(&mut app);
    assert_eq!(
        app.local_tree.as_ref().unwrap().machines[0].revision,
        Some(rev)
    );
    let sheet = app.tree.as_mut().unwrap();
    assert_eq!(sheet.machines[0].revision, Some(app.table.revision));
    let point = Id::unique("new observation");
    sheet
        .groups
        .usage
        .history
        .record_at(std::time::Instant::now(), |f| {
            f.add(point, Default::default(), false)
        });
    app.dialog = None;
    draw(&mut app);
    assert!(app.tree.is_none());
    let card = app.local_tree.as_ref().unwrap();
    assert_eq!(card.machines[0].revision, Some(app.table.revision));
    assert_eq!(card.groups.usage.history.samples(point), 1);
    // A sheet opened directly by the process inspector has its own history.
    app.dialog = Some(Dialog::Tree);
    draw(&mut app);
    app.dialog = None;
    draw(&mut app);
    assert_eq!(
        app.local_tree
            .as_ref()
            .unwrap()
            .groups
            .usage
            .history
            .samples(point),
        1
    );
}

#[test]
fn returning_to_tree_or_filtering_agents_preserves_the_chosen_machine() {
    let source = Source::Peer(7);
    let mut tab = Some(Panel::focused(source.clone(), None));
    let panel = tab.as_mut().unwrap();
    panel.offset = 180.;
    panel.filter.query = "data".into();
    View::Tasks.select(&mut tab);
    View::Usage.select(&mut tab);
    View::Tree.select(&mut tab);
    let mut panel = tab.unwrap();
    assert_eq!(panel.selected, Some(source.clone()));
    assert_eq!(panel.restore, Some(180.));
    assert_eq!(panel.filter.query, "data");
    panel.focus_branch(source.clone(), (54, 1));
    panel.tool(toolbar::Tool::Agents);
    assert_eq!(panel.selected, Some(source));
    assert!(panel.filter.agents && panel.filter.focus.is_none());
    panel.tool(toolbar::Tool::Launcher);
    assert!(panel.selected.is_none() && panel.filter.grouped);
}
