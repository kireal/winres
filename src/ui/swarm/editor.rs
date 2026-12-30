use super::*;

#[derive(Default)]
pub(super) struct Form {
    address: String,
    label: String,
    source: config::Source,
    editing: Option<usize>,
    removing: Option<usize>,
    notice: Option<&'static str>,
    focus: bool,
}

impl Form {
    pub(super) fn reconcile(&mut self, old: &[Host], saved: &[Host]) {
        self.removing = None;
        if let Some(index) = self.editing {
            self.editing = old
                .get(index)
                .and_then(|host| saved.iter().position(|h| h == host));
            if self.editing.is_none() {
                *self = Self {
                    notice: Some("This host was changed elsewhere. Review the updated list."),
                    ..Self::default()
                };
            }
        }
    }
}

fn input(ui: &mut Ui, area: Rect, id: Id, value: &mut String, hint: &str, focus: bool) -> Response {
    let pal = palette(ui.ctx());
    let active = ui.memory(|m| m.has_focus(id)) || focus;
    field(
        ui.painter(),
        area,
        if active { pal.secondary } else { pal.edge },
        pal.inset,
    );
    let content = area.shrink2(vec2(10., 6.));
    let response = ui.place(
        content,
        TextEdit::singleline(value)
            .id(id)
            .hint_text(RichText::new(hint).color(pal.dim))
            .font(sans(14.))
            .text_color(pal.bright)
            .desired_width(content.width())
            .frame(Frame::NONE)
            .margin(0.)
            .char_limit(300),
    );
    if focus {
        response.request_focus();
    }
    response
}

fn command(
    ui: &Ui,
    r: Rect,
    label: &str,
    accent: Color32,
    id: impl std::hash::Hash + std::fmt::Debug,
) -> bool {
    let pal = palette(ui.ctx());
    let res = click(ui, r, ("swarm-editor", id));
    let hot = res.hovered() || res.has_focus();
    let bg = blend(pal.panel, accent, if hot { 0.22 } else { 0.10 });
    field(
        ui.painter(),
        r,
        if hot {
            accent
        } else {
            blend(pal.edge, accent, 0.44)
        },
        bg,
    );
    center(
        ui.painter(),
        r.center().x,
        r.center().y,
        label,
        sans(13.5),
        accent,
    );
    res.clicked()
}

impl View {
    pub fn edit(&mut self, idx: Option<usize>) {
        self.form = Form {
            focus: true,
            ..Form::default()
        };
        if let Some(idx) = idx
            && let Some(peer) = self.peers.get(idx)
        {
            self.form.address = peer.watch.host.address().to_owned();
            self.form.label = peer.watch.host.label().to_owned();
            self.form.source = peer.watch.host.source;
            self.form.editing = Some(idx);
        }
    }

