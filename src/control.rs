//! Same-account CLI control for app settings and the optional viewer. This pipe has no
//! TCP address. Neither its commands nor its responses contain viewer keys.
mod cli;
pub(crate) mod settings;
#[cfg(test)]
mod tests;
mod theme;
pub use cli::command;

use eframe::egui::Context;
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, Read, Write},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr::null_mut,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, INVALID_HANDLE_VALUE},
    Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX, SECURITY_ANONYMOUS,
        SECURITY_SQOS_PRESENT,
    },
    System::{
        Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeServerProcessId,
            PIPE_REJECT_REMOTE_CLIENTS,
        },
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    },
};

const BUDGET: Duration = Duration::from_secs(3);
const MAX: usize = 2048;

#[derive(Debug, PartialEq, Eq, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Action {
    Status,
    Configure,
    Enable,
    Disable,
    CopyLink,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub action: Action,
    pub port: Option<u16>,
    pub https_host: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Status {
    pub enabled: bool,
    pub watching: bool,
    pub private_view: bool,
    pub port: u16,
    pub https_host: Option<String>,
    pub changed: bool,
}

impl Request {
    pub fn validate(&self) -> Result<(), &'static str> {
        let edit = self.port.is_some() || self.https_host.is_some();
        if edit && !matches!(self.action, Action::Enable | Action::Configure) {
            return Err("Use configure or enable to set viewer options.");
        }
        if self.action == Action::Configure && !edit {
            return Err("Choose --port, --https-host or --local-only.");
        }
        if self.port.is_some_and(|port| port < 1024) {
            return Err("Choose a port from 1024 to 65535.");
        }
        if self
            .https_host
            .as_ref()
            .is_some_and(|host| !host.is_empty() && !crate::viewer::valid_host(host))
        {
            return Err("Enter one DNS hostname without a scheme, port, path or wildcard.");
        }
        Ok(())
    }
}

// Preserve the existing viewer wire format. Each request requires its own
// discriminator, and rejects unknown fields, so commands cannot overlap.
#[derive(Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Command {
    Viewer(Request),
    Settings(settings::Request),
    Window(WindowAction),
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum WindowAction {
    RestoreHidden,
}
impl Command {
    fn validate(&self) -> Result<(), &'static str> {
        match self {
            Self::Viewer(r) => r.validate(),
            Self::Settings(r) => r.validate(),
            Self::Window(_) => Ok(()),
        }
    }
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Reply {
    Viewer(Status),
    Settings(settings::Status),
    Restored(bool),
}
type Answer = Result<Reply, String>;

pub struct Pending {
    request: Command,
    expires: Instant,
    reply: SyncSender<Answer>,
}

