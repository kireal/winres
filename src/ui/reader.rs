//! One in-flight local read per open sheet. Keep displaying the last result
//! during refresh, but wait for the first result before exporting a snapshot.
use super::{detail::action, glyph::Glyph, style::*};
use eframe::egui::*;
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

type Data<T> = Result<T, &'static str>;

#[derive(Default)]
pub(super) struct Reader<T> {
    data: Option<Data<T>>,
    pending: Option<mpsc::Receiver<Data<T>>>,
    loaded: Option<Instant>,
}

impl<T: Send + 'static> Reader<T> {
    pub fn ready(&self) -> bool {
        self.data.is_some()
    }

    pub fn latest(&self) -> Option<&Result<T, &'static str>> {
        self.data.as_ref()
    }

    pub fn refresh_button(&mut self, ui: &Ui, r: Rect, y: f32) {
        if action(
            ui,
            rect(r.right() - 148., y - 14., 100., 28.),
            "Refresh",
            Glyph::Time,
        ) {
            self.loaded = None;
        }
    }

    pub fn contents(&self, ui: &Ui, r: Rect, loading: &str) -> Option<&T> {
        let pal = palette(ui.ctx());
        let msg = match &self.data {
            Some(Ok(data)) => return Some(data),
            Some(Err(err)) => err,
            None => loading,
        };
        center(
            ui.painter(),
            r.center().x,
            r.center().y,
            msg,
            sans(15.),
            pal.muted,
        );
        None
    }

    pub fn poll(
        &mut self,
        ctx: &Context,
        period: Duration,
        read: impl FnOnce() -> Data<T> + Send + 'static,
    ) {
        if let Some(rx) = &self.pending {
            let rows = match rx.try_recv() {
                Ok(rows) => rows,
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_secs(1));
                    return;
                }
                Err(_) => Err("Report reader interrupted."),
            };
            self.pending = None;
            self.data = Some(rows);
            self.loaded = Some(Instant::now());
        }
        if let Some(t) = self.loaded
            && t.elapsed() < period
        {
            ctx.request_repaint_after(period.saturating_sub(t.elapsed()));
            return;
        }
        let (tx, rx) = mpsc::channel();
        let wake = ctx.clone();
        if std::thread::Builder::new()
            .name("WinRes reports".into())
            .spawn(move || {
                let _ = tx.send(read());
                wake.request_repaint();
            })
            .is_ok()
        {
            self.pending = Some(rx);
        } else {
            self.data = Some(Err("Could not start the report reader."));
            self.loaded = Some(Instant::now());
        }
        ctx.request_repaint_after(period);
    }

    #[cfg(test)]
    pub fn pending(rx: mpsc::Receiver<Data<T>>) -> Self {
        Self {
            data: None,
            pending: Some(rx),
            loaded: None,
        }
    }

    #[cfg(test)]
    pub fn fixture(data: T) -> Self {
        Self {
            data: Some(Ok(data)),
            pending: None,
            loaded: Some(Instant::now()),
        }
    }
}
