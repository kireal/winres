//! One HTTP/1.x GET per connection, no request body or file-system paths.
//! The two live views require the same session key and permission checks.
use super::{
    feed::{Feed, Reply},
    *,
};
use crate::ui::{Skin, theme::pack};
use std::{io::Write, net::TcpStream, sync::OnceLock};

// Two simultaneous page loads, including fonts and art, must have room
// alongside live requests waiting for the next frame. Keep both limits finite.
const CLIENTS: usize = 24;
const REQUESTS_PER_SECOND: usize = 64;
const STYLES: &str = concat!(
    include_str!("viewer.css"),
    "\n",
    include_str!("inspect.css")
);
const SCRIPTS: &str = concat!(
    include_str!("charts.js"),
    "\n",
    include_str!("inspect.js"),
    "\n",
    include_str!("viewer.js")
);

// The script and image routes share the same immutable preset manifests.
// Local previews are only sent with authenticated dashboard snapshots.
fn presets() -> &'static [serde_json::Value] {
    static PRESETS: OnceLock<[serde_json::Value; Skin::ALL.len()]> = OnceLock::new();
    PRESETS.get_or_init(|| {
        Skin::ALL.map(|skin| {
            serde_json::from_slice(pack::preset(skin).file("theme.json").unwrap())
                .expect("validated preset")
        })
    })
}

pub(super) fn scripts() -> &'static str {
    static JS: OnceLock<String> = OnceLock::new();
    JS.get_or_init(|| {
        let json = serde_json::to_string(presets()).expect("public themes");
        format!("const WinResPresets={json};\n{SCRIPTS}")
    })
}

const TIMEOUT: Duration = Duration::from_secs(2);
const HEADERS: &str = "Connection: close\r\nCache-Control: private, no-store\r\n\
X-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\n\
Referrer-Policy: no-referrer\r\nCross-Origin-Resource-Policy: same-origin\r\n\
Cross-Origin-Opener-Policy: same-origin\r\n\
Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; \
img-src 'self' blob:; font-src 'self'; manifest-src 'self'; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'\r\n";

// Only serve the two image slots used by Explore. A conflicting filename
// across presets must never silently select another theme's artwork.
fn artwork(path: &str) -> Option<&'static [u8]> {
    if path == "/icon.png" {
        return Some(crate::APP_ICON);
    }
    let name = path.strip_prefix('/')?;
    let mut matches = Skin::ALL
        .into_iter()
        .zip(presets())
        .filter(|(_, manifest)| {
            manifest["header"] == name || manifest["guide"]["portrait"] == name
        });
    let (skin, _) = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    pack::preset(skin).file(name)
}

pub(super) struct Http {
    pub ctx: Context,
    pub feed: Arc<Feed>,
    pub inspect: Feed,
    pub host: Option<String>,
    pub key: String,
}

