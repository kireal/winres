//! Read-only GPU mirror and interactive dashboard. The network code
//! receives no reference to the app, sampler, archive or input handling.
mod feed;
mod frame;
mod http;
#[cfg(test)]
mod tests;

use crate::ui::theme::Design;
use eframe::egui::{self, Context};
use std::{
    fmt::Write as _,
    io::{self, Read},
    net::{Ipv4Addr, TcpListener},
    os::windows::io::{AsRawHandle, AsRawSocket, FromRawHandle, OwnedHandle},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender, sync_channel},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use windows_sys::Win32::{
    Foundation::WAIT_OBJECT_0,
    Networking::WinSock::{
        FD_ACCEPT, WSAEnumNetworkEvents, WSAEventSelect, WSAGetLastError, WSANETWORKEVENTS,
    },
    System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects},
};

fn event() -> io::Result<OwnedHandle> {
    // SAFETY: unnamed, initially clear manual reset event with default security.
    let handle = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: sole owner of this newly created event.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

struct ListenerWait {
    stop: Arc<OwnedHandle>,
    incoming: OwnedHandle,
}
impl ListenerWait {
    fn new(socket: &TcpListener, stop: Arc<OwnedHandle>) -> io::Result<Self> {
        let incoming = event()?;
        // SAFETY: the worker owns socket and incoming for its entire lifetime.
        unsafe {
            if WSAEventSelect(
                socket.as_raw_socket() as _,
                incoming.as_raw_handle() as _,
                FD_ACCEPT as i32,
            ) != 0
            {
                return Err(io::Error::from_raw_os_error(WSAGetLastError()));
            }
        }
        Ok(Self { stop, incoming })
    }
    fn ready(&self, socket: &TcpListener) -> bool {
        let events = [self.stop.as_raw_handle(), self.incoming.as_raw_handle()];
        let mut result = WSANETWORKEVENTS::default();
        // SAFETY: both handles and the socket stay alive for this call. Clear
        // the accept notification atomically before rearming with accept().
        unsafe {
            WaitForMultipleObjects(2, events.as_ptr(), 0, INFINITE) == WAIT_OBJECT_0 + 1
                && WSAEnumNetworkEvents(socket.as_raw_socket() as _, events[1] as _, &mut result)
                    == 0
        }
    }
}

/// One DNS name only. Ports and schemes are fixed for the HTTPS origin.
pub fn valid_host(host: &str) -> bool {
    (3..=253).contains(&host.len())
        && host.contains('.')
        && host
            .rsplit('.')
            .next()
            .is_some_and(|s| s.bytes().any(|b| b.is_ascii_lowercase()))
        && host.split('.').all(|part| {
            (1..=63).contains(&part.len())
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

pub struct Server {
    http: Arc<http::Http>,
    tx: Arc<SyncSender<feed::Job>>,
    stop: Arc<OwnedHandle>,
    listener: JoinHandle<()>,
    encoder: JoinHandle<()>,
    port: u16,
    policy: Option<(bool, Duration)>,
}

impl Server {
    pub fn start(port: u16, ctx: Context, https_host: Option<&str>) -> io::Result<Self> {
        if https_host.is_some_and(|host| !valid_host(host)) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        socket.set_nonblocking(true)?;
        let port = socket.local_addr()?.port();
        let mut random = [0; 32];
        crate::platform::random(&mut random)?;
        let mut key = String::with_capacity(64);
        for byte in random {
            write!(key, "{byte:02x}").unwrap();
        }
        let http = Arc::new(http::Http {
            ctx,
            feed: Arc::default(),
            inspect: feed::Feed::default(),
            host: https_host.map(str::to_owned),
            key,
        });
        let stop = Arc::new(event()?);
        let wait = ListenerWait::new(&socket, stop.clone())?;
        let (tx, rx) = sync_channel(1);
        let feed = http.feed.clone();
        let encoder = thread::Builder::new()
            .name("WinRes viewer PNG".into())
            .spawn(move || feed.encode(rx))?;
        let worker = http.clone();
        let listener = thread::Builder::new()
            .name("WinRes viewer".into())
            .spawn(move || worker.serve(socket, wait))?;
        Ok(Self {
            http,
            tx: Arc::new(tx),
            stop,
            listener,
            encoder,
            port,
            policy: None,
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn link(&self) -> String {
        let origin = match &self.http.host {
            Some(host) => format!("https://{host}"),
            None => format!("http://127.0.0.1:{}", self.port),
        };
        format!("{origin}/#{}", self.http.key)
    }

    pub fn running(&self) -> bool {
        !self.listener.is_finished() && !self.encoder.is_finished()
    }

    pub fn watching(&self) -> bool {
        self.http.feed.watching() || self.exploring()
    }
    pub fn exploring(&self) -> bool {
        self.http.inspect.watching()
    }
    pub fn provide_dashboard(&self, build: impl FnOnce() -> Option<(Vec<u8>, Arc<Design>)>) {
        self.http.inspect.provide(build);
    }

    pub fn refresh(&mut self, ctx: &Context, allowed: bool, interval: Duration) {
        let interval = interval.clamp(Duration::from_millis(500), Duration::from_secs(5));
        if self.policy != Some((allowed, interval)) {
            self.policy = Some((allowed, interval));
            self.http.feed.configure(allowed, interval);
            self.http.inspect.configure(allowed, interval);
        }
        if allowed {
            self.http.feed.capture(ctx, &self.tx);
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.http.feed.stopped.store(true, Ordering::Release);
        // SAFETY: the listener owns the other reference until its wait ends.
        unsafe {
            SetEvent(self.stop.as_raw_handle());
        }
        self.http.feed.configure(false, Duration::ZERO);
        self.http.inspect.stopped.store(true, Ordering::Release);
        self.http.inspect.configure(false, Duration::ZERO);
    }
}