pub struct Control {
    name: PathBuf,
    requests: Option<Receiver<Pending>>,
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

fn directory() -> io::Result<PathBuf> {
    crate::support_dir()
}

/// A profile gets one command owner. Derive a stable, opaque name without
/// putting either the account name or the display settings in the pipe.
fn pipe_name(dir: &Path) -> io::Result<PathBuf> {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(crate::platform::account()?);
    hash.update([0]);
    hash.update(dir.as_os_str().as_encoded_bytes());
    Ok(PathBuf::from(format!(
        r"\\.\pipe\WinRes-{:x}",
        hash.finalize()
    )))
}

fn endpoint(name: &Path) -> io::Result<File> {
    let wide = crate::platform::wide(name.as_os_str());
    crate::platform::private_security(false, |sa| {
        // SAFETY: Valid UTF-16 and security descriptor for this call. Only
        // the current user can connect and the pipe rejects network clients.
        let handle = unsafe {
            CreateNamedPipeW(
                wide.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_REJECT_REMOTE_CLIENTS,
                1,
                4096,
                4096,
                500,
                sa,
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: sole owner of the new pipe instance.
        Ok(unsafe { File::from_raw_handle(handle) })
    })
}

fn open(name: &Path) -> io::Result<File> {
    File::options()
        .read(true)
        .write(true)
        .security_qos_flags(SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS)
        .open(name)
}

fn client(name: &Path) -> io::Result<File> {
    let until = Instant::now() + Duration::from_millis(400);
    let pipe = loop {
        match open(name) {
            Err(e)
                if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) && Instant::now() < until =>
            {
                thread::sleep(Duration::from_millis(5))
            }
            result => break result?,
        }
    };
    // Reject an endpoint held by another Windows account before sending
    // anything. Never pass credentials or a viewer URL through this channel.
    let mut pid = 0;
    // SAFETY: query a live local pipe with a valid output buffer.
    if unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: request only the right needed to identify the server.
    let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: sole owner of the handle just opened.
    let process = unsafe { OwnedHandle::from_raw_handle(raw) };
    if crate::platform::process_account(process.as_raw_handle())? != crate::platform::account()? {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(pipe)
}

fn send(stream: &mut File, value: &impl Serialize) -> io::Result<()> {
    let mut buf = vec![0; 2];
    serde_json::to_writer(&mut buf, value)?;
    let n = buf.len() - 2;
    if n > MAX {
        return Err(io::ErrorKind::InvalidData.into());
    }
    buf[..2].copy_from_slice(&(n as u16).to_be_bytes());
    stream.write_all(&buf)
}

fn read_before(stream: &mut File, mut target: &mut [u8], deadline: Instant) -> io::Result<()> {
    while !target.is_empty() {
        if Instant::now() >= deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let n = crate::platform::available(stream)?.min(target.len());
        if n == 0 {
            thread::sleep(Duration::from_millis(3));
            continue;
        }
        stream.read_exact(&mut target[..n])?;
        target = &mut target[n..];
    }
    Ok(())
}
fn receive<T: serde::de::DeserializeOwned>(stream: &mut File, limit: Duration) -> io::Result<T> {
    let end = Instant::now() + limit;
    let mut len = [0u8; 2];
    read_before(stream, &mut len, end)?;
    let n = u16::from_be_bytes(len) as usize;
    if !(1..=MAX).contains(&n) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut buf = [0; MAX];
    read_before(stream, &mut buf[..n], end)?;
    Ok(serde_json::from_slice(&buf[..n])?)
}

fn exchange(dir: &Path, request: &Command) -> io::Result<Answer> {
    let mut pipe = client(&pipe_name(dir)?)?;
    send(&mut pipe, request)?;
    let answer = receive(&mut pipe, BUDGET + Duration::from_secs(1))?;
    // DisconnectNamedPipe discards unread data. Confirm receipt instead of
    // blocking the server in FlushFileBuffers on an abandoned request.
    let _ = pipe.write_all(&[1]);
    Ok(answer)
}

/// A plain relaunch should find the monitor already in the notification
/// area. A visible instance or a different launch option keeps its old behavior.
pub(crate) fn restore_hidden() -> bool {
    matches!(
        directory().and_then(|dir| exchange(&dir, &Command::Window(WindowAction::RestoreHidden))),
        Ok(Ok(Reply::Restored(true)))
    )
}

fn serve_one(ctx: &Context, pipe: &mut File, tx: &SyncSender<Pending>) -> io::Result<()> {
    let request = receive::<Command>(pipe, Duration::from_millis(500))?;
    let (reply, rx) = mpsc::sync_channel(1);
    let expires = Instant::now() + BUDGET;
    tx.try_send(Pending {
        request,
        expires,
        reply,
    })
    .map_err(|_| io::ErrorKind::WouldBlock)?;
    ctx.request_repaint();
    let answer = rx
        .recv_timeout(BUDGET)
        .map_err(|_| io::ErrorKind::TimedOut)?;
    send(pipe, &answer)?;
    read_before(
        pipe,
        &mut [0u8],
        Instant::now() + Duration::from_millis(500),
    )
}

impl Control {
    pub fn start(ctx: &Context) -> io::Result<Self> {
        Self::bind(ctx, &directory()?)
    }
    fn bind(ctx: &Context, dir: &Path) -> io::Result<Self> {
        let name = pipe_name(dir)?;
        let mut pipe = endpoint(&name)?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let (tx, requests) = mpsc::sync_channel(1);
        let ctx = ctx.clone();
        let worker = thread::Builder::new()
            .name("WinRes local CLI".into())
            .spawn(move || {
                while !stopped.load(Ordering::Acquire) {
                    let handle = pipe.as_raw_handle();
                    // SAFETY: this worker exclusively owns the synchronous pipe.
                    let connected = unsafe { ConnectNamedPipe(handle, null_mut()) } != 0
                        || io::Error::last_os_error().raw_os_error()
                            == Some(ERROR_PIPE_CONNECTED as i32);
                    if connected && !stopped.load(Ordering::Acquire) {
                        let _ = serve_one(&ctx, &mut pipe, &tx);
                    }
                    // SAFETY: end this client session before accepting another.
                    unsafe {
                        DisconnectNamedPipe(handle);
                    }
                    if !connected {
                        thread::sleep(Duration::from_millis(10));
                    }
                }
            })?;
        Ok(Self {
            name,
            stop,
            requests: Some(requests),
            worker: Some(worker),
        })
    }

    pub fn take(&self) -> Option<Pending> {
        self.requests.as_ref()?.try_recv().ok()
    }
}
impl Drop for Control {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.requests.take();
        // Wake a blocking ConnectNamedPipe. No idle timer or loopback port.
        drop(open(&self.name));
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Pending {
    pub fn handle(self, run: impl FnOnce(Command) -> Result<Reply, &'static str>) {
        if Instant::now() < self.expires {
            let result = self.request.validate().and_then(|()| run(self.request));
            let _ = self.reply.try_send(result.map_err(str::to_owned));
        }
    }
}
