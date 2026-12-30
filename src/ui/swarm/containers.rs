//! A detail panel belongs to one foreground machine. Drop its SSH client
//! and its contents together on close, pause, source change or revocation.
use super::*;
use crate::swarm::containers::{Client, Row};

#[derive(Default)]
pub(super) struct Panel {
    local: crate::containers::Monitor,
    local_active: bool,
    target: Option<Host>,
    client: Option<Client>,
    rows: Option<Result<Vec<Row>, &'static str>>,
    observed: Option<Instant>,
    notice: Option<(usize, &'static str)>,
}

impl Panel {
    // A late resource sample is a gap in the chart, not a lost SSH session.
    // Wait for a fresh reading to start. Once started, keep the same reader
    // through short delays. Both views still require fresh host data for rows.
    fn wants_remote(&self, peer: &Peer, now: Instant) -> bool {
        if peer.held || !peer.watch.host.containers {
            return false;
        }
        let same = self.target.as_ref() == Some(&peer.watch.host);
        match peer.status {
            Status::Live(..) => same || peer.data(now, false).is_some(),
            Status::Measuring | Status::Connecting | Status::Trouble(..) => false,
        }
    }

    pub(super) fn disconnected(&mut self, host: &Host) {
        if self.target.as_ref() == Some(host) {
            self.clear();
        }
    }

    pub(super) fn current(&self) -> Option<&[Row]> {
        if self
            .observed
            .is_some_and(|t| t.elapsed() <= Duration::from_secs(15))
        {
            self.rows.as_ref()?.as_deref().ok()
        } else {
            None
        }
    }
    pub(super) fn stop(&mut self) {
        if let Some(client) = self.client.take() {
            client.stop();
        }
        self.clear();
    }

    fn clear(&mut self) {
        self.client = None;
        self.target = None;
        self.rows = None;
        self.observed = None;
    }

    fn accept(&mut self, mut snapshot: Result<Vec<Row>, &'static str>, private: bool) {
        if let Ok(rows) = &mut snapshot {
            rows.sort_by(|a, b| a.name.cmp(&b.name));
            if private {
                for (i, r) in rows.iter_mut().enumerate() {
                    r.name = format!("Container {:02}", i + 1);
                }
            }
        }
        self.rows = Some(snapshot);
        self.observed = Some(Instant::now());
    }

    fn sync(
        &mut self,
        ctx: &Context,
        local: bool,
        remote: Option<&Host>,
        private: bool,
        wsl: bool,
    ) {
        let local_data = if local || self.local_active {
            self.local.poll(ctx, local, wsl, private)
        } else {
            None
        };
        if remote != self.target.as_ref()
            || local != self.local_active
            || (!local && remote.is_none() && self.rows.is_some())
        {
            self.local_active = local;
            self.clear();
        }
        if let Some(engines) = local_data.filter(|_| local) {
            let rows: Vec<Row> = engines
                .iter()
                .flat_map(|e| &e.rows)
                .map(|r| Row {
                    name: r.name.clone(),
                    cpu: r.cpu_pct,
                    memory: r.memory,
                })
                .collect();
            let state = if engines.is_empty() {
                Err("No running Docker engine")
            } else if rows.is_empty() && engines.iter().any(|e| e.status.is_some()) {
                Err("Docker unavailable or access denied")
            } else {
                Ok(rows)
            };
            self.accept(state, private);
        }
        if let Some(host) = remote {
            if self.target.is_none() {
                self.target = Some(host.clone());
                self.client = Client::start(host, ctx);
                if self.client.is_none() {
                    self.rows = Some(Err("Cannot start container reader"));
                }
            }
            if let Some(update) = self.client.as_mut().and_then(|c| c.poll(ctx)) {
                if update.is_err() {
                    self.client = None;
                }
                self.accept(update, private);
            }
        }
    }
}

impl View {
    pub(in crate::ui) fn sync_container_detail(
        &mut self,
        ctx: &Context,
        idx: Option<usize>,
        private: bool,
    ) {
        if self
            .container_detail
            .notice
            .is_some_and(|(slot, _)| Some(slot) != idx)
        {
            self.container_detail.notice = None;
        }
        let active = self.persist && !self.paused && self.active;
        let local = active && idx == Some(0) && self.local_containers;
        let remote = idx
            .and_then(|i| i.checked_sub(1))
            .and_then(|i| self.peers.get(i))
            .filter(|p| active && self.container_detail.wants_remote(p, Instant::now()))
            .map(|p| &p.watch.host);
        self.container_detail
            .sync(ctx, local, remote, private, self.wsl_running);
    }

