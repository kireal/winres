//! One demand-driven cache per representation. The GPU mirror and the
//! interactive dashboard have independent clients and sampling deadlines.
//! No socket waits or PNG encoding run on the UI thread.
use super::*;
use std::{io::Write, sync::OnceLock};

const WAIT: Duration = Duration::from_secs(2);
// A missing frame may recover before the next sample. Limit retries even
// when an oversized or occluded window cannot supply one.
const RETRY: Duration = Duration::from_millis(500);
pub(super) type Job = (u64, Arc<egui::ColorImage>);

#[derive(Default)]
pub(super) struct Feed {
    state: Mutex<State>,
    ready: Condvar,
    requested: AtomicU64,
    pub stopped: AtomicBool,
}

#[derive(Default)]
struct State {
    allowed: bool,
    interval: Duration,
    // A new request supersedes a capture. Only a privacy change can
    // interrupt another browser still receiving a previously allowed image.
    permission: u64,
    serial: u64,
    started: Option<Instant>,
    pending: bool,
    body: Option<Arc<Body>>,
}

// An authenticated HTTP worker can compress JSON once for all browsers.
// The GUI and clients that only request the PNG never pay this cost.
pub(super) struct Body {
    pub raw: Vec<u8>,
    encoded: OnceLock<Option<Vec<u8>>>,
    theme: Option<Arc<Design>>,
    themed: OnceLock<Box<Body>>,
}

impl Body {
    fn new(raw: Vec<u8>, theme: Option<Arc<Design>>) -> Self {
        Self {
            raw,
            theme,
            encoded: OnceLock::new(),
            themed: OnceLock::new(),
        }
    }

    // Attach the bounded, re-encoded art only when the authenticated browser
    // lacks this revision. Keep the hot path free of PNG work and JSON copies.
    pub fn for_client(&self, revision: Option<&str>) -> &Self {
        let Some(theme) = &self.theme else {
            return self;
        };
        if theme.local_revision().as_deref() == revision {
            return self;
        }
        let Some(prefix) = self.raw.strip_suffix(b"}") else {
            return self;
        };
        self.themed.get_or_init(|| {
            let mut raw = prefix.to_vec();
            raw.extend_from_slice(br#","appearance":"#);
            serde_json::to_writer(&mut raw, &theme.viewer_appearance())
                .expect("serializable theme");
            raw.push(b'}');
            Box::new(Self::new(raw, None))
        })
    }

    pub fn gzip(&self) -> Option<&[u8]> {
        if self.raw.len() < 4096 {
            return None;
        }
        self.encoded
            .get_or_init(|| {
                let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
                gz.write_all(&self.raw).ok()?;
                gz.finish().ok().filter(|v| v.len() < self.raw.len())
            })
            .as_deref()
    }
}

pub(super) enum Reply {
    Private,
    Waiting,
    Bytes(u64, Arc<Body>, Duration),
}

impl Feed {
    pub fn watching(&self) -> bool {
        let mut s = self.state.lock().unwrap();
        let active = s.allowed && s.started.is_some_and(|t| t.elapsed() < s.interval + WAIT);
        if !active {
            s.body = None;
        }
        active
    }

    pub fn configure(&self, allowed: bool, interval: Duration) {
        let mut s = self.state.lock().unwrap();
        s.interval = interval;
        if s.allowed != allowed {
            s.allowed = allowed;
            // Invalidate both the last response and callbacks already in the GPU.
            self.requested.store(0, Ordering::Release);
            s.permission += 1;
            s.serial += 1;
            s.started = None;
            s.pending = false;
            s.body = None;
            self.ready.notify_all();
        }
    }

    pub fn allowed(&self, permission: u64) -> bool {
        let s = self.state.lock().unwrap();
        s.allowed && s.permission == permission
    }

    // Called only from an authenticated HTTP worker. Share one response
    // and its sampling deadline among all browsers in this mode.
    pub fn request(&self, ctx: &Context) -> Reply {
        let mut s = self.state.lock().unwrap();
        if !s.allowed || self.stopped.load(Ordering::Acquire) {
            return Reply::Private;
        }
        if let Some(t) = s.started {
            let age = t.elapsed();
            if s.pending && age >= WAIT {
                s.pending = false;
                self.ready.notify_all();
            }
            let reuse = if s.body.is_some() { s.interval } else { RETRY };
            if !s.pending && age < reuse {
                return Self::latest(&s);
            }
        }
        let wake = !s.pending;
        if wake {
            s.serial += 1;
            s.started = Some(Instant::now());
            s.pending = true;
            s.body = None;
            self.requested.store(s.serial, Ordering::Release);
        }
        let (serial, permission) = (s.serial, s.permission);
        let deadline = s.started.unwrap() + WAIT;
        if wake {
            // Never acquire an egui lock while holding the frame lock.
            drop(s);
            ctx.request_repaint();
            s = self.state.lock().unwrap();
        }
        let (s, _) = self
            .ready
            .wait_timeout_while(s, deadline.saturating_duration_since(Instant::now()), |s| {
                s.pending && s.serial == serial
            })
            .unwrap();
        if !s.allowed || s.permission != permission {
            return Reply::Private;
        }
        if s.serial != serial {
            return Reply::Waiting;
        }
        Self::latest(&s)
    }

