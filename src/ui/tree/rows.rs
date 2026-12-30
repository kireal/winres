use super::*;
use crate::{
    process::tree::{Hop, Work},
    ui::activity,
};

#[derive(Default)]
pub(super) struct Display {
    pub weight: Option<f32>,
    pub paths: bool,
    pub global: bool,
    pub hop: Option<Hop>,
}

pub(super) fn columns(r: Rect, global: bool) -> [Rect; 7] {
    let mut right = r.right() - 5.;
    let scale = ((r.width() - if global { 325. } else { 213. }) / 598.).clamp(0.79, 1.);
    let mut take = |w: f32| {
        let cell = rect(right - w * scale, r.top(), w * scale - 8., r.height());
        right -= w * scale;
        cell
    };
    let ram = take(143.);
    let cpu = take(138.);
    let own_ram = take(115.);
    let own_cpu = take(85.);
    let pid = take(85.);
    let host = if global {
        take((r.width() * 0.165).clamp(148., 220.))
    } else {
        Rect::NOTHING
    };
    [r.with_max_x(right), pid, own_cpu, own_ram, cpu, ram, host]
}

pub(super) fn headers(ui: &Ui, bar: Rect, order: &mut Order, global: bool) {
    let pal = palette(ui.ctx());
    let p = ui.painter();
    fill(p, bar, pal.inset);
    let cells = columns(bar.with_max_x(bar.right() - 8.), global);
    if global {
        left(
            p,
            cells[6].left() + if cells[6].width() < 154. { 16. } else { 9. },
            bar.center().y,
            "Host",
            sans(13.),
            pal.secondary,
        );
    }
    for (i, (name, next, color)) in [
        ("Process", Some(Order::Name), pal.bright),
        ("PID", None, pal.muted),
        ("CPU", None, pal.muted),
        ("Memory", None, pal.muted),
        (
            if global { "Branch cores" } else { "Branch CPU" },
            Some(Order::Cpu),
            pal.accent,
        ),
        ("Branch RAM", Some(Order::Memory), pal.memory),
    ]
    .into_iter()
    .enumerate()
    {
        let mut r = cells[i];
        if i == 0 && r.width() >= 310. {
            right(
                p,
                r.right() - 6.,
                r.center().y,
                "Activity",
                sans(13.),
                pal.muted,
            );
            r.set_right(r.right() - 88.);
        }
        if let Some(sort) = next {
            let res = click(ui, r, ("order", name));
            if res.hovered() {
                fill(p, r, pal.raised);
            }
            if res
                .on_hover_text(if global && i==4 {
                    "Sort runs and siblings by CPU cores, including linked processes on other hosts."
                } else if i == 0 {
                    "Sort siblings by name"
                } else {
                    "Sort siblings by the sum for this process and all its children"
                })
                .clicked()
            {
                *order = sort;
            }
            if *order == sort {
                if i == 0 {
                    Glyph::Up.paint(p, pos2(r.left() + 76., r.center().y), 11., color);
                } else {
                    let text = p.layout_no_wrap(name.into(), sans(13.), color);
                    Glyph::Down.paint(
                        p,
                        pos2(r.right() - text.size().x - 9., r.center().y),
                        11.,
                        color,
                    );
                }
            }
        }
        if i == 0 {
            left(p, r.left() + 12., r.center().y, name, sans(13.), color);
        } else {
            right(p, r.right(), r.center().y, name, sans(13.), color);
        }
    }
}

