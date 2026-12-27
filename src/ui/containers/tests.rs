use super::*;

fn row(name: &str, value: Option<u64>) -> Container {
    Container {
        name: name.into(),
        id: format!("{:0>64}", name),
        image: format!("example/{name}:test"),
        status: "Up 1 minute".into(),
        cpu_usec: Some(1_234_567),
        cpu_pct: value.map(|n| n as f32),
        memory: value,
        limit: Some(1 << 30),
        pids: value,
        read: value,
        write: value,
    }
}

fn fixture() -> View {
    let mut view = View::default();
    view.set(vec![
        Engine {
            name: "WSL · First · Docker".into(),
            rows: vec![
                row("missing", None),
                row("small", Some(0)),
                row("large", Some(230)),
            ],
            ..Default::default()
        },
        Engine {
            name: "Empty".into(),
            status: Some("Unavailable".into()),
            ..Default::default()
        },
        Engine {
            name: "Last · Docker".into(),
            rows: vec![row("other", Some(300))],
            ..Default::default()
        },
    ]);
    view
}

#[test]
fn ordering_preserves_groups_missing_last_and_multi_cpu_values() {
    let mut view = fixture();
    for col in [Cpu, Memory, Read, Write, Pids] {
        if view.column != col {
            view.sort_by(col);
        }
        assert_eq!(view.lines[1], Line::Row { engine: 0, row: 2 });
        view.cycle_sort(true);
        assert_eq!(view.lines[1], Line::Row { engine: 0, row: 1 });
        assert_eq!(view.lines[3], Line::Row { engine: 0, row: 0 });
        assert_eq!(
            view.lines[4],
            Line::Heading {
                engine: 1,
                count: 0,
                metadata_only: false,
            }
        );
        assert_eq!(view.lines[6], Line::Row { engine: 2, row: 0 });
    }
    assert_eq!(cpu(&view.engines[0].rows[2]), Some(230.));
    assert_eq!(
        cpu(&Container {
            cpu_pct: Some(f32::NAN),
            ..Default::default()
        }),
        None
    );
    assert_eq!(rate(None), fmt::DASH);
    assert_eq!(rate(Some(0)), "0 B/s");
}