impl Http {
    // Sleep until a connection arrives or the owner disables sharing.
    pub fn serve(self: Arc<Self>, listener: TcpListener, wait: ListenerWait) {
        let mut jobs = Vec::<JoinHandle<()>>::new();
        let mut window = Instant::now();
        let mut accepted = 0;
        while !self.feed.stopped.load(Ordering::Acquire) && wait.ready(&listener) {
            let (stream, peer) = match listener.accept() {
                Ok(pair) => pair,
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock
                            | io::ErrorKind::Interrupted
                            | io::ErrorKind::ConnectionAborted
                    ) =>
                {
                    continue;
                }
                Err(_) => return,
            };
            if window.elapsed() >= Duration::from_secs(1) {
                window = Instant::now();
                accepted = 0;
            }
            jobs.retain(|j| !j.is_finished());
            if !peer.ip().is_loopback() || jobs.len() >= CLIENTS || accepted >= REQUESTS_PER_SECOND
            {
                continue;
            }
            accepted += 1;
            let http = self.clone();
            if let Ok(job) = thread::Builder::new()
                .name("WinRes viewer request".into())
                .spawn(move || {
                    let _ = http.respond(stream);
                })
            {
                jobs.push(job);
            }
        }
    }

    fn respond(&self, mut stream: TcpStream) -> io::Result<()> {
        // Accepted sockets inherit the listener's event mask on Windows.
        // SAFETY: disable those notifications before switching to blocking I/O.
        if unsafe { WSAEventSelect(stream.as_raw_socket() as _, 0, 0) } != 0 {
            return Err(io::Error::other("Cannot configure viewer socket"));
        }
        stream.set_nonblocking(false)?;
        stream.set_nodelay(true)?;
        let end = Instant::now() + TIMEOUT;
        let mut buf = [0_u8; 8192];
        let mut len = 0;
        loop {
            stream.set_read_timeout(Some(left(end)?))?;
            let n = stream.read(&mut buf[len..])?;
            if n == 0 {
                return Ok(());
            }
            let from = len.saturating_sub(3);
            len += n;
            if buf[from..len].windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
            if len == buf.len() {
                return Ok(());
            }
        }
        if self.feed.stopped.load(Ordering::Acquire) {
            return Ok(());
        }
        let raw = std::str::from_utf8(&buf[..len]).unwrap_or_default();
        let mut extra = String::new();
        let mut payload = None;
        let mut response_feed = self.feed.as_ref();
        let empty = |status| (status, "text/plain", &[][..]);
        let (status, media, body): (_, _, &[u8]) = match self.route(raw) {
            Some("/") => (
                "200 OK",
                "text/html; charset=utf-8",
                include_bytes!("index.html"),
            ),
            Some("/viewer.css") => ("200 OK", "text/css", STYLES.as_bytes()),
            Some("/viewer.js") => ("200 OK", "text/javascript", scripts().as_bytes()),
            Some("/app.webmanifest") => (
                "200 OK",
                "application/manifest+json",
                include_bytes!("app.webmanifest"),
            ),
            Some("/pixel.ttf") => (
                "200 OK",
                "font/ttf",
                include_bytes!("../../assets/fonts/Jersey10-Regular.ttf"),
            ),
            Some("/font-license.txt") => (
                "200 OK",
                "text/plain; charset=utf-8",
                include_bytes!("../../assets/fonts/jersey10-OFL.txt"),
            ),
            Some(route @ ("/frame" | "/inspect")) => {
                let media = if route == "/inspect" {
                    response_feed = &self.inspect;
                    "application/json"
                } else {
                    "image/png"
                };
                match response_feed.request(&self.ctx) {
                    Reply::Bytes(permission, data, after) => {
                        // Round up so a fast loopback request doesn't land just
                        // before the deadline and download a duplicate frame.
                        let ms = after.as_micros().div_ceil(1000).max(100);
                        extra = format!("X-WinRes-After-Ms: {ms}\r\n");
                        payload = Some((permission, data));
                        let data = &payload.as_ref().unwrap().1;
                        let data = data.for_client(theme_revision(raw));
                        let mut bytes = data.raw.as_slice();
                        if route == "/inspect" {
                            extra.push_str("Vary: Accept-Encoding, X-WinRes-Theme\r\n");
                            if accepts_gzip(raw)
                                && let Some(compressed) = data.gzip()
                            {
                                extra.push_str("Content-Encoding: gzip\r\n");
                                bytes = compressed;
                            }
                        }
                        ("200 OK", media, bytes)
                    }
                    Reply::Private => empty("204 No Content"),
                    Reply::Waiting => empty("503 Service Unavailable"),
                }
            }
            Some(path) => match artwork(path) {
                Some(png) => ("200 OK", "image/png", png),
                None => empty("404 Not Found"),
            },
            None => empty("403 Forbidden"),
        };
        let end = Instant::now() + TIMEOUT;
        let header = if status == "204 No Content" {
            format!("HTTP/1.1 {status}\r\n{HEADERS}\r\n")
        } else {
            format!(
                "HTTP/1.1 {status}\r\n{HEADERS}{extra}Content-Type: {media}\r\nContent-Length: {}\r\n\r\n",
                body.len()
            )
        };
        for part in [header.as_bytes(), body] {
            let mut rest = part;
            while !rest.is_empty() {
                if self.feed.stopped.load(Ordering::Acquire)
                    || payload
                        .as_ref()
                        .is_some_and(|(permission, _)| !response_feed.allowed(*permission))
                {
                    return Ok(());
                }
                stream.set_write_timeout(Some(left(end)?))?;
                let n = stream.write(rest)?;
                if n == 0 {
                    return Ok(());
                }
                rest = &rest[n..];
            }
        }
        Ok(())
    }

    fn route<'a>(&self, raw: &'a str) -> Option<&'a str> {
        let mut lines = raw.strip_suffix("\r\n\r\n")?.split("\r\n");
        let (path, version) = lines.next()?.strip_prefix("GET ")?.split_once(' ')?;
        if !matches!(version, "HTTP/1.0" | "HTTP/1.1") || !path.starts_with('/') {
            return None;
        }
        let (mut host, mut origin, mut key) = (None, None, None);
        for line in lines {
            let (name, value) = line.split_once(':')?;
            if name.is_empty()
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                || value.bytes().any(|b| b.is_ascii_control() && b != b'\t')
            {
                return None;
            }
            let value = value.trim_matches([' ', '\t']);
            match name.to_ascii_lowercase().as_str() {
                "host" => {
                    host = Some(unique(host, value)?);
                }
                "origin" => {
                    origin = Some(unique(origin, value)?);
                }
                "x-winres-key" => {
                    key = Some(unique(key, value)?);
                }
                "transfer-encoding" | "upgrade" => return None,
                "content-length" if value != "0" => return None,
                "sec-fetch-site" if !matches!(value, "same-origin" | "none") && path != "/" => {
                    return None;
                }
                _ => (),
            }
        }
        let host = host?;
        let local = host.split_once(':').is_some_and(|(ip, port)| {
            matches!(ip, "127.0.0.1" | "localhost")
                && port.bytes().all(|b| b.is_ascii_digit())
                && port.parse::<u16>().is_ok_and(|p| p != 0)
        }) || matches!(host, "127.0.0.1" | "localhost");
        let public = self.host.as_deref();
        if !local && public != Some(host.strip_suffix(":443").unwrap_or(host)) {
            return None;
        }
        if let Some(origin) = origin
            && !(local && origin.strip_prefix("http://") == Some(host))
            && !(public.is_some() && origin.strip_prefix("https://") == public)
        {
            return None;
        }
        if matches!(path, "/frame" | "/inspect") && !self.authenticated(key?) {
            return None;
        }
        Some(path)
    }

    fn authenticated(&self, candidate: &str) -> bool {
        candidate.len() == self.key.len()
            && candidate
                .bytes()
                .zip(self.key.bytes())
                .fold(0u8, |d, (a, b)| d | (a ^ b))
                == 0
    }
}

fn unique<'a>(prior: Option<&str>, value: &'a str) -> Option<&'a str> {
    prior.is_none().then_some(value)
}

fn left(end: Instant) -> io::Result<Duration> {
    end.checked_duration_since(Instant::now())
        .ok_or(io::ErrorKind::TimedOut.into())
}

fn theme_revision(request: &str) -> Option<&str> {
    request.lines().skip(1).find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.eq_ignore_ascii_case("x-winres-theme")
            .then(|| value.trim())
    })
}

// Browsers normally offer bare tokens. Fall back to identity for
// unsupported or weighted preferences, including gzip;q=0.
fn accepts_gzip(request: &str) -> bool {
    request.lines().skip(1).any(|line| {
        line.split_once(':').is_some_and(|(name, value)| {
            name.eq_ignore_ascii_case("accept-encoding")
                && value
                    .split(',')
                    .any(|v| v.trim().eq_ignore_ascii_case("gzip"))
        })
    })
}
