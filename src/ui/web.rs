//! The owner can start a read-only viewer for this launch only. Never
//! persist a credential or a flag that enables a listener at startup.
use super::{App, Dialog, Glyph, Preferences, detail::action, style::*};
use crate::control::{Action, Request, Status};
use crate::viewer::Server;
use eframe::egui::*;
use std::time::Duration;

pub(super) struct Viewer {
    server: Option<Server>,
    interactive: bool,
    saved: (u16, String),
    port: String,
    host: String,
    notice: Option<(&'static str, Tone)>,
}

impl Viewer {
    pub fn new(prefs: &Preferences, interactive: bool) -> Self {
        Self {
            server: None,
            interactive,
            saved: (prefs.viewer_port, prefs.viewer_host.clone()),
            port: prefs.viewer_port.to_string(),
            host: prefs.viewer_host.clone(),
            notice: None,
        }
    }

    pub fn watching(&self) -> bool {
        self.server.as_ref().is_some_and(Server::watching)
    }
    pub fn exploring(&self) -> bool {
        self.server.as_ref().is_some_and(Server::exploring)
    }
    pub fn enabled(&self) -> bool {
        self.server.is_some()
    }

    pub fn stop(&mut self) {
        self.server = None;
    }

    fn start(&mut self, ctx: &Context) -> Result<(), &'static str> {
        let port = self
            .port
            .trim()
            .parse()
            .map_err(|_| "Choose a port from 1024 to 65535.")?;
        let req = Request {
            action: Action::Enable,
            port: Some(port),
            https_host: Some(self.host.trim().to_ascii_lowercase()),
        };
        self.command(ctx, req, true).map(|_| ())
    }

