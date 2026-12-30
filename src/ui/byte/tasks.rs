//! Answers use current task assignments. Never infer a past task from an
//! archived process name, or send an ambiguous host to the global ranking.
use super::*;
use crate::process::tree::Totals;
use crate::ui::tree::brief::{self, Snapshot};
use std::sync::Arc;

// Rollups are rebuilt only on a new observation or a change of ranking.
#[derive(Default)]
struct Group {
    total: Totals,
    partial: bool,
}

fn rollup<'a>(
    data: &'a Snapshot,
    jobs: impl Iterator<Item = &'a brief::Job>,
    ram: bool,
) -> Vec<((String, usize), Group)> {
    let mut groups = std::collections::BTreeMap::<(&str, usize), Group>::new();
    for job in jobs {
        if data.swarm {
            for (&i, &cost) in &job.hosts {
                let h = &data.hosts[i];
                let g = groups.entry((&h.name, i)).or_default();
                g.partial |= h.partial;
                g.total.add(cost);
            }
        } else {
            let g = groups.entry((&job.agent, 0)).or_default();
            g.partial |= job.partial;
            g.total.add(job.total);
        }
    }
    let mut rows = groups
        .into_iter()
        .map(|((name, i), g)| ((name.to_owned(), i), g))
        .collect::<Vec<_>>();
    rows.sort_by(|a, b| brief::compare(b.1.total, a.1.total, ram));
    rows
}

#[derive(Default)]
pub(super) struct Tasks {
    pub context: bool,
    pub report: bool,
    query: String,
    rows: Vec<((String, usize), Group)>,
    data: Option<Arc<Snapshot>>,
}

impl Tasks {
    pub(super) fn forget_readings(&mut self) {
        self.query.clear();
        self.rows.clear();
        self.data = None;
    }
}

fn words(input: &str) -> impl Iterator<Item = &str> {
    input
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
}