    pub(super) fn toggle_containers(&mut self, idx: usize, on: bool) -> Result<(), &'static str> {
        if idx == 0 {
            if self.persist {
                crate::ui::Preferences::save_local_containers(on)?;
            }
            self.local_containers = on;
        } else {
            let mut proposed = self.hosts();
            proposed
                .get_mut(idx - 1)
                .ok_or("Reopen the host and retry.")?
                .containers = on;
            self.save(&proposed)?;
            self.peers[idx - 1].watch.host.containers = on;
        }
        self.container_detail.clear();
        Ok(())
    }

    pub(super) fn container_switch(&mut self, ui: &Ui, idx: usize, bounds: Rect, on: bool) {
        let pal = palette(ui.ctx());
        let hint = if idx == 0 {
            "Show local Docker CPU and RAM while this detail is open."
        } else {
            "Use a separate SSH session for Docker CPU and RAM while this detail is open. SSH may ask for approval."
        };
        let response = click(ui, bounds, "host-container-switch").on_hover_text(hint);
        let p = ui.painter();
        let hot = response.hovered() || response.has_focus();
        left(
            p,
            bounds.left(),
            bounds.center().y,
            "Containers",
            sans(13.),
            if hot { pal.bright } else { pal.text },
        );
        crate::ui::detail::switch(p, bounds.right(), bounds.center().y, on);
        if response.clicked() {
            self.container_detail.notice = self.toggle_containers(idx, !on).err().map(|e| (idx, e));
            ui.ctx().request_repaint();
        }
    }
    pub(super) fn container_error(&self, idx: usize) -> Option<&'static str> {
        self.container_detail
            .notice
            .filter(|(i, _)| *i == idx)
            .map(|(_, s)| s)
    }
}

