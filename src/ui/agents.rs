//! The board shows declarations from local agents, never inferred ownership.
use super::{reader::Reader, style::*};
use crate::archive::{cli::jobs, local_stamp as stamp};
use eframe::egui::*;
use serde_json::Value;
use std::{fmt::Write, time::Duration};

#[derive(Default)]
pub(super) struct Board {
    reader: Reader<Vec<Value>>,
}

// A heartbeat should never reorder the list under the cursor.
fn sorted(mut rows: Vec<Value>) -> Vec<Value> {
    rows.sort_by_key(|r| {
        (
            matches!(r["state"].as_str(), Some("finished" | "unconfirmed")),
            std::cmp::Reverse(r["created_ms"].as_i64()),
            r["id"].as_str().unwrap_or_default().to_owned(),
        )
    });
    rows
}

impl Board {
    #[cfg(test)]
    pub(super) fn empty_fixture() -> Self {
        Self {
            reader: Reader::fixture(vec![]),
        }
    }

    fn update(&mut self, ctx: &Context, private: bool) {
        self.reader.poll(ctx, Duration::from_secs(5), move || {
            jobs::read_board(private).map(sorted)
        });
    }

    pub(super) fn snapshot_ready(&mut self, ctx: &Context, private: bool) -> bool {
        if !self.reader.ready() {
            self.update(ctx, private);
        }
        self.reader.ready()
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        y: f32,
        private: bool,
        guide: &super::byte::Byte,
    ) {
        let pal = palette(ui.ctx());
        self.reader.refresh_button(ui, r, y);
        self.update(ui.ctx(), private);
        let p = ui.painter();
        let Some(rows) = self.reader.contents(ui, r, "Reading agent board…") else {
            return;
        };
        let n = rows
            .iter()
            .filter(|j| matches!(j["state"].as_str(), Some("reserved" | "started")))
            .count();
        right(
            p,
            r.right() - 172.,
            y,
            format!("{n} active  ·  {} recent", rows.len() - n),
            mono(13.),
            pal.network,
        );
        let x = r.left();
        let top = r.top();
        let note = rect(x, top + 8., r.width(), 70.);
        field(p, note, pal.line, pal.inset);
        guide.avatar(p, rect(x + 13., top + 19., 48., 48.));
        left(
            p,
            x + 76.,
            top + 31.,
            "Agents report their own jobs. Holds end 2 minutes after a missed check-in.",
            sans(14.5),
            pal.bright,
        );
        left(
            p,
            x + 76.,
            top + 55.,
            "Unconfirmed processes may still be running. Recent entries stay visible for 24 hours.",
            sans(13.),
            pal.muted,
        );
        if rows.is_empty() {
            center(
                p,
                r.center().x,
                r.center().y,
                "NO RECENT JOBS",
                pal.display(27.),
                pal.text,
            );
            center(
                p,
                r.center().x,
                r.center().y + 31.,
                "Agents can register a process with winres swarm start or claim capacity with winres swarm reserve.",
                sans(14.),
                pal.muted,
            );
            return;
        }

        let cols = [
            x + 12.,
            x + 0.219 * r.width(),
            x + 0.423 * r.width(),
            r.right() - 172.,
            r.right() - 7.,
        ];
        fill(p, rect(x, top + 90., r.width(), 29.), pal.raised);
        for (x, name) in cols.iter().zip([
            "Status / host",
            "Agent / session",
            "Task / reason",
            "Local time",
        ]) {
            left(p, *x, top + 104., name, sans(13.), pal.text);
        }
        let body = r.with_min_y(top + 119.);
        let mut list = ui.new_child(
            UiBuilder::new()
                .id_salt("board-jobs")
                .max_rect(body)
                .layout(Layout::top_down(Align::Min)),
        );
        list.set_clip_rect(body);
        list.spacing_mut().item_spacing.y = 0.;
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(&mut list, 87., rows.len(), |ui, range| {
                let origin = ui.cursor().min.y;
                for (row, i) in range.enumerate() {
                    let area = rect(x, origin + row as f32 * 87., r.width() - 7., 87.);
                    draw_job(ui, area, cols, &rows[i]);
                }
            });
    }
}