#[test]
fn metadata_only_engines_keep_diagnostics_if_the_last_container_exits() {
    let mut view = View {
        filter: "demo".into(),
        ..Default::default()
    };
    let mut engine = Engine {
        name: "Local · Docker".into(),
        rows: vec![Container {
            name: "demo".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    view.set(vec![engine.clone()]);
    assert!(matches!(
        view.lines[0],
        Line::Heading {
            metadata_only: true,
            ..
        }
    ));
    engine.rows.clear();
    engine.status = Some("Unavailable".into());
    view.set(vec![engine]);
    assert!(matches!(view.lines[0], Line::Heading { count: 0, .. }));
}

#[test]
fn search_checks_name_image_distro_and_id_prefix_without_hiding_errors() {
    let mut view = fixture();
    view.engines[0].rows[1].id = "abc123456789ef00".into();
    for text in ["SmAlL", "EXAMPLE/small:TEST", "ABC123", "abc123456789ef00"] {
        view.filter = text.into();
        view.changed();
        assert_eq!((view.matching, view.total), (1, 4));
        assert_eq!(view.lines[1], Line::Row { engine: 0, row: 1 });
        assert_eq!(view.lines.len(), 3);
        assert!(matches!(
            view.lines[2],
            Line::Heading {
                engine: 1,
                count: 0,
                ..
            }
        ));
    }
    view.filter = "789ef".into();
    view.changed();
    assert_eq!(view.matching, 0);
    assert!(matches!(view.lines[..], [Line::Heading { engine: 1, .. }]));
    view.filter = "First".into();
    view.changed();
    assert_eq!(view.matching, 3);
    assert!(view.clear_filter());
    assert!(!view.clear_filter());
    assert_eq!(view.lines.len(), 7);
}

#[test]
fn keyboard_details_stay_on_the_selected_id_across_sort_and_close_when_it_exits() {
    let mut view = fixture();
    view.toggle_details();
    assert!(!view.details_open);
    view.navigate(1);
    view.toggle_details();
    assert!(view.details_open);
    view.cycle_sort(true);
    assert_eq!(view.selected, Some(2));
    let expected = Line::Row { engine: 0, row: 2 };
    for _ in 0..Column::ALL.len() {
        view.cycle_sort(false);
        assert_eq!(view.lines[view.selected.unwrap()], expected);
        assert!(view.scroll_to && view.details_open);
    }
    assert!(view.dismiss_details());
    assert!(!view.dismiss_details());
    view.toggle_details();
    let mut next = view.engines.clone();
    next[0].rows.pop();
    view.set(next);
    assert_eq!(view.selected, None);
    assert!(!view.details_open);
}

#[test]
fn selection_skips_headings_and_tracks_the_same_container_after_reordering() {
    let mut view = fixture();
    view.navigate(1);
    assert_eq!(view.selected, Some(1));
    view.navigate(3);
    assert_eq!(view.selected, Some(6));
    view.navigate(-1);
    assert_eq!(view.selected, Some(3));
    let mut next = view.engines.clone();
    next.swap(0, 2);
    next[2].rows[0].cpu_pct = Some(520.);
    view.set(next);
    assert_eq!(view.selected, Some(4));
    view.set(vec![]);
    assert_eq!(view.selected, None);
}

#[test]
fn compact_and_expanded_layouts_keep_all_resource_headers() {
    for w in [889., 950., 1120., 1920., 3840.] {
        for sorted in Column::ALL {
            let cols = columns(rect(0., 0., w, 30.), sorted);
            assert_eq!(cols.last().unwrap().1.right(), w);
            for (col, area) in cols {
                assert!(area.width() >= 60. || (col == ShortId && sorted != ShortId));
            }
        }
    }
}

#[test]
fn headless_view_renders_empty_loading_filtered_and_scrolling_states() {
    let ctx = Context::default();
    configure(&ctx);
    let mut view = View::default();
    for size in [vec2(913., 175.), vec2(1520., 480.), vec2(3840., 2080.)] {
        let draw = |v: &mut View, paused: bool, loading: bool| {
            let area = Rect::from_min_size(Pos2::ZERO, size);
            let input = RawInput {
                screen_rect: Some(area),
                ..Default::default()
            };
            let mut expanded = false;
            let mut output = ctx.run_ui(input, |ui| {
                v.show(ui, area, &mut expanded, paused, loading);
            });
            output.textures_delta.clear();
            let meshes = ctx.tessellate(output.shapes, output.pixels_per_point);
            assert!(!meshes.is_empty());
            for item in meshes {
                if let epaint::Primitive::Mesh(mesh) = item.primitive {
                    assert!(mesh.is_valid());
                    assert!(mesh.vertices.iter().all(|v| v.pos.is_finite()));
                }
            }
        };
        view.set(vec![]);
        draw(&mut view, false, true);
        draw(&mut view, true, false);
        draw(&mut view, false, false);
        view.set(vec![Engine {
            name: "Offline".into(),
            status: Some("Unavailable".into()),
            ..Default::default()
        }]);
        draw(&mut view, false, false);
        view.set(vec![Engine {
            name: "Example · Docker".into(),
            rows: (0..1000)
                .map(|i| row(&format!("demo-{i}"), Some(i)))
                .collect(),
            ..Default::default()
        }]);
        view.filter = "unmatched".into();
        view.changed();
        draw(&mut view, false, false);
        view.clear_filter();
        view.navigate(1);
        view.navigate(999);
        draw(&mut view, false, false);
        assert!(view.offset > 0.);
        view.toggle_details();
        draw(&mut view, false, false);
        assert!(view.dismiss_details());
    }
}