fn answer(query: &str, data: &Snapshot) -> String {
    let lower = query.to_lowercase();
    let mut text = lower.trim().trim_end_matches(['?', '.', '!']);
    let has = |options: &[&str]| words(text).any(|s| options.contains(&s));
    let ram = has(&["ram", "memory"]);
    if has(&[
        "last",
        "yesterday",
        "ago",
        "history",
        "historical",
        "earlier",
        "past",
        "today",
    ]) || super::voice::names_moment(text)
        || swarm::history_span(&words(text).collect::<Vec<_>>()) != Ok(None)
    {
        return "I can measure tasks now. Saved history has machine readings, but no task ownership.".into();
    }
    let by_host = text.contains("by host")
        || text.contains("by agent")
        || text.contains("busiest host")
        || text.contains("busiest machine");
    let mut host = None;
    if !data.swarm && words(text).any(|s| s == "swarm") {
        return "Switch to Swarm to compare tasks across machines.".into();
    }
    if let Some((before, after)) = text.rsplit_once(" on ") {
        let wanted = after.trim().trim_matches('"');
        text = before;
        if !matches!(
            wanted,
            "swarm" | "the swarm" | "all hosts" | "all machines" | "my swarm" | "personal swarm"
        ) {
            let mut matches = data
                .hosts
                .iter()
                .enumerate()
                .filter(|(_, h)| h.eligible && h.name.to_lowercase() == wanted);
            let Some((i, h)) = matches.next() else {
                return "I can't match that machine. Use its name as shown in the Swarm, or ask for “Task CPU”.".into();
            };
            if matches.next().is_some() {
                return "Several machines share that name. Pick one in the task report.".into();
            }
            if !h.measured {
                return format!("{} has no live task readings.", h.name);
            }
            host = Some(i);
        }
    }
    let (live, expected) = data.coverage();
    if live == 0 {
        return "Waiting for live task readings. A missing host is excluded from the totals."
            .into();
    }
    // All remaining words must match a single assignment, agent or session.
    const FILLER: &str = "which what s where who show list tell me about my does are is the a all how many much \
        do has have for by of and across in on now using use uses eating taking consuming consumes running run \
        cost costs most top biggest largest busiest active current live task tasks job jobs workload workloads \
        swarm personal machine machines host hosts ram memory cpu cores resources summary report usage right \
        agent agents total together combined doing spending taking up";
    let terms: Vec<_> = words(text)
        .filter(|s| !FILLER.split_ascii_whitespace().any(|w| w == *s))
        .collect();
    let matches = |job: &&brief::Job| {
        if job.support || job.cost(host).is_none() {
            return false;
        }
        if terms.is_empty() {
            return true;
        }
        let label = format!("{} {} {}", job.name, job.agent, job.session).to_lowercase();
        terms.iter().all(|&s| words(&label).any(|w| s == w))
    };
    let mut jobs: Vec<_> = data.jobs.iter().filter(matches).collect();
    let incomplete = if host.is_none() && live < expected {
        format!(" {live}/{expected} hosts measured.")
    } else if host.is_none() && data.partial {
        " Partial readings.".into()
    } else {
        String::new()
    };
    if jobs.is_empty() {
        let scope = data.scope(host);
        return format!(
            "No matching tasks measured on {scope}. Usage also includes ordinary apps and helpers.{incomplete}"
        );
    }
    if by_host && host.is_none() {
        let ranking = rollup(data, jobs.iter().copied(), ram);
        let Some(((name, i), group)) = ranking.first().filter(|(_, g)| brief::known(g.total, ram))
        else {
            return "No measurements for that resource.".into();
        };
        let metric = if ram { "RAM" } else { "CPU" };
        let cost = |j: &brief::Job| {
            if data.swarm {
                j.cost(Some(*i))
            } else {
                (j.agent == *name).then_some(j.total)
            }
        };
        let (leader, _) = jobs
            .iter()
            .filter_map(|j| cost(j).map(|t| (j, t)))
            .max_by(|a, b| brief::compare(a.1, b.1, ram))
            .unwrap();
        return format!(
            "{name} leads in task {metric} · {}. Its largest task is {}.{incomplete}",
            brief::amounts(group.total, group.partial),
            leader.name
        );
    }
    jobs.sort_by(|a, b| brief::compare(b.cost(host).unwrap(), a.cost(host).unwrap(), ram));
    let leader = jobs[0];
    if !brief::known(leader.cost(host).unwrap(), ram) && terms.is_empty() {
        return format!(
            "No {} readings for these tasks.{incomplete}",
            if ram { "RAM" } else { "CPU" }
        );
    }
    let mut total = Totals::default();
    let mut partial = false;
    for j in &jobs {
        total.add(j.cost(host).unwrap());
        partial |= data.partial_for(j, host);
    }
    if words(text).any(|w| w == "where") && host.is_none() {
        let hosts = jobs
            .iter()
            .flat_map(|j| j.hosts.keys().copied())
            .collect::<std::collections::BTreeSet<_>>();
        let names = hosts
            .iter()
            .map(|&i| data.hosts[i].name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let subject = if jobs.len() == 1 {
            format!("{} ({}) runs", leader.name, leader.agent)
        } else {
            format!("{} matching tasks run", jobs.len())
        };
        return format!(
            "{subject} on {names}. {}.{incomplete}",
            brief::amounts(total, partial)
        );
    }
    if jobs.len() > 1
        && (!terms.is_empty()
            || words(text).any(|w| matches!(w, "total" | "combined" | "together" | "many")))
    {
        return format!(
            "{} matching tasks use {}. {} leads in {} at {}.{incomplete}",
            jobs.len(),
            brief::amounts(total, partial),
            leader.name,
            if ram { "RAM" } else { "CPU" },
            brief::amounts(leader.cost(host).unwrap(), data.partial_for(leader, host))
        );
    }
    let mut reply = if jobs.len() > 1 {
        let metric = if ram { "RAM" } else { "CPU" };
        format!("Highest {metric} among {} tasks · ", jobs.len())
    } else {
        String::new()
    };
    reply.push_str(&data.describe(leader, host, ram));
    reply.push_str(&incomplete);
    reply
}

impl Byte {
    pub(in crate::ui) fn wants_tasks(&self) -> bool {
        self.talk == Conversation::Tasks
    }

    pub(in crate::ui) fn task_context(&mut self, open: bool) {
        if self.tasks.context == open {
            return;
        }
        self.tasks.context = open;
        if open && self.talk == Conversation::Auto {
            self.ask_task("Task CPU".into());
        } else if !open {
            self.clear_tasks();
        }
    }

    pub(in crate::ui) fn clear_tasks(&mut self) {
        self.tasks = Tasks::default();
        if self.wants_tasks() {
            self.speak(Conversation::Auto);
        }
    }

    pub(in crate::ui) fn supply_tasks(&mut self, data: Arc<Snapshot>) {
        if self
            .tasks
            .data
            .as_ref()
            .is_none_or(|old| !Arc::ptr_eq(old, &data))
        {
            self.tasks.data = Some(data);
            self.rank_tasks();
            self.speak(Conversation::Tasks);
        }
    }

    pub(super) fn task_answer(&self) -> Speech {
        let text = self.tasks.data.as_deref().map_or_else(
            || "Checking current task costs…".into(),
            |s| answer(&self.tasks.query, s),
        );
        Speech {
            text,
            pose: 1,
            focus: None,
        }
    }

    pub(super) fn task_request(&self) -> bool {
        let q = self.draft.trim().to_lowercase();
        let explicit = words(&q).any(|s| matches!(s, "tasks" | "task" | "workload" | "workloads"));
        if explicit {
            return true;
        }
        if !(self.tasks.context || self.wants_tasks())
            || q.starts_with("who started ")
            || q.starts_with("who launched ")
            || q.starts_with("where to run ")
            || q.starts_with("where should ")
            || q.starts_with("where can ")
        {
            return false;
        }
        q.starts_with("where ")
            || q == "by host"
            || q == "by agent"
            || q.contains("using the most")
            || q.contains("using my")
            || q.contains("using resources")
            || q.contains("using what")
            || (self.tasks.data.as_ref().is_some_and(|s| {
                s.jobs.iter().any(|j| {
                    !j.support
                        && [j.name.as_str(), j.agent.as_str(), j.session.as_str()]
                            .iter()
                            .any(|t| !t.is_empty() && q.contains(&t.to_lowercase()))
                })
            }) && !q.contains("process"))
            || q.contains("busiest host")
            || q.contains("busiest machine")
            || q == "ram"
            || q == "cpu"
    }
    fn rank_tasks(&mut self) {
        if let Some(data) = self.tasks.data.as_deref() {
            let ram =
                words(&self.tasks.query.to_lowercase()).any(|s| matches!(s, "ram" | "memory"));
            self.tasks.rows = rollup(data, data.jobs.iter().filter(|job| !job.support), ram);
        }
    }
    pub(super) fn ask_task(&mut self, q: String) {
        self.tasks.query = q;
        self.rank_tasks();
        self.speak(Conversation::Tasks);
    }

    pub(super) fn task_prompts(&mut self, ui: &Ui, p: &Painter, r: Rect) {
        let w = (r.width() + 5.) / 3.;
        let last = if self.swarm.is_some() {
            "By host"
        } else {
            "By agent"
        };
        for (i, label) in ["Task CPU", "Task RAM", last].into_iter().enumerate() {
            let cell = rect(r.left() + i as f32 * w, r.top(), w - 5., r.height());
            if prompt(
                ui,
                p,
                cell,
                label,
                self.wants_tasks() && self.tasks.query == label,
            ) {
                self.ask_task(label.into());
                ui.ctx().request_repaint();
            }
        }
    }
}

impl Byte {
    pub(in crate::ui) fn open_report(&mut self) -> bool {
        std::mem::take(&mut self.tasks.report)
    }

    pub(super) fn task_details(&mut self, ui: &mut Ui, p: &Painter, r: Rect, tight: bool) {
        let pal = palette(ui.ctx());
        let footer = r.with_min_y(r.bottom() - 30.);
        let report = footer.with_min_x(footer.right() - 111.);
        self.tasks.report = crate::ui::swarm::pill(
            ui,
            report,
            "Task report",
            Glyph::Time,
            pal.secondary,
            "Compare all tasks or select a machine",
        );
        let Some(data) = self.tasks.data.as_ref() else {
            return;
        };
        let (n, expected) = data.coverage();
        let coverage = if data.swarm {
            format!("{n}/{expected} hosts")
        } else {
            "This PC".to_owned()
        };
        left(
            p,
            r.left(),
            footer.center().y,
            coverage,
            mono(12.),
            if n < expected { pal.warning } else { pal.muted },
        );
        let header = r.with_max_y(r.top() + 32.);
        left(
            p,
            header.left(),
            header.center().y,
            if data.swarm {
                "TASKS BY HOST"
            } else {
                "TASKS BY AGENT"
            },
            pal.display(19.),
            pal.bright,
        );
        right(
            p,
            header.right(),
            header.center().y,
            "CPU / RAM",
            mono(11.),
            pal.muted,
        );
        let rows = &self.tasks.rows;
        let ram = words(&self.tasks.query.to_lowercase()).any(|w| matches!(w, "ram" | "memory"));
        let body = r.with_min_y(header.bottom()).with_max_y(footer.top() - 6.);
        if rows.is_empty() {
            center(
                p,
                body.center().x,
                body.center().y,
                "No measured tasks",
                sans(13.),
                pal.muted,
            );
            return;
        }
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(body)
                .id_salt("byte-task-costs")
                .layout(Layout::top_down(Align::Min)),
        );
        child.set_clip_rect(body);
        child.spacing_mut().item_spacing.y = 0.;
        let mut picked = None;
        let metric = if ram { "RAM" } else { "CPU" };
        let h = if tight { 43. } else { 50. };
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(&mut child, h, rows.len(), |ui, range| {
                let top = ui.cursor().top();
                for i in range.clone() {
                    let ((title, host), group) = &rows[i];
                    let cost = group.total;
                    let row = rect(
                        body.left(),
                        top + (i - range.start) as f32 * h,
                        body.width() - 8.,
                        h,
                    );
                    let res = click(ui, row, ("task-total", title, host));
                    let p = ui.painter();
                    hline(p, row.left(), row.top(), row.width(), pal.line);
                    if res.hovered() {
                        fill(p, row, pal.raised);
                    }
                    let cell = row.with_min_x(row.right() - 104.);
                    fit(
                        p,
                        row.with_max_x(cell.left() - 4.),
                        title,
                        sans(13.),
                        pal.secondary,
                        false,
                    );
                    let partial = group.partial;
                    fit(
                        p,
                        cell.translate(vec2(0., -8.)),
                        &format!("{} cores", brief::value(cost, partial, true)),
                        mono(12.),
                        pal.accent,
                        true,
                    );
                    fit(
                        p,
                        cell.translate(vec2(0., 9.)),
                        &brief::value(cost, partial, false),
                        mono(12.),
                        pal.memory,
                        true,
                    );
                    if res
                        .on_hover_text(format!("{title} · Show the largest task by {metric}"))
                        .clicked()
                    {
                        picked = Some(if data.swarm {
                            format!("Task {metric} on {title}")
                        } else {
                            format!("Task {metric} for {title}")
                        });
                    }
                }
            });
        if let Some(q) = picked {
            self.ask_task(q);
            ui.ctx().request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_task_questions_rank_assignments_and_respect_scope() {
        let mut data = brief::fixture();
        for (query, expected) in [
            (
                "Which task is using the most CPU?",
                "Load files (Claude) uses 8.00 cores",
            ),
            (
                "Which task uses the most RAM?",
                "Compile (Codex) uses 1.00 cores and 9.00 GiB",
            ),
            ("Where is Load files running?", "This PC, GPU worker"),
            ("Task CPU on GPU worker", "6.00 cores and 3.00 GiB"),
            ("Task RAM on this pc", "Compile"),
            ("Claude tasks", "2 matching tasks use 9.00 cores · 5.00 GiB"),
            ("task cpu for run-7", "3 matching tasks use 10.00 cores"),
            ("By host", "GPU worker leads in task CPU · 7.00 cores"),
            ("Task CPU on Offline", "no live task readings"),
            ("Task CPU on Nested", "can't match"),
            ("Task RAM on missing", "can't match"),
            ("task RAM last hour", "no task ownership"),
            ("task CPU 2h", "no task ownership"),
            ("unrelated task", "No matching tasks"),
        ] {
            let result = answer(query, &data);
            assert!(result.contains(expected), "{query} got {result}");
            assert!(!result.contains("Background"));
        }
        assert!(answer("Task CPU", &data).contains("2/3 hosts measured"));
        data.hosts[2].name = "GPU worker".into();
        assert!(answer("task cpu on GPU worker", &data).contains("Several machines"));
        data.swarm = false;
        assert!(answer("task RAM in my Swarm", &data).contains("Switch to Swarm"));
        assert!(answer("By agent", &data).contains("Claude leads"));
    }

    #[test]
    fn byte_task_answers_release_private_details_when_switching_topics() {
        let ctx = Context::default();
        let mut byte = Byte::new(&ctx, true, 900);
        byte.draft = "Which task uses the most CPU?".into();
        byte.ask();
        assert!(byte.wants_tasks() && byte.draft.is_empty());
        byte.supply_tasks(Arc::new(brief::fixture()));
        assert!(byte.speech.text.contains("Load files"));
        for other in [
            "Who started Claude?",
            "Who launched Claude?",
            "Where to run 4 agents?",
            "Where should I run four agents?",
            "Where can I run Claude?",
        ] {
            byte.draft = other.into();
            assert!(!byte.task_request(), "{other}");
        }
        byte.draft = "RAM for Compile".into();
        byte.ask();
        assert!(byte.speech.text.contains("9.00 GiB"));
        byte.speak(Conversation::Auto);
        assert!(
            byte.tasks.data.is_none() && byte.tasks.query.is_empty() && byte.tasks.rows.is_empty()
        );
        assert!(!byte.speech.text.contains("Compile"));
    }
}