fn draw_job(ui: &Ui, area: Rect, cols: [f32; 5], j: &Value) {
    let pal = palette(ui.ctx());
    let p = ui.painter();
    let top = area.top();
    let status = j["state"].as_str().unwrap_or_default();
    let color = match status {
        "reserved" => pal.secondary,
        "started" => pal.accent,
        "unconfirmed" => pal.warning,
        _ => pal.muted,
    };
    let hover = ui.interact(
        area,
        ui.scope_id().with(("job", top.to_bits())),
        Sense::hover(),
    );
    if hover.hovered() {
        fill(p, area, blend(pal.panel, color, 0.07));
    }
    fill(
        p,
        rect(area.left(), top + 5., 3., area.height() - 10.),
        color,
    );
    hline(p, area.left(), area.bottom() - 1., area.width(), pal.line);
    let job = &j["job"];
    let name = j["host"]
        .as_str()
        .map_or_else(|| format!("Host #{}", j["host_id_at_claim"]), str::to_owned);
    let pid = j["pid"]
        .as_u64()
        .map(|n| format!("  PID {n}"))
        .unwrap_or_default();
    let process = format!("{}{pid}", j["process"].as_str().unwrap_or("—"));
    let mut capacity = String::new();
    for (key, unit) in [
        ("cores", "CPU"),
        ("ram_gib", "GiB RAM"),
        ("disk_gib", "GiB disk"),
    ] {
        if let Some(amount) = j[key].as_f64().filter(|&n| n > 0.) {
            if !capacity.is_empty() {
                capacity.push_str(" · ");
            }
            let _ = write!(capacity, "{amount} {unit}");
        }
    }
    if capacity.is_empty() {
        capacity.push_str("Log only");
    }

    let mut full = String::new();
    let mut cell = |i: usize, line: usize, text: &str, ink, style: FontId| {
        fit(
            p,
            rect(
                cols[i],
                top + 8. + line as f32 * 24.,
                cols[i + 1] - cols[i] - 12.,
                22.,
            ),
            text,
            style,
            ink,
            false,
        );
        full.push_str(text);
        full.push('\n');
    };
    cell(0, 0, &status.to_uppercase(), color, mono(13.));
    cell(0, 1, &name, pal.bright, sans(14.));
    cell(0, 2, &process, pal.text, sans(13.));
    cell(
        1,
        0,
        job["agent"].as_str().unwrap_or("Private"),
        pal.bright,
        sans(14.),
    );
    cell(
        1,
        1,
        job["session"].as_str().unwrap_or("—"),
        pal.muted,
        mono(12.),
    );
    if let Some(minutes) = job["duration_minutes"].as_u64() {
        let text = format!(
            "Planned {}",
            crate::archive::cli::findings::duration(minutes as usize)
        );
        cell(1, 2, &text, pal.text, sans(13.));
    }
    cell(
        2,
        0,
        job["task"].as_str().unwrap_or("Private"),
        pal.bright,
        sans(14.),
    );
    cell(
        2,
        1,
        job["why"].as_str().unwrap_or("—"),
        pal.text,
        sans(13.),
    );
    cell(2, 2, &capacity, pal.muted, mono(12.));
    let events = [
        if j["started_ms"].is_number() {
            ("Started", "started_ms")
        } else {
            ("Claimed", "created_ms")
        },
        ("Update", "updated_ms"),
        if status == "finished" {
            ("Ended", "finished_ms")
        } else if status == "unconfirmed" {
            ("Expired", "expires_ms")
        } else {
            ("Expires", "expires_ms")
        },
    ];
    for (line, (label, key)) in events.into_iter().enumerate() {
        let t = stamp(j[key].as_i64().unwrap_or_default(), true);
        cell(3, line, &format!("{label:7} {t}"), pal.text, mono(12.));
    }
    hover.on_hover_text(full.trim_end());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{
        Dialog, Pane,
        tests::{fixture, key, labels, render},
    };
    use serde_json::json;
    use std::sync::mpsc;

    #[test]
    fn snapshot_waits_for_the_initial_board_read_even_when_empty() {
        let (ctx, mut app) = fixture();
        let (tx, rx) = mpsc::channel();
        app.dialog = Some(Dialog::Agents);
        app.agents = Some(Board {
            reader: Reader::pending(rx),
        });
        crate::ui::tests::check_delayed_snapshot(&ctx, &mut app, || tx.send(Ok(vec![])).unwrap());
    }

    #[test]
    fn declarations_keep_ownership_context_until_close_and_never_mirror() {
        for size in [vec2(960., 630.), vec2(1760., 930.)] {
            let (ctx, mut app) = fixture();
            app.table.pane = Pane::Swarm;
            app.dialog = Some(Dialog::Agents);
            let entry = json!({
                "state":"started","host":"Lab",
                "job":{"agent":"runner","session":"session-q","task":"Build","why":"Test the changes"},
                "process":"cargo","pid":123,"created_ms":1800000000000_i64,"started_ms":1800000001000_i64,
                "updated_ms":1800000002000_i64,"expires_ms":1800000122000_i64,
                "cores":0, "ram_gib":0,"disk_gib":0
            });
            let (tx, rx) = mpsc::channel();
            let mut older = entry.clone();
            older["state"] = json!("unconfirmed");
            older["job"]["agent"] = json!("earlier");
            older["cores"] = json!(1.5);
            older["ram_gib"] = json!(2.0);
            tx.send(Ok(sorted(vec![older, entry]))).unwrap();
            app.agents = Some(Board {
                reader: Reader::pending(rx),
            });
            render(&ctx, &mut app, size, vec![]);
            let out = render(&ctx, &mut app, size, vec![]);
            assert!(!app.can_mirror());
            let row = |name: &str| {
                labels(&out)
                    .find(|(s, _)| *s == name)
                    .unwrap_or_else(|| panic!("missing {name}"))
                    .1
            };
            assert!(row("runner").top() < row("earlier").top());
            assert!(row("STARTED").bottom() < row("Lab").top());
            assert!(row("session-q").right() < row("Test the changes").left());
            assert!(row("cargo  PID 123").bottom() < row("UNCONFIRMED").top());
            assert!(row("Build").bottom() < row("Test the changes").top());
            assert!(row("Log only").bottom() < size.y);
            assert!(row("1.5 CPU · 2 GiB RAM").bottom() < size.y);
            render(&ctx, &mut app, size, vec![key(Key::Escape)]);
            assert!(app.agents.is_none() && app.dialog.is_none());
        }
    }
}