    pub(super) fn command(
        &mut self,
        ctx: &Context,
        request: Request,
        private_view: bool,
    ) -> Result<Status, &'static str> {
        if !self.interactive {
            return Err("Open the first WinRes window and check permissions for local controls.");
        }
        request.validate()?;
        let port = request.port.unwrap_or(self.saved.0);
        let host = request.https_host.as_deref().unwrap_or(&self.saved.1);
        let different = port != self.saved.0 || host != self.saved.1;
        let was_enabled = self.enabled();
        match request.action {
            Action::Status => (),
            Action::Disable => {
                self.stop();
                self.notice = Some((
                    "Viewer disabled. The previous link has expired.",
                    Tone::Neutral,
                ));
            }
            Action::CopyLink => {
                let s = self
                    .server
                    .as_ref()
                    .ok_or("Enable the viewer before copying the link.")?;
                ctx.copy_text(s.link());
                self.notice = Some((
                    "Private link copied. Close Settings to resume sharing.",
                    Tone::Live,
                ));
            }
            Action::Configure | Action::Enable => {
                if was_enabled && different {
                    return Err("Disable the viewer before changing its port or private host.");
                }
                let start = request.action == Action::Enable && !was_enabled;
                let server = if start {
                    Some(
                        Server::start(port, ctx.clone(), (!host.is_empty()).then_some(host))
                            .map_err(|e| match e.kind() {
                                std::io::ErrorKind::AddrInUse => {
                                    "That port is in use. Choose a different one."
                                }
                                _ => "Cannot start the viewer. Check the port and try again.",
                            })?,
                    )
                } else {
                    None
                };
                if different {
                    Preferences::save_viewer(port, host)?;
                }
                self.port = port.to_string();
                self.host = host.to_owned();
                self.saved = (port, self.host.clone());
                if let Some(server) = server {
                    self.server = Some(server);
                    self.notice = Some((
                        "Ready. Copy the private link, then close Settings to share the dashboard.",
                        Tone::Live,
                    ));
                } else if different {
                    self.notice =
                        Some(("Saved. Enable the viewer to create a new link.", Tone::Live));
                }
            }
        }
        Ok(Status {
            enabled: self.enabled(),
            watching: self.watching(),
            private_view,
            port: self.saved.0,
            https_host: (!self.saved.1.is_empty()).then(|| self.saved.1.clone()),
            changed: different || self.enabled() != was_enabled,
        })
    }

    pub fn settings(&mut self, ui: &mut Ui, r: Rect) {
        let pal = palette(ui.ctx());
        let p = ui.painter().clone();
        let x = r.left();
        let y = r.top();
        let on = self.enabled();
        left(&p, x, y + 24., "Read-only viewer", sans(17.), pal.bright);
        let (status, accent) = if on {
            ("ENABLED", pal.accent)
        } else {
            ("OFF", pal.muted)
        };
        let t = right(&p, r.right(), y + 24., status, mono(13.), accent);
        fill(&p, rect(t.left() - 15., y + 20., 8., 8.), accent);
        left(
            &p,
            x,
            y + 55.,
            "Browse graphs and machines on your phone, tablet or another computer.",
            sans(14.),
            pal.text,
        );
        left(
            &p,
            x,
            y + 78.,
            "Viewers can also mirror this window. Settings and process details stay private.",
            sans(14.),
            pal.text,
        );
        hline(&p, x, y + 102., r.width(), pal.line);
        left(&p, x, y + 130., "Local port", sans(14.), pal.bright);
        left(
            &p,
            x + 148.,
            y + 130.,
            "Private HTTPS host",
            sans(14.),
            pal.bright,
        );
        right(&p, r.right(), y + 130., "Optional", sans(13.), pal.muted);
        let port = rect(x, y + 148., 132., 36.);
        let host = rect(x + 148., y + 148., r.width() - 148., 36.);
        for (area, value, id, hint, max) in [
            (port, &mut self.port, "viewer-port", "8787", 10),
            (
                host,
                &mut self.host,
                "viewer-host",
                "monitor.example.org",
                300,
            ),
        ] {
            let id = Id::unique(id);
            let hot = ui.memory(|m| m.has_focus(id));
            field(
                &p,
                area,
                if hot { pal.network } else { pal.edge },
                pal.inset,
            );
            let inside = area.shrink2(vec2(10., 6.));
            if on {
                fit(
                    &p,
                    inside,
                    if value.is_empty() {
                        "Local only"
                    } else {
                        value.as_str()
                    },
                    mono(14.),
                    pal.text,
                    false,
                );
            } else if ui
                .place(
                    inside,
                    TextEdit::singleline(value)
                        .id(id)
                        .char_limit(max)
                        .font(mono(14.))
                        .text_color(pal.bright)
                        .hint_text(RichText::new(hint).color(pal.dim))
                        .desired_width(inside.width())
                        .frame(Frame::NONE)
                        .margin(0.),
                )
                .changed()
            {
                self.notice = None;
            }
        }
        let port = self
            .server
            .as_ref()
            .map_or_else(|| self.port.clone(), |s| s.port().to_string());
        left(
            &p,
            x,
            y + 212.,
            format!("Listens on 127.0.0.1:{port} only. Use a private tunnel for another device."),
            sans(13.5),
            pal.text,
        );
        left(
            &p,
            x,
            y + 236.,
            "Set a hostname only for a private HTTPS proxy you control. No tunnel is created.",
            sans(13.5),
            pal.muted,
        );
        hline(&p, x, y + 260., r.width(), pal.line);
        left(
            &p,
            x,
            y + 283.,
            "Viewers can see host, container and process names and up to five minutes of charts.",
            sans(13.5),
            pal.text,
        );
        left(
            &p,
            x,
            y + 306.,
            "Disabling or quitting revokes the link. The viewer starts off each launch.",
            sans(13.5),
            pal.muted,
        );
        let controls = r.bottom() - 34.;
        if let Some((text, color)) = self.notice {
            fit(
                &p,
                rect(x, controls - 40., r.width(), 25.),
                text,
                sans(13.5),
                color.color(&pal),
                false,
            );
        }
        let primary = rect(r.right() - 129., controls, 129., 34.);
        if self.enabled() {
            let command = if action(
                ui,
                rect(primary.left() - 139., controls, 129., 34.),
                "Copy link",
                Glyph::Check,
            ) {
                Action::CopyLink
            } else if action(ui, primary, "Disable", Glyph::Pause) {
                Action::Disable
            } else {
                return;
            };
            let request = Request {
                action: command,
                port: None,
                https_host: None,
            };
            if let Err(e) = self.command(ui.ctx(), request, true) {
                self.notice = Some((e, Tone::Error));
            }
        } else if action(ui, primary, "Enable", Glyph::Play)
            && let Err(e) = self.start(ui.ctx())
        {
            self.notice = Some((e, Tone::Error));
        }
    }
}