impl Panel {
    pub(super) fn show(
        &self,
        ui: &mut Ui,
        area: Rect,
        idx: usize,
        paused: bool,
        ready: bool,
        wsl: bool,
    ) {
        let pal = palette(ui.ctx());
        let p = &ui.painter().clone();
        panel(p, area, pal.edge, pal.inset);
        let r = area.shrink2(vec2(15., 7.));
        let y = r.top() + 12.;
        Glyph::Container.paint(p, pos2(r.left() + 9., y), 18., pal.network);
        let heading = if wsl { "WSL DOCKER" } else { "CONTAINERS" };
        let title = left(p, r.left() + 25., y, heading, pal.display(20.), pal.bright);
        let cpu = r.right() - 86.;
        right(p, cpu, y, "CPU · core", sans(12.), pal.muted);
        let ram = r.right() - 5.; // leave room for the scrollbar
        right(p, ram, y, "RAM", sans(12.), pal.muted);
        hline(p, r.left(), y + 16., r.width(), pal.line);
        // Match the body of the adjacent Top Processes panel, even while
        // both panels are still showing their connection status.
        let body = r.with_min_y(y + 17.);
        ui.interact(title,ui.scope_id().with("detail-containers"),Sense::hover())
            .on_hover_text("Running containers by name. One busy virtual CPU is 100%. The host already includes this work.");
        let reading = match &self.rows {
            _ if paused => Err("Resume sampling to see containers."),
            _ if !ready => Err("Waiting for the host…"),
            None => Err("Reading containers…"),
            Some(Err(e)) => Err(*e),
            Some(Ok(_))
                if self
                    .observed
                    .is_some_and(|t| t.elapsed() > Duration::from_secs(15)) =>
            {
                Err("Waiting for fresh readings…")
            }
            Some(Ok(v)) if v.is_empty() => Err("No running containers"),
            Some(Ok(rows)) => Ok(rows),
        };
        let rows = match reading {
            Ok(v) => v,
            Err(msg) => {
                fit(p, body, msg, sans(12.5), pal.muted, false);
                return;
            }
        };
        let dy = (body.height() / 5.).max(20.);
        let mut list = ui.new_child(
            UiBuilder::new()
                .id_salt(("machine-containers", idx))
                .max_rect(body),
        );
        list.set_clip_rect(body);
        list.spacing_mut().item_spacing.y = 0.;
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(&mut list, dy, rows.len(), |ui, range| {
                let painter = ui.painter();
                for (pos, i) in range.enumerate() {
                    let row = &rows[i];
                    let top = ui.min_rect().top() + pos as f32 * dy;
                    let y = top + dy / 2.;
                    if i % 2 == 1 {
                        fill(
                            painter,
                            rect(body.left(), top, body.width(), dy),
                            blend(pal.inset, pal.raised, 0.5),
                        );
                    }
                    let name = rect(body.left(), top, cpu - body.left() - 71., dy);
                    fit(painter, name, &row.name, sans(13.), pal.text, false);
                    ui.interact(name, ui.scope_id().with(i), Sense::hover())
                        .on_hover_text(&row.name);
                    right(
                        painter,
                        cpu,
                        y,
                        fmt::percent(row.cpu),
                        mono(12.),
                        pal.accent,
                    );
                    let text = row.memory.map(fmt::sized).unwrap_or_else(|| "—".into());
                    right(painter, ram, y, text, mono(12.), pal.memory);
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_delay_retains_an_existing_reader_without_opening_a_new_one() {
        let mut peer = Peer::new(Host::new("build", "").unwrap());
        peer.watch.host.containers = true;
        let mut panel = Panel::default();
        let start = Instant::now();
        peer.status = Status::Live(start, Reading::default());
        let late = start + peer.stale_after + Duration::from_secs(1);
        assert!(panel.wants_remote(&peer, start));
        assert!(peer.data(late, false).is_none());
        assert!(!panel.wants_remote(&peer, late));
        panel.target = Some(peer.watch.host.clone());
        assert!(panel.wants_remote(&peer, late));
        peer.status = Status::Measuring;
        assert!(!panel.wants_remote(&peer, late));
        peer.status = Status::Connecting;
        assert!(!panel.wants_remote(&peer, late));
        peer.status = Status::Trouble(Failure::Offline, None);
        assert!(!panel.wants_remote(&peer, late));
        peer.status = Status::Live(late, Reading::default());
        peer.held = true;
        assert!(!panel.wants_remote(&peer, late));
        peer.held = false;
        peer.watch.host.containers = false;
        assert!(!panel.wants_remote(&peer, late));
    }

    #[test]
    fn reconnect_in_one_frame_discards_old_container_rows_but_a_gap_does_not() {
        let ctx = Context::default();
        let mut view = View::new(false);
        let mut host = Host::new("build", "").unwrap();
        host.containers = true;
        view.peers.push(Peer::new(host.clone()));
        view.sync(&ctx, true, false, 1000, None);
        let event = || Status::Live(Instant::now(), Reading::default());
        view.peers[0].watch.send_test_status(event());
        view.sync(&ctx, true, false, 1000, None);
        view.container_detail.target = Some(host);
        view.container_detail.accept(Ok(Vec::new()), false);
        view.peers[0].watch.send_test_status(Status::Measuring);
        view.sync(&ctx, true, false, 1000, None);
        assert!(view.container_detail.current().is_some());
        for status in [
            Status::Trouble(Failure::Offline, None),
            Status::Connecting,
            Status::Measuring,
            event(),
        ] {
            view.peers[0].watch.send_test_status(status);
        }
        view.sync(&ctx, true, false, 1000, None);
        assert!(matches!(view.peers[0].status, Status::Live(..)));
        assert!(view.container_detail.target.is_none());
        assert!(view.container_detail.current().is_none());
    }

    #[test]
    fn opt_in_is_per_machine_and_the_view_reset_drops_names() {
        let mut v = View::new(false);
        for name in ["first", "second"] {
            v.peers.push(Peer::new(Host::new(name, "").unwrap()));
        }
        assert!(!v.local_containers && !v.peers[0].watch.host.containers);
        v.toggle_containers(1, true).unwrap();
        assert!(v.peers[0].watch.host.containers && !v.peers[1].watch.host.containers);
        assert!(!v.local_containers);
        v.container_detail.accept(
            Ok(vec![Row {
                name: "hidden".into(),
                cpu: Some(1.),
                memory: None,
            }]),
            true,
        );
        let Some(Ok(rows)) = &v.container_detail.rows else {
            panic!()
        };
        assert_eq!(rows[0].name, "Container 01");
        v.sync_container_detail(&Context::default(), None, false);
        assert!(v.container_detail.rows.is_none());
        v.toggle_containers(1, false).unwrap();
        assert!(!v.peers[0].watch.host.containers);
        assert!(v.toggle_containers(3, true).is_err());
    }
}