    pub(super) fn commit(&mut self) -> Result<(), &'static str> {
        let mut next = Host::new(&self.form.address, &self.form.label)?;
        next.source = self.form.source;
        let mut hosts = self.hosts();
        let editing = self.form.editing;
        if hosts
            .iter()
            .enumerate()
            .any(|(i, h)| Some(i) != editing && h.duplicate_of(&next))
        {
            return Err("That SSH address and source are already in Swarm.");
        }
        if let Some(i) = editing {
            // A rename keeps the opt-in. A new login, source or machine needs a new choice.
            if hosts[i].address() == next.address() && hosts[i].source == next.source {
                next.containers = hosts[i].containers;
            }
            hosts[i] = next.clone();
        } else {
            if hosts.len() >= config::MAX_HOSTS {
                return Err("Swarm holds up to 12 remote hosts. Remove one before adding another.");
            }
            hosts.push(next.clone());
        }
        self.save(&hosts)?;
        if let Some(i) = editing {
            let peer = &mut self.peers[i];
            if peer.watch.host.address() == next.address()
                && peer.watch.host.source == next.source
                && !peer.held
            {
                peer.watch.host = next;
                if matches!(peer.status, Status::Trouble(..)) {
                    peer.restart();
                }
            } else {
                *peer = Peer::new(next);
            }
        } else {
            self.peers.push(Peer::new(next));
        }
        self.board.reset_sources();
        self.changed = true;
        self.filter.clear();
        self.selected = Some(editing.unwrap_or(self.peers.len() - 1) + 1);
        self.scroll_to = true;
        self.form = Form::default();
        Ok(())
    }

    pub(super) fn remove(&mut self, i: usize) -> Result<(), &'static str> {
        let mut entries = self.hosts();
        entries.remove(i);
        self.save(&entries)?;
        self.peers.remove(i);
        self.form = Form::default();
        self.selected = None;
        self.board.reset_sources();
        self.changed = true;
        Ok(())
    }

    /// True only for a successful save. Open the new row in the Swarm pane.
    pub fn editor(&mut self, ui: &mut Ui, r: Rect, paused: bool) -> bool {
        let pal = palette(ui.ctx());
        let x = r.left();
        let y = r.top();
        let p = ui.painter().clone();
        let editing = self.form.editing.is_some();
        left(
            &p,
            x,
            y + 20.,
            if editing { "Edit host" } else { "Add host" },
            sans(16.5),
            pal.bright,
        );
        if editing
            && command(
                ui,
                rect(r.right() - 83., y + 5., 83., 29.),
                "Cancel",
                pal.text,
                "cancel",
            )
        {
            self.edit(None);
        }
        for (left, width, title, mode) in [
            (114., 126., "Mac or Linux", config::Source::Auto),
            (248., 158., "Windows via WSL", config::Source::WindowsWsl),
        ] {
            let area = rect(x + left, y + 5., width, 29.);
            if command(
                ui,
                area,
                title,
                if self.form.source == mode {
                    pal.secondary
                } else {
                    pal.muted
                },
                title,
            ) {
                self.form.source = mode;
                self.form.notice = None;
                self.form.removing = None;
                self.form.focus = true;
            }
            if self.form.source == mode {
                fill(
                    &p,
                    rect(area.left() + 9., area.center().y - 2.5, 5., 5.),
                    pal.secondary,
                );
            }
        }
        let windows = self.form.source == config::Source::WindowsWsl;
        left(
            &p,
            x,
            y + 49.,
            if windows {
                "Use a trusted WSL login. PowerShell reads the Windows host’s performance counters."
            } else {
                "Use a trusted SSH login. Macs run a verified temporary helper. Linux uses awk."
            },
            sans(13.5),
            pal.muted,
        );
        let address = rect(x, y + 95., (r.width() - 144.) * 0.565, 36.);
        let submit = rect(r.right() - 125., y + 95., 125., 36.);
        let label = rect(
            address.right() + 10.,
            y + 95.,
            submit.left() - address.right() - 20.,
            36.,
        );
        left(&p, x, y + 78., "SSH alias, name or IP", sans(13.), pal.text);
        left(
            &p,
            label.left(),
            y + 78.,
            "Display name",
            sans(13.),
            pal.text,
        );
        let a = input(
            ui,
            address,
            address_id(),
            &mut self.form.address,
            if windows {
                "WSL alias or user@host"
            } else {
                "studio.local or user@host"
            },
            std::mem::take(&mut self.form.focus),
        );
        let b = input(
            ui,
            label,
            name_id(),
            &mut self.form.label,
            "Optional",
            false,
        );
        if a.changed() || b.changed() {
            self.form.notice = None;
            self.form.removing = None;
        }
        let submit_label = match (editing, paused) {
            (true, true) => "Save",
            (true, false) => "Save & connect",
            (false, true) => "Add Host",
            (false, false) => "Add & connect",
        };
        if command(ui, submit, submit_label, pal.secondary, "commit")
            || ((a.lost_focus() || b.lost_focus()) && ui.input(|i| i.key_pressed(Key::Enter)))
        {
            match self.commit() {
                Ok(()) => return true,
                Err(message) => self.form.notice = Some(message),
            }
        }
        let notice = self.error.or(self.form.notice);
        let hint = if paused {
            "Monitoring is paused. Resume sampling to start SSH."
        } else if self.background {
            "SSH stays active across views. Pause to disconnect, or change this in Settings → History."
        } else {
            "SSH stays active in the background while Swarm is selected. Pause to disconnect."
        };
        fit(
            &p,
            rect(x, y + 139., r.width(), 22.),
            notice.unwrap_or(hint),
            sans(13.),
            if notice.is_some() {
                pal.danger
            } else {
                pal.muted
            },
            false,
        );

        hline(&p, x, y + 176., r.width(), pal.line);
        left(&p, x, y + 199., "SAVED HOSTS", pal.display(21.), pal.bright);
        right(
            &p,
            r.right(),
            y + 199.,
            format!("{} / {}", self.peers.len(), config::MAX_HOSTS),
            mono(12.),
            pal.muted,
        );
        let area = Rect::from_min_max(pos2(x, y + 218.), pos2(r.right(), r.bottom() - 45.));
        if self.peers.is_empty() {
            field(&p, area, pal.line, pal.inset);
            Glyph::Swarm.paint(&p, area.center() - vec2(0., 24.), 30., pal.secondary);
            center(
                &p,
                area.center().x,
                area.center().y + 8.,
                "This PC is always included.",
                sans(15.),
                pal.text,
            );
            center(
                &p,
                area.center().x,
                area.center().y + 33.,
                "Add an SSH host to compare live readings.",
                sans(13.),
                pal.muted,
            );
        } else {
            let mut list = ui.new_child(
                UiBuilder::new()
                    .id_salt("swarm-address-book")
                    .max_rect(area)
                    .layout(Layout::top_down(Align::Min)),
            );
            list.set_clip_rect(area);
            list.spacing_mut().item_spacing.y = 0.;
            list.spacing_mut().scroll.dormant_handle_opacity = 0.72;
            // Fit four complete two-line entries above the fixed footer.
            let row_height = (area.height() / 4.).max(46.);
            let mut remove = None;
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show_rows(&mut list, row_height, self.peers.len(), |ui, rows| {
                    for i in rows {
                        let (row, _) = ui.allocate_exact_size(
                            vec2(area.width() - 9., row_height),
                            Sense::hover(),
                        );
                        let p = ui.painter();
                        let cy = row.center().y;
                        let l = row.left() + 11.;
                        let end = row.right() - 8.;
                        if self.form.editing == Some(i) {
                            fill(p, row, blend(pal.panel, pal.secondary, 0.08));
                        }
                        hline(p, row.left(), row.bottom() - 1., row.width(), pal.line);
                        let h = &self.peers[i].watch.host;
                        Glyph::Computer.paint(p, pos2(l + 10., cy), 22., pal.secondary);
                        let text = rect(l + 32., cy - 21., row.width() - 265., 22.);
                        fit(p, text, h.name(), sans(14.), pal.bright, false);
                        fit(
                            p,
                            text.translate(vec2(0., 20.)),
                            &format!(
                                "{}  ·  {}",
                                if h.source == config::Source::WindowsWsl {
                                    "Windows via WSL"
                                } else {
                                    "SSH"
                                },
                                h.address()
                            ),
                            mono(12.),
                            pal.muted,
                            false,
                        );
                        if self.form.removing == Some(i) {
                            if command(
                                ui,
                                rect(end - 89., cy - 14., 89., 28.),
                                "Cancel",
                                pal.text,
                                ("keep", i),
                            ) {
                                self.form.removing = None;
                            }
                            if command(
                                ui,
                                rect(end - 209., cy - 14., 111., 28.),
                                "Remove Host",
                                pal.danger,
                                ("confirm", i),
                            ) {
                                remove = Some(i);
                            }
                        } else {
                            if command(
                                ui,
                                rect(end - 163., cy - 14., 65., 28.),
                                "Edit",
                                pal.text,
                                ("edit", i),
                            ) {
                                self.edit(Some(i));
                            }
                            if command(
                                ui,
                                rect(end - 89., cy - 14., 89., 28.),
                                "Remove",
                                pal.danger,
                                ("remove", i),
                            ) {
                                self.form.removing = Some(i);
                            }
                        }
                    }
                });
            if let Some(i) = remove
                && let Err(e) = self.remove(i)
            {
                self.form.notice = Some(e);
            }
        }
        hline(&p, x, r.bottom() - 36., r.width(), pal.line);
        left(
            &p,
            x,
            r.bottom() - 12.,
            "Manage local load and process recording in Settings → History.",
            sans(12.8),
            pal.muted,
        );
        if command(
            ui,
            rect(r.right() - 124., r.bottom() - 27., 124., 29.),
            "Open Swarm",
            pal.accent,
            "open",
        ) {
            self.form = Form::default();
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enter(v: &mut View, address: &str, label: &str) -> Result<(), &'static str> {
        v.form.address = address.into();
        v.form.label = label.into();
        v.commit()
    }

    #[test]
    fn renaming_keeps_samples_and_changing_the_destination_resets_them() {
        let mut view = View::new(false);
        enter(&mut view, "studio.local", "Studio").unwrap();
        let old = view.peers[0].watch.clone();
        old.send_test_status(Status::Measuring);
        view.peers[0].receive();
        view.edit(Some(0));
        enter(&mut view, "studio.local", "Upstairs").unwrap();
        assert_eq!(view.peers[0].status, Status::Measuring);
        assert_eq!(view.peers[0].watch.host.name(), "Upstairs");
        view.edit(Some(0));
        enter(&mut view, "air.local", "Laptop").unwrap();
        old.send_test_status(Status::Trouble(Failure::Offline, None));
        view.peers[0].receive();
        assert_eq!(view.peers[0].status, Status::Connecting);
        assert_eq!(view.peers[0].watch.host.name(), "Laptop");
    }

    #[test]
    fn rejected_edits_and_failed_writes_keep_the_original_list() {
        let mut view = View::new(false);
        for idx in 0..config::MAX_HOSTS {
            enter(&mut view, &format!("desk-{idx}"), "").unwrap();
        }
        let expected = view.hosts();
        assert!(enter(&mut view, "extra", "").is_err());
        view.edit(Some(1));
        assert!(enter(&mut view, "dev@DESK-0.", "Duplicate").is_err());
        assert!(enter(&mut view, "unknown host", "Invalid").is_err());
        assert_eq!(view.hosts(), expected);
        view.error = Some("Cannot write");
        assert_eq!(enter(&mut view, "spare", ""), Err("Cannot write"));
        assert_eq!(view.remove(1), Err("Cannot write"));
        assert_eq!(view.hosts(), expected);
    }
}