    fn latest(s: &State) -> Reply {
        match (&s.body, s.started) {
            (Some(body), Some(t)) => Reply::Bytes(
                s.permission,
                body.clone(),
                s.interval.saturating_sub(t.elapsed()),
            ),
            _ => Reply::Waiting,
        }
    }

    // The interactive dashboard is a bounded copy of already measured
    // values. No work on idle frames, and no GPU readback when inspecting.
    pub fn provide(&self, build: impl FnOnce() -> Option<(Vec<u8>, Arc<Design>)>) {
        let serial = self.requested.swap(0, Ordering::AcqRel);
        if serial != 0 && self.in_flight(serial) {
            self.finish(
                serial,
                build().map(|(raw, theme)| {
                    let local = matches!(theme.key, crate::ui::ThemeKey::Local(_));
                    Body::new(raw, local.then_some(theme))
                }),
            );
        }
    }

    pub fn capture(&self, ctx: &Context, tx: &Arc<SyncSender<Job>>) {
        let serial = self.requested.swap(0, Ordering::AcqRel);
        if serial == 0 {
            return;
        }
        if !self.in_flight(serial) {
            return;
        }
        let size = ctx.viewport_rect().size() * ctx.pixels_per_point();
        if !frame::fits([size.x.ceil() as usize, size.y.ceil() as usize]) {
            self.finish(serial, None);
            return;
        }
        let weak = Arc::downgrade(tx);
        ctx.request_screenshot(move |image| {
            if let Some(tx) = weak.upgrade() {
                let _ = tx.try_send((serial, image));
            }
        });
        ctx.request_repaint();
    }

    fn in_flight(&self, serial: u64) -> bool {
        let s = self.state.lock().unwrap();
        s.serial == serial && s.pending && s.started.is_some_and(|t| t.elapsed() < WAIT)
    }

    fn finish(&self, serial: u64, data: Option<Body>) {
        let mut s = self.state.lock().unwrap();
        if s.serial == serial {
            s.body = data.map(Arc::new);
            s.pending = false;
            self.ready.notify_all();
        }
    }

    pub fn encode(&self, jobs: Receiver<Job>) {
        let mut job = jobs.recv().ok();
        while let Some((serial, image)) = job {
            if self.in_flight(serial) {
                self.finish(
                    serial,
                    frame::encode(&image).map(|bytes| Body::new(bytes, None)),
                );
            }
            drop(image);
            // Let the last PNG go after a quiet interval. From then on,
            // both workers sleep indefinitely until a new request or stop.
            job = match jobs.recv_timeout(Duration::from_secs(6)) {
                Ok(next) => Some(next),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    self.state.lock().unwrap().body = None;
                    jobs.recv().ok()
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => None,
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stalled_capture_is_waiting_and_can_retry_before_the_five_second_tick() {
        let feed = Arc::new(Feed::default());
        feed.configure(true, Duration::from_secs(5));
        let request = || {
            let feed = feed.clone();
            thread::spawn(move || feed.request(&Context::default()))
        };
        let wait_for = |serial| {
            let end = Instant::now() + Duration::from_secs(1);
            while feed.requested.load(Ordering::Acquire) != serial {
                assert!(Instant::now() < end);
                thread::sleep(Duration::from_millis(1));
            }
        };
        let first = request();
        wait_for(2);
        // Move the original deadline into the past without sleeping.
        feed.state.lock().unwrap().started = Some(Instant::now() - WAIT);
        let second = request();
        wait_for(3);
        feed.finish(3, None);
        assert!(matches!(first.join().unwrap(), Reply::Waiting));
        assert!(matches!(second.join().unwrap(), Reply::Waiting));
        feed.state.lock().unwrap().started = Some(Instant::now() - RETRY);
        let third = request();
        wait_for(4);
        feed.finish(4, Some(Body::new(vec![1, 2, 3], None)));
        assert!(matches!(third.join().unwrap(), Reply::Bytes(..)));
    }
}