pub(super) fn section(
    ui: &Ui,
    r: Rect,
    machine: &Machine,
    frozen: bool,
    filter: &Filter,
    forest: Option<&Forest>,
    n: usize,
) {
    let pal = palette(ui.ctx());
    let p = ui.painter();
    fill(p, r, pal.raised);
    let y = r.center().y;
    let x = r.left();
    Glyph::Computer.paint(p, pos2(x + 18., y), 16., pal.secondary);
    let count = forest.map_or(0, |f| f.nodes.len());
    let mut text = if forest.is_none() {
        if machine.state.0 == "Live" {
            "Waiting for tree…".into()
        } else {
            machine.state.0.clone()
        }
    } else if n == 0 && filter.focus.is_some() {
        "Focused process no longer present".into()
    } else if n == 0 && count > 0 {
        "No matches".into()
    } else if n == count {
        if n == 1 {
            "1 process".to_owned()
        } else {
            format!("{n} processes")
        }
    } else {
        format!("{n} of {} shown", count)
    };
    if forest.is_some_and(|f| f.partial) {
        text.push_str("  ·  partial sample");
    }
    let stats = right(p, r.right() - 12., y, text, mono(12.), pal.muted);
    let label = if frozen {
        "Frozen"
    } else if forest.is_some() {
        &machine.state.0
    } else {
        ""
    };
    let badge = right(
        p,
        stats.left() - 20.,
        y,
        label,
        sans(12.5),
        if frozen {
            pal.warning
        } else {
            machine.state.1.color(&pal)
        },
    );
    fit(
        p,
        rect(x + 34., y - 11., badge.left() - x - 50., 22.),
        &machine.title,
        sans(14.5),
        pal.bright,
        false,
    );
}

pub(super) enum Action {
    Fold(Key),
    Focus(Key),
}