impl App {
    pub(super) fn can_mirror(&self) -> bool {
        self.capture.is_none()
            && self.local_tree.is_none()
            && self.card_tree.is_none()
            && !self.byte.private_input()
            && !self.byte.archive_visible()
            && !self.byte.wants_tasks()
            && matches!(
                self.dialog,
                None | Some(Dialog::Instrument(_) | Dialog::Machine(_))
            )
    }
    pub(super) fn mirror(&mut self, ctx: &Context, clear_before_draw: bool) {
        if !self.viewer.enabled() {
            return;
        }
        // A dialog may close in the frame that last painted it. Check both
        // sides of painting so no such frame survives in the browser cache.
        let allowed = clear_before_draw && self.can_mirror();
        if let Some(server) = self.viewer.server.as_mut() {
            if !server.running() {
                self.viewer.stop();
                self.viewer.notice = Some((
                    "Viewer stopped unexpectedly. Enable it again to create a new link.",
                    Tone::Error,
                ));
                return;
            }
            server.refresh(ctx, allowed, Duration::from_millis(self.schedule.millis));
        }
        if allowed && let Some(server) = self.viewer.server.as_ref() {
            server.provide_dashboard(|| Some((self.dashboard_payload(ctx)?, self.theme.clone())));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{dashboard::Instrument, tests::fixture};
    use std::net::TcpListener;

    #[test]
    fn settings_never_start_a_listener_in_exports_or_from_saved_preferences() {
        let p = Preferences {
            viewer_port: 9012,
            viewer_host: "test.example.org".into(),
            ..Default::default()
        };
        let ctx = Context::default();
        let mut viewer = Viewer::new(&p, false);
        assert!(!viewer.enabled() && !viewer.watching());
        assert!(viewer.start(&ctx).is_err());
        let mut viewer = Viewer::new(&p, true);
        assert!(!viewer.enabled() && !viewer.watching());
        assert_eq!(viewer.port, "9012");
        for input in ["0", "-7", "1023", "65536", "9.5", "", "123x"] {
            viewer.port = input.into();
            assert!(viewer.start(&ctx).is_err());
        }
        let occupied = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        viewer.port = occupied.local_addr().unwrap().port().to_string();
        viewer.host = "https://test.example.org".into();
        assert!(viewer.start(&ctx).unwrap_err().contains("DNS"));
        viewer.host.clear();
        assert!(viewer.start(&ctx).unwrap_err().contains("in use"));
        assert!(!viewer.enabled());
    }

    #[test]
    fn copy_link_queues_one_clipboard_write_even_when_the_window_is_covered() {
        let ctx = Context::default();
        let mut v = Viewer::new(&Preferences::default(), true);
        v.server = Some(Server::start(0, ctx.clone(), None).unwrap());
        let link = v.server.as_ref().unwrap().link();
        let request = |action| Request {
            action,
            port: None,
            https_host: None,
        };
        let output = ctx.run_logic(&RawInput::default(), |ctx| {
            let status = v.command(ctx, request(Action::CopyLink), false).unwrap();
            assert!(!serde_json::to_string(&status).unwrap().contains('#'));
        });
        assert!(matches!(output.platform_output.commands.as_slice(),
            [OutputCommand::CopyText(text)] if *text == link));
        let disabled = ctx.run_logic(&RawInput::default(), |ctx| {
            v.command(ctx, request(Action::Disable), false).unwrap();
            assert!(v.command(ctx, request(Action::CopyLink), false).is_err());
        });
        assert!(disabled.platform_output.commands.is_empty());
    }

    #[test]
    fn only_dashboard_machine_and_sensor_readings_are_shareable() {
        let (_, mut app) = fixture();
        for d in [
            Dialog::Viewer,
            Dialog::Swarm,
            Dialog::Settings,
            Dialog::Licenses,
            Dialog::Recording {
                from_settings: false,
            },
            Dialog::Report,
            Dialog::Agents,
            Dialog::Fleets,
            Dialog::Tree,
            Dialog::Guide,
        ] {
            app.dialog = Some(d);
            assert!(!app.can_mirror());
        }
        for d in [
            None,
            Some(Dialog::Machine(0)),
            Some(Dialog::Machine(1)),
            Some(Dialog::Instrument(Instrument::Cpu)),
        ] {
            app.dialog = d;
            assert!(app.can_mirror());
        }
    }
}
