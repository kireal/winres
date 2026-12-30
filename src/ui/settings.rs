//! CLI changes are saved as one edit before updating the live controls.
use super::{App, Pane, Preferences};
use crate::control::{
    Command, Reply,
    settings::{Custom, Monitor, Operation, Request, Status, View},
};
use eframe::egui::Context;

impl App {
    pub(super) fn set_dashboard(&mut self, combined: bool) {
        if combined && let Some(panel) = &self.local_tree {
            self.card_tree = Some(panel.for_scope(true));
        } else if !combined && let Some(panel) = &self.card_tree {
            self.local_tree = Some(panel.for_scope(false));
        }
        if combined {
            self.swarm.enter_combined(self.table.pane);
            self.table.pane = Pane::Swarm;
        } else if self.swarm.combined() {
            self.table.pane = self.swarm.leave_combined();
        }
        self.table.expanded = false;
        self.transition = 1.;
    }

    pub(super) fn handle_command(
        &mut self,
        ctx: &Context,
        frame: &eframe::Frame,
        cmd: Command,
    ) -> Result<Reply, &'static str> {
        match cmd {
            Command::Window(crate::control::WindowAction::RestoreHidden) => {
                Ok(Reply::Restored(super::tray::restore_hidden(frame)))
            }
            Command::Viewer(r) => self
                .viewer
                .command(ctx, r, !self.can_mirror())
                .map(Reply::Viewer),
            Command::Settings(r) => {
                let before = self.theme.clone();
                let result = self.update_settings(r, Preferences::save_settings)?;
                if !self.theme.same(&before) {
                    self.theme.install(ctx);
                }
                Ok(Reply::Settings(result))
            }
        }
    }

    fn current_settings(&self) -> Status {
        Status {
            theme: Some(self.theme.key),
            custom: Custom::for_design(&self.theme),
            interval_ms: self.schedule.millis,
            monitor: if self.swarm.background {
                Monitor::Always
            } else {
                Monitor::Swarm
            },
            recording: self.recorder.mode,
            view: if self.table.pane == Pane::Swarm && self.swarm.combined() {
                View::Swarm
            } else {
                View::ThisPc
            },
            byte: self.byte.enabled,
            local_containers: self.swarm.local_containers,
            paused: self.schedule.paused,
            dry_run: false,
            changed: false,
            would_change: false,
        }
    }

    fn update_settings(
        &mut self,
        request: Request,
        save: impl FnOnce(&Request) -> Result<bool, &'static str>,
    ) -> Result<Status, &'static str> {
        request.validate()?;
        let current = self.current_settings();
        if request.settings == Operation::Status {
            return Ok(current);
        }
        if (request.view.is_some() || request.byte.is_some()) && self.dialog.is_some() {
            return Err("Close the dialog in WinRes before changing the dashboard.");
        }
        if (request.recording.is_some() || request.monitor.is_some())
            && self.monitoring_save.error().is_some()
        {
            return Err(
                "Resolve the unsaved change in Settings → History before editing monitoring.",
            );
        }
        // Resolve the complete pack before touching any preference or live
        // control. Re-applying the same ID also picks up PNG-only edits.
        let target = request
            .theme
            .map(|key| key.load())
            .transpose()
            .map_err(|_| "Cannot load this theme. Check it with winres theme validate.")?;
        let appearance = target.as_ref().unwrap_or(&self.theme);
        let mut next = Status {
            theme: Some(appearance.key),
            custom: Custom::for_design(appearance),
            interval_ms: request.interval_ms.unwrap_or(current.interval_ms),
            monitor: request.monitor.unwrap_or(current.monitor),
            recording: request.recording.unwrap_or(current.recording),
            view: request.view.unwrap_or(current.view),
            byte: request.byte.unwrap_or(current.byte),
            local_containers: request.local_containers.unwrap_or(current.local_containers),
            ..current
        };
        next.would_change = next != current || (request.view.is_some() && self.table.expanded);
        if request.dry_run {
            // A one-launch override may already have the requested appearance
            // even though the next launch would still use another theme.
            if let Some(theme) = request.theme
                && !next.would_change
            {
                next.would_change = theme != super::ThemeKey::saved()?;
            }
            next.dry_run = true;
            return Ok(next);
        }
        if request.persists() {
            next.would_change |= save(&request)?;
            // Ignore these already saved choices when merging later GUI changes on exit.
            if let Some(initial) = self.preferences.as_mut() {
                initial.apply_settings(&request);
            }
        }
        if let Some(v) = request.view {
            self.set_dashboard(v == View::Swarm);
        }
        if next.interval_ms != current.interval_ms {
            self.schedule.millis = next.interval_ms;
            self.monitor.change(self.schedule);
        }
        if next.recording != current.recording {
            self.recorder.set(next.recording);
            self.confirm_clear = false;
        }
        self.swarm.background = next.monitor == Monitor::Always;
        if let Some(theme) = target {
            if !self.theme.same(&theme) {
                self.theme = theme;
                self.theme_picker = None;
            }
            self.theme_error = None;
        }
        self.swarm.local_containers = next.local_containers;
        self.byte.enabled = next.byte;
        next.changed = next.would_change;
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::Mode;
    #[test]
    fn settings_are_atomic_and_preview_does_not_connect_or_save() {
        let (_, mut app) = crate::ui::tests::fixture();
        app.schedule.paused = true;
        let before = app.current_settings();
        assert!(before.byte);
        let mut request = Request {
            settings: Operation::Configure,
            theme: Some(crate::ui::Skin::Cascade.into()),
            interval_ms: Some(5000),
            view: Some(View::Swarm),
            monitor: Some(Monitor::Always),
            recording: Some(Mode::Processes),
            byte: Some(false),
            local_containers: Some(true),
            dry_run: true,
        };
        let result = app
            .update_settings(request, |_| panic!("preview must be read-only"))
            .unwrap();
        assert!(result.would_change && !result.changed && result.paused && result.local_containers);
        assert_eq!(result.theme, Some(crate::ui::Skin::Cascade.into()));
        assert_eq!(app.current_settings(), before);
        request.dry_run = false;
        assert!(app.update_settings(request, |_| Err("busy")).is_err());
        assert_eq!(app.current_settings(), before);
        let result = app.update_settings(request, |_| Ok(true)).unwrap();
        assert!(result.changed && result.paused && !result.byte);
        assert_eq!(app.theme.key, crate::ui::Skin::Cascade.into());
        assert_eq!(app.current_settings().view, View::Swarm);
        assert_eq!(app.schedule.millis, 5000);
        assert!(app.swarm.background && app.swarm.local_containers);
        assert_eq!(app.recorder.mode, Mode::Processes);
        assert!(!app.update_settings(request, |_| Ok(false)).unwrap().changed);
        let back = Request {
            settings: Operation::Configure,
            view: Some(View::ThisPc),
            ..Default::default()
        };
        app.dialog = Some(super::super::Dialog::Settings);
        assert!(app.update_settings(back, |_| unreachable!()).is_err());
        app.dialog = None;
        let r = app.update_settings(back, |_| unreachable!()).unwrap();
        assert_eq!(r.view, View::ThisPc);
        assert_eq!(r.interval_ms, 5000);
        assert!(r.paused);
    }
}