pub(super) fn draw_row(
    ui: &Ui,
    r: Rect,
    m: &Machine,
    f: &Forest,
    row: &Visible,
    display: Display,
) -> Option<Action> {
    let pal = palette(ui.ctx());
    let Display {
        weight,
        paths,
        global,
        hop,
    } = display;
    let node = &f.nodes[row.index];
    let t = &node.task;
    let totals = node.totals;
    let branch = !node.children.is_empty() && (!paths || row.locked);
    let res = click(ui, r, ("process", &m.id, t.key()));
    let p = ui.painter();
    if res.hovered() || row.matched {
        fill(
            p,
            r,
            blend(
                pal.panel,
                if row.matched { pal.network } else { pal.memory },
                0.10,
            ),
        );
    }
    if row.matched {
        fill(
            p,
            rect(r.left(), r.top() + 4., 2., r.height() - 8.),
            pal.network,
        );
    }
    hline(p, r.left(), r.bottom() - 1., r.width(), pal.line);
    let small = weight.is_some();
    let [mut name, pid, cpu, ram, branch_cpu, branch_ram, mut host] = columns(r, global);
    let y = r.center().y;
    if small {
        name = r.with_max_x(r.right() - 59.);
        if global {
            host = name.with_min_x(name.right() - (r.width() * 0.27).clamp(89., 130.));
            name.set_right(host.left());
        }
    }
    if global {
        let color = if !m.contributes || hop == Some(Hop::SameRun) {
            pal.warning
        } else if hop.is_some() {
            pal.network
        } else {
            pal.secondary
        };
        let start = host.left()
            + if small || host.width() < 154. {
                16.
            } else {
                9.
            };
        if let Some(edge) = hop {
            if small || host.width() < 154. {
                Glyph::ArrowRight.paint(p, pos2(start - 9., y), 10., color);
            } else {
                let badge = match edge {
                    Hop::Reported => "Linked",
                    Hop::SameRun => "Inferred",
                };
                let w = badge.len() as f32 * 6.8 + 11.;
                let bounds = rect(host.right() - w, y - 9., w, 18.);
                field(
                    p,
                    bounds,
                    blend(pal.panel, color, 0.35),
                    blend(pal.panel, color, 0.09),
                );
                center(p, bounds.center().x, y, badge, mono(11.), color);
                host.set_right(bounds.left() - 4.);
            }
        }
        fit(
            p,
            host.with_min_x(start),
            &m.title,
            sans(if small { 11.5 } else { 13. }),
            color,
            false,
        );
    }
    let separate = !small && name.width() >= 310.;
    if separate {
        if let Some(a) = node.activity {
            activity::tag(p, name.right() - 6., y, Work::One(a));
        }
        name.set_right(name.right() - 88.);
    }
    let pitch = if small && global {
        7.
    } else if small || (global && name.width() < 255.) {
        12.
    } else if global {
        17.
    } else {
        20.
    };
    let depth = row.depth.min(
        ((name.width()
            - if small && global {
                92.
            } else if small || global {
                97.
            } else {
                130.
            })
            / pitch)
            .clamp(2., 29.) as usize,
    );
    let base = name.left() + if small && global { 11. } else { 18. };
    for d in 1..=depth {
        let x = base + (d - 1) as f32 * pitch;
        let sibling = row.rails & (1 << d) != 0;
        let line = if d == depth && hop == Some(Hop::SameRun) {
            pal.warning
        } else if d == depth && hop.is_some() {
            pal.network
        } else {
            blend(pal.edge, pal.secondary, 0.36)
        };
        if sibling || d == depth {
            vline(
                p,
                x,
                r.top(),
                if sibling {
                    r.height()
                } else {
                    r.height() * 0.5
                },
                line,
            );
        }
        if d == depth {
            hline(p, x, y, (pitch - 7.).max(3.), line);
        }
    }
    let x = base + depth as f32 * pitch;
    let over_toggle = branch && res.hover_pos().is_some_and(|pos| (pos.x - x).abs() < 12.);
    let tint = if row.matched {
        pal.network
    } else if row.locked {
        pal.dim
    } else if over_toggle {
        pal.bright
    } else {
        pal.secondary
    };
    if branch && row.locked {
        Glyph::Down.paint(p, pos2(x, y), 11., tint);
    } else if branch {
        field(p, rect(x - 7., y - 7., 14., 14.), tint, pal.inset);
        hline(p, x - 3.5, y, 7., tint);
        if !row.expanded {
            vline(p, x, y - 3.5, 7., tint);
        }
        if row.expanded && depth == row.depth {
            vline(
                p,
                x,
                y + 7.,
                r.bottom() - y - 7.,
                blend(pal.edge, pal.secondary, 0.36),
            );
        }
    } else {
        fill(
            p,
            rect(x - 2.5, y - 2.5, 5., 5.),
            if row.matched { pal.network } else { pal.dim },
        );
    }
    let mut space = name.right() - if small && global { 2. } else { 6. };
    if !separate
        && (!small || !global || r.width() > 380.)
        && let Some(a) = node.activity
        && space - x > (t.name.chars().count() as f32 * 7. + a.label().len() as f32 * 7. + 39.)
    {
        space = activity::tag(p, space, y, Work::One(a));
    }
    if !small && branch && space - x > 118. {
        let count = format!("+{}", totals.count - 1);
        let w = 12. + count.len() as f32 * 7.;
        let chip = rect(space - w, y - 9., w, 18.);
        fill(p, chip, blend(pal.panel, pal.secondary, 0.10));
        center(p, chip.center().x, y, count, mono(11.5), pal.secondary);
        space = chip.left() - 6.;
    }
    let label = if row.depth > depth && !small {
        format!("… {}", t.name)
    } else {
        t.name.clone()
    };
    fit(
        p,
        rect(x + 13., y - 11., space - x - 13., 22.),
        &label,
        sans(if small && global {
            12.
        } else if small {
            13.
        } else {
            14.
        }),
        if row.matched {
            pal.network
        } else if branch {
            pal.bright
        } else {
            pal.text
        },
        false,
    );
    if let Some(factor) = weight {
        let mut text = fmt::percent((totals.cpu_count > 0).then_some(totals.cpu * factor));
        if totals.cpu_count > 0 && (totals.cpu_count < totals.count || f.partial) {
            text.insert(0, '~');
        }
        right(p, r.right() - 6., y, text, mono(12.), pal.accent);
    } else {
        let font = mono(if r.width() < 785. { 12. } else { 13. });
        fit(p, pid, &t.pid.to_string(), font.clone(), pal.muted, true);
        fit(
            p,
            cpu,
            &fmt::percent(t.cpu_pct),
            font.clone(),
            pal.text,
            true,
        );
        fit(
            p,
            ram,
            &t.memory_bytes.map_or_else(|| fmt::DASH.into(), fmt::sized),
            font.clone(),
            pal.text,
            true,
        );
        let cpu_text = if global {
            format!("{:.2}", totals.cpu)
        } else {
            fmt::percent(Some(totals.cpu))
        };
        let ram_text = fmt::sized(totals.memory);
        for (cell, text, known, color, pct) in [
            (
                branch_cpu,
                cpu_text,
                totals.cpu_count,
                pal.accent,
                (!global).then_some(totals.cpu),
            ),
            (
                branch_ram,
                ram_text,
                totals.memory_count,
                pal.memory,
                m.memory
                    .filter(|&n| !global && n > 0)
                    .map(|n| 100. * totals.memory as f32 / n as f32),
            ),
        ] {
            let text = if known == 0 {
                fmt::DASH.into()
            } else if known < totals.count || f.partial {
                format!("~{text}")
            } else {
                text
            };
            let has_bar = known > 0 && pct.is_some();
            let dy = if has_bar { -3. } else { 0. };
            fit(
                p,
                cell.translate(vec2(0., dy)),
                &text,
                font.clone(),
                if known == 0 { pal.muted } else { color },
                true,
            );
            if has_bar {
                let w = (cell.width() - 11.).min(88.);
                segmented(
                    p,
                    rect(cell.right() - w, y + 8., w, 3.),
                    pct.unwrap_or_default(),
                    color,
                    5.,
                );
            }
        }
    }
    let fold = branch
        && res
            .interact_pointer_pos()
            .is_some_and(|pos| (pos.x - x).abs() < 12.);
    if res.clicked() {
        if fold && !row.locked {
            return Some(Action::Fold(t.key()));
        }
        return Some(Action::Focus(t.key()));
    }
    if res.hovered() {
        let parent = node
            .parent
            .map(|i| {
                let p = &f.nodes[i].task;
                match hop {
                    Some(Hop::Reported) => {
                        format!("{} ({}) via a reported SSH link", p.name, p.pid)
                    }
                    Some(Hop::SameRun) => format!(
                        "{} ({}) inferred from this run's only SSH pair",
                        p.name, p.pid
                    ),
                    None => format!("{} ({})", p.name, t.ppid),
                }
            })
            .unwrap_or_else(|| {
                if t.ppid == 0 {
                    "none".into()
                } else {
                    format!("{} outside this sample", t.ppid)
                }
            });
        let hint = if over_toggle && row.locked {
            "Paths to matches stay open"
        } else if over_toggle && row.expanded {
            "Collapse branch"
        } else if over_toggle {
            "Expand branch"
        } else if small {
            "Click to inspect this branch and host measurements"
        } else {
            "Click to focus this process and its branch"
        };
        let activity = match node.activity {
            Some(a) if t.command_hint.is_some() => {
                format!("\n{}  ·  Reported command hint", a.label())
            }
            Some(a) => format!("\n{}  ·  Based on executable name", a.label()),
            _ => String::new(),
        };
        let branch = match totals.work {
            Work::One(a) if node.activity != Some(a) => {
                format!("\nBranch includes {}", a.label().to_lowercase())
            }
            Work::Mixed => "\nBranch includes multiple activities".to_owned(),
            _ => String::new(),
        };
        let host = if global {
            format!("{}  ·  {}\n", m.title, m.state.0)
        } else {
            String::new()
        };
        res.on_hover_text(format!(
            "{host}{} ({})  ·  Parent {}{activity}{branch}\n{} descendants  ·  Depth {}\n{hint}",
            t.name,
            t.pid,
            parent,
            totals.count - 1,
            row.depth
        ));
    }
    None
}
