//! Follow dashboard actions through the actual hit targets, including a local pack.
use super::*;

#[test]
fn compact_guide_escape_clears_the_question_before_closing() {
    let (ctx, mut app) = fixture();
    let size = vec2(960., 630.);
    app.private = true;
    for design in designs() {
        app.theme = design.clone();
        design.install(&ctx);
        click_label(&ctx, &mut app, size, design.guide.name());
        assert_eq!(app.dialog, Some(Dialog::Guide));
        click_label(&ctx, &mut app, size, "30 min");
        assert_eq!(app.byte.window, 1800);
        let input = ctx.read_response(byte::input_id()).unwrap().rect;
        click_at(&ctx, &mut app, size, input.center());
        render(
            &ctx,
            &mut app,
            size,
            vec![Event::Text("unfinished question".into())],
        );
        render(&ctx, &mut app, size, vec![key(Key::Escape)]);
        assert_eq!(app.dialog, Some(Dialog::Guide));
        assert!(!ctx.memory(|m| m.has_focus(byte::input_id())));
        let out = render(&ctx, &mut app, size, vec![]);
        assert!(
            labels(&out).any(|(s, _)| s.starts_with("Ask ") && s.contains(design.guide.name()))
        );
        click_label(&ctx, &mut app, size, "Task RAM");
        let out = render(&ctx, &mut app, size, vec![]);
        assert!(labels(&out).any(|(s, _)| s == "TASKS BY AGENT"));
        click_label(&ctx, &mut app, size, design.guide.recap());
        let out = render(&ctx, &mut app, size, vec![]);
        assert!(labels(&out).any(|(s, _)| s == "HIGHLIGHTS"));
        render(&ctx, &mut app, size, vec![key(Key::Escape)]);
        assert!(app.dialog.is_none());
    }
}

#[test]
fn empty_charts_keep_grid_lines_clear_of_the_waiting_message() {
    let (ctx, mut app) = fixture();
    app.sample = Sample::default();
    app.table = Table::default();
    app.table.update(&mut app.sample, false);
    for design in designs() {
        app.theme = design.clone();
        design.install(&ctx);
        for size in [vec2(960., 630.), vec2(1300., 810.), vec2(1760., 930.)] {
            let out = render(&ctx, &mut app, size, vec![]);
            assert!(labels(&out).any(|(s, _)| s == "Process counters unavailable"));
            let mut count = 0;
            for (_, r) in labels(&out).filter(|(s, _)| *s == "Waiting for data") {
                count += 1;
                assert!(
                    !out.shapes.iter().any(|item| {
                        let Shape::Rect(line) = &item.shape else {
                            return false;
                        };
                        [design.axis, design.grid_x, design.grid_y].contains(&line.fill)
                            && line.rect.intersects(r)
                    }),
                    "line across {r:?} at {size:?} in {:?}",
                    design.key
                );
            }
            // The GPU tile displays a dedicated no-hardware message.
            assert_eq!(count, 5);
        }
    }
}

#[test]
fn local_tree_opens_with_whole_rows_and_keeps_the_process_sort() {
    use crate::process::Column;
    let (ctx, mut app) = fixture();
    app.private = true;
    app.byte.enabled = true;
    for design in designs() {
        app.theme = design.clone();
        design.install(&ctx);
        for size in [vec2(960., 630.), vec2(1300., 810.), vec2(1760., 930.)] {
            let click = |app: &mut App, label| click_label(&ctx, app, size, label);
            click(&mut app, "Write");
            assert_eq!(app.table.sort.column, Column::Write);
            let sort = app.table.sort;
            click(&mut app, "Tree");
            click(&mut app, "Branch RAM");
            let out = render(&ctx, &mut app, size, vec![]);
            let mut rows = 0;
            for item in &out.shapes {
                let Shape::Text(text) = &item.shape else {
                    continue;
                };
                // The branch totals sit above the name to make room for meters.
                // A sliver of the next total can appear even when its name is hidden.
                let label = text.galley.text();
                let worker = label.starts_with("Worker-");
                if !worker && !label.ends_with(" MiB") {
                    continue;
                }
                let r = Rect::from_min_size(text.pos, text.galley.size());
                if r.intersects(item.clip_rect) {
                    assert!(
                        item.clip_rect.contains_rect(r),
                        "partial row {r:?} at {size:?} in {:?}",
                        design.key
                    );
                    rows += usize::from(worker);
                }
            }
            assert!(rows >= 3);
            click(&mut app, "Usage");
            assert!(app.local_tree.as_ref().unwrap().is_usage());
            click(&mut app, "Tasks");
            assert!(app.local_tree.as_ref().unwrap().is_tasks());
            click(&mut app, "Process");
            assert!(app.local_tree.is_none());
            assert_eq!(app.table.sort, sort);
        }
    }
}
