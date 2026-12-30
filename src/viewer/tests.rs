//! Synthetic frames and the process's own ephemeral loopback socket only.
use super::*;
use egui::{
    Color32, ColorImage, RawInput, Rect, ScreenshotCallback, ViewportCommand, ViewportId, pos2,
    vec2,
};
use std::{io::Write, net::TcpStream};

fn call(port: u16, request: &str) -> Vec<u8> {
    let mut client = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(4)))
        .unwrap();
    client.write_all(request.as_bytes()).unwrap();
    let mut reply = Vec::new();
    client.read_to_end(&mut reply).unwrap();
    reply
}

fn request(server: &Server) -> String {
    format!(
        "GET /frame HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-WinRes-Key: {}\r\n\r\n",
        server.port(),
        server.http.key
    )
}

fn refresh(server: &mut Server, allowed: bool) -> Option<ScreenshotCallback> {
    let mut raw = RawInput {
        screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(980., 700.))),
        ..Default::default()
    };
    raw.viewports.entry(ViewportId::ROOT).or_default().occluded = Some(true);
    let ctx = server.http.ctx.clone();
    ctx.run_ui(raw.clone(), |_| {}).textures_delta.clear();
    let out = ctx.run_logic(&raw, |ctx| {
        for _ in 0..2 {
            server.refresh(ctx, allowed, Duration::from_secs(5));
        }
    });
    let mut callbacks = out
        .viewport_commands
        .values()
        .flatten()
        .filter_map(|c| match c {
            ViewportCommand::Screenshot(cb) => Some(cb.clone()),
            _ => None,
        });
    let result = callbacks.next();
    assert!(callbacks.next().is_none());
    result
}

fn pending(server: &mut Server) -> (JoinHandle<Vec<u8>>, ScreenshotCallback) {
    let text = request(server);
    let port = server.port();
    let client = thread::spawn(move || call(port, &text));
    let end = Instant::now() + Duration::from_secs(2);
    loop {
        if let Some(cb) = refresh(server, true) {
            return (client, cb);
        }
        assert!(Instant::now() < end, "no screenshot requested");
        thread::sleep(Duration::from_millis(2));
    }
}

fn image(color: Color32) -> Arc<ColorImage> {
    Arc::new(ColorImage::filled([9, 7], color))
}

#[test]
fn one_public_hostname_and_no_wildcards_urls_or_ports() {
    for name in ["viewer.example.com", "metrics-2.lab.private", "v.test"] {
        assert!(valid_host(name));
    }
    for name in [
        "",
        "localhost",
        "127.0.0.1",
        "[::1]",
        "user@v.test",
        "V.test",
        "v.test:443",
        "*.test",
        "a..test",
        "foo-.test",
        ".test",
        "-f.test",
        "a.test.",
        "a.test\r\nb",
        "v.test/",
        "https://v.test",
        "bad_01.test",
        &format!("{}.test", "a".repeat(64)),
    ] {
        assert!(!valid_host(name), "{name}");
        assert!(Server::start(0, Context::default(), Some(name)).is_err());
    }
}

fn viewer_presets() -> Vec<serde_json::Value> {
    let header = http::scripts().split_once(";\n").unwrap().0;
    serde_json::from_str(header.strip_prefix("const WinResPresets=").unwrap()).unwrap()
}

#[test]
fn explore_colors_and_portraits_match_the_native_guide() {
    use crate::ui::Skin;
    let presets = viewer_presets();
    let mut public = std::collections::HashSet::from(["icon.png".to_owned()]);
    assert_eq!(presets.len(), Skin::ALL.len());
    for (skin, manifest) in Skin::ALL.into_iter().zip(presets) {
        assert_eq!(manifest["id"], skin.key());
        assert_eq!(manifest["guide"]["name"], skin.guide().name());
        assert_eq!(manifest["guide"]["role"], skin.guide().role());
        assert_eq!(
            manifest["graphs"],
            serde_json::to_value(skin.design().graphs).unwrap()
        );
        assert_eq!(
            manifest["colors"],
            serde_json::json!(skin.palette().hex_colors())
        );
        for slot in [&manifest["guide"]["portrait"], &manifest["header"]] {
            if let Some(name) = slot.as_str() {
                assert!(
                    public.insert(name.to_owned()),
                    "duplicate public asset {name}"
                );
                assert!(crate::ui::theme::pack::preset(skin).file(name).is_some());
            }
        }
    }
}

#[test]
fn static_shell_and_invalid_requests_never_start_capture() {
    use crate::ui::{Skin, theme::pack};
    let mut server = Server::start(0, Context::default(), None).unwrap();
    let port = server.port();
    assert!(server.running());
    assert!(Server::start(port, Context::default(), None).is_err());
    assert!(
        server
            .link()
            .starts_with(&format!("http://127.0.0.1:{port}/#"))
    );
    assert_eq!(server.http.key.len(), 64);
    assert!(refresh(&mut server, true).is_none());
    // The pack tests check decoded sizes. Verify the exact file over HTTP.
    let check_png = |name: &str, bytes: &[u8]| {
        let reply = call(
            port,
            &format!("GET /{name} HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n"),
        );
        assert!(reply.starts_with(b"HTTP/1.1 200 OK"), "{name}");
        let start = reply.windows(4).position(|s| s == b"\r\n\r\n").unwrap() + 4;
        assert_eq!(&reply[start..], bytes, "{name}");
    };
    check_png("icon.png", crate::APP_ICON);
    for (skin, manifest) in Skin::ALL.into_iter().zip(viewer_presets()) {
        let pack = pack::preset(skin);
        for slot in [&manifest["guide"]["portrait"], &manifest["header"]] {
            if let Some(name) = slot.as_str() {
                check_png(name, pack.file(name).unwrap());
            }
        }
    }
    for path in [
        "/",
        "/viewer.js",
        "/viewer.css",
        "/app.webmanifest",
        "/font-license.txt",
    ] {
        let reply = call(
            port,
            &format!("GET {path} HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n"),
        );
        let s = String::from_utf8(reply).unwrap();
        assert!(s.starts_with("HTTP/1.1 200 OK"));
        for required in [
            "Cache-Control: private, no-store",
            "frame-ancestors 'none'",
            "Referrer-Policy: no-referrer",
            "connect-src 'self'",
        ] {
            assert!(s.contains(required));
        }
        assert!(!s.contains(&server.http.key) && !s.contains("Access-Control-Allow-Origin"));
    }
    for query in [
        "GET /frame HTTP/1.1\r\nHost: localhost\r\n\r\n".to_owned(),
        request(&server).replace("GET ", "POST "),
        request(&server).replace("GET ", "OPTIONS "),
        request(&server).replace("127.0.0.1", "elsewhere.example"),
        request(&server).replace("Host:", "Host: localhost\r\nHost:"),
        request(&server).replace("Host:", "Origin: https://example.com\r\nHost:"),
        request(&server).replace("Host:", "Transfer-Encoding: chunked\r\nHost:"),
        request(&server).replace("Host:", "Sec-Fetch-Site: cross-site\r\nHost:"),
        request(&server).replace(&server.http.key, &"f".repeat(64)),
    ] {
        assert!(call(port, &query).starts_with(b"HTTP/1.1 403 Forbidden"));
    }
    for path in [
        "/frame?key=x",
        "/swarm",
        "/settings",
        "/events",
        "/theme.json",
        "/mark.png",
        "/lumi.png",
        "/header.png",
        "/../byte.png",
    ] {
        assert!(call(port, &request(&server).replace("/frame", path)).starts_with(b"HTTP/1.1 404"));
    }
    assert!(!server.watching());
    assert!(refresh(&mut server, true).is_none());
}

#[test]
fn optional_https_origin_is_exact_even_behind_a_proxy() {
    let server = Server::start(0, Context::default(), Some("metrics.example.com")).unwrap();
    assert!(server.link().starts_with("https://metrics.example.com/#"));
    let cmd = |host: &str, origin: &str| {
        let text = format!(
            "GET /frame HTTP/1.0\r\nHost: {host}\r\nOrigin: {origin}\r\nX-WinRes-Key: {}\r\n\r\n",
            server.http.key
        );
        call(server.port(), &text)
    };
    for (host, origin) in [
        ("metrics.example.com", "https://metrics.example.com"),
        ("metrics.example.com:443", "https://metrics.example.com"),
        ("127.0.0.1:8100", "https://metrics.example.com"),
        ("localhost:4211", "http://localhost:4211"),
    ] {
        assert!(cmd(host, origin).starts_with(b"HTTP/1.1 204"));
    }
    for (host, origin) in [
        ("metrics.example.com", "http://metrics.example.com"),
        ("metrics.example.com:8443", "https://metrics.example.com"),
        ("localhost:8000", "https://metrics.example.com.other"),
        ("metrics.example.com", "http://localhost"),
        ("other.example.com", "https://metrics.example.com"),
    ] {
        assert!(cmd(host, origin).starts_with(b"HTTP/1.1 403"));
    }
}

#[test]
fn clients_share_one_request_and_private_views_revoke_all_pixels() {
    let mut server = Server::start(0, Context::default(), None).unwrap();
    assert!(refresh(&mut server, true).is_none());
    let (client, callback) = pending(&mut server);
    assert!(server.watching());
    let port = server.port();
    let query = request(&server);
    let second = thread::spawn(move || call(port, &query));
    assert!(refresh(&mut server, true).is_none());
    let input = image(Color32::GREEN);
    callback.complete(input.clone());
    let reply = client.join().unwrap();
    assert!(reply.starts_with(b"HTTP/1.1 200 OK"));
    let png = frame::encode(&input).unwrap();
    assert!(reply.ends_with(&png));
    assert!(second.join().unwrap().ends_with(&png));
    assert!(call(server.port(), &request(&server)).ends_with(&png));
    assert!(refresh(&mut server, true).is_none());
    assert!(refresh(&mut server, false).is_none());
    assert!(!server.watching());
    let paused = String::from_utf8(call(server.port(), &request(&server))).unwrap();
    assert!(paused.starts_with("HTTP/1.1 204"));
    assert!(paused.ends_with("\r\n\r\n"));
    assert!(!paused.contains("Content-Length:") && !paused.contains("Content-Type:"));
    refresh(&mut server, true);
    let (client, callback) = pending(&mut server);
    refresh(&mut server, false);
    refresh(&mut server, true);
    callback.complete(input);
    assert!(client.join().unwrap().starts_with(b"HTTP/1.1 204"));
    let (client, callback) = pending(&mut server);
    callback.complete(image(Color32::RED));
    let next = client.join().unwrap();
    assert!(next.starts_with(b"HTTP/1.1 200 OK") && !next.ends_with(&png));
}

#[test]
fn stopping_revokes_pending_requests_without_waiting_for_slow_clients() {
    let mut server = Server::start(0, Context::default(), None).unwrap();
    refresh(&mut server, true);
    let port = server.port();
    let (client, cb) = pending(&mut server);
    let key = server.http.key.clone();
    let _slow = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    drop(server);
    cb.complete(image(Color32::WHITE));
    assert!(!client.join().unwrap().starts_with(b"HTTP/1.1 200"));
    let end = Instant::now() + Duration::from_secs(1);
    let next = loop {
        if let Ok(s) = Server::start(port, Context::default(), None) {
            break s;
        }
        assert!(Instant::now() < end, "listener stayed bound");
        thread::sleep(Duration::from_millis(5));
    };
    assert_ne!(key, next.http.key);
    assert!(call(port, &request(&next).replace(&next.http.key, &key)).starts_with(b"HTTP/1.1 403"));
}

#[test]
fn frame_size_and_retina_decimation_are_bounded() {
    assert!(frame::fits([6016, 3384]));
    assert!(!frame::fits([8192, 8192]));
    assert!(!frame::fits([usize::MAX, usize::MAX]));
    assert!(!frame::fits([0, 200]));
    let image = ColorImage::filled([2559, 131], Color32::LIGHT_BLUE);
    let data = frame::encode(&image).unwrap();
    let reader = png::Decoder::new(std::io::Cursor::new(&data))
        .read_info()
        .unwrap();
    assert_eq!(reader.info().size(), (1280, 66));
}

#[test]
#[ignore = "measure PNG work on a high-DPI simulated dashboard"]
fn measure_viewer_frames() {
    use std::fs::File;
    use std::io::BufReader;
    let file = File::open("docs/SwarmOverview.png").unwrap();
    let mut png = png::Decoder::new(BufReader::new(file)).read_info().unwrap();
    let mut bytes = vec![0; png.output_buffer_size().unwrap()];
    let info = png.next_frame(&mut bytes).unwrap();
    let resolution = [info.width as usize, info.height as usize];
    let image = match info.color_type {
        png::ColorType::Rgb => ColorImage::from_rgb(resolution, &bytes),
        png::ColorType::Rgba => ColorImage::from_rgba_unmultiplied(resolution, &bytes),
        _ => panic!("expected an RGB or RGBA screenshot"),
    };
    let mut times = Vec::new();
    let mut size = 0;
    for _ in 0..11 {
        let start = Instant::now();
        size = frame::encode(&image).unwrap().len();
        times.push(start.elapsed());
    }
    times.sort_unstable();
    eprintln!(
        "Viewer {:?} · {} bytes · median {:?} · p90 {:?}",
        image.resolution(),
        size,
        times[5],
        times[9]
    );
}

#[test]
fn dashboard_is_demand_driven_shared_and_revoked_independently_of_gpu_capture() {
    let mut server = Server::start(0, Context::default(), None).unwrap();
    let port = server.port();
    let req = request(&server).replace("/frame", "/inspect");
    assert!(refresh(&mut server, true).is_none());
    assert!(call(port, &req.replace(&server.http.key, "")).starts_with(b"HTTP/1.1 403"));
    assert!(!server.watching());
    server.provide_dashboard(|| panic!("idle viewer serialized activity"));
    let query = req.clone();
    let client = thread::spawn(move || call(port, &query));
    let end = Instant::now() + Duration::from_secs(2);
    while !server.exploring() {
        assert!(Instant::now() < end);
        thread::sleep(Duration::from_millis(2));
    }
    assert!(refresh(&mut server, true).is_none());
    assert!(!server.http.feed.watching());
    let sample = format!(
        r#"{{"scope":"local","points":[{}]}}"#,
        "[100,45,29],".repeat(800).trim_end_matches(',')
    );
    let sample = sample.as_bytes();
    server.provide_dashboard(|| Some((sample.to_vec(), crate::ui::Skin::Night.design())));
    let reply = client.join().unwrap();
    assert!(reply.starts_with(b"HTTP/1.1 200 OK"));
    assert!(String::from_utf8_lossy(&reply).contains("Content-Type: application/json\r\n"));
    assert!(reply.ends_with(sample));
    assert!(call(port, &req).ends_with(sample));
    let encoded = call(
        port,
        &req.replace("Host:", "Accept-Encoding: deflate, gzip, br\r\nHost:"),
    );
    let body = encoded.windows(4).position(|b| b == b"\r\n\r\n").unwrap() + 4;
    assert!(String::from_utf8_lossy(&encoded[..body]).contains("Content-Encoding: gzip"));
    let mut plain = Vec::new();
    flate2::read::GzDecoder::new(&encoded[body..])
        .read_to_end(&mut plain)
        .unwrap();
    assert_eq!(plain, sample);
    assert!(
        call(
            port,
            &req.replace("Host:", "Accept-Encoding: gzip;q=0\r\nHost:")
        )
        .ends_with(sample)
    );
    server.provide_dashboard(|| panic!("rebuilt the same sample"));
    assert!(refresh(&mut server, false).is_none());
    assert!(!server.watching());
    let redacted = call(port, &req);
    assert!(redacted.starts_with(b"HTTP/1.1 204"));
    assert!(redacted.ends_with(b"\r\n\r\n"));
    assert!(refresh(&mut server, true).is_none());
    let client = thread::spawn(move || call(port, &req));
    let end = Instant::now() + Duration::from_secs(2);
    while !server.exploring() {
        assert!(
            !client.is_finished(),
            "reused stale dashboard after privacy changed"
        );
        assert!(Instant::now() < end);
        thread::sleep(Duration::from_millis(2));
    }
    refresh(&mut server, false);
    server.provide_dashboard(|| panic!("delivered dashboard from a private view"));
    assert!(client.join().unwrap().starts_with(b"HTTP/1.1 204"));
}

#[test]
fn local_theme_art_is_bounded_authenticated_and_only_sent_when_new() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/theme-packs/aurora");
    let theme = Arc::new(crate::ui::theme::pack::Source::open(&root).unwrap().design);
    let revision = theme.local_revision().unwrap();
    let mut server = Server::start(0, Context::default(), None).unwrap();
    let port = server.port();
    let req = request(&server).replace("/frame", "/inspect");
    refresh(&mut server, true);
    let query = req.clone();
    let client = thread::spawn(move || call(port, &query));
    let end = Instant::now() + Duration::from_secs(2);
    while !server.exploring() {
        assert!(Instant::now() < end);
        thread::sleep(Duration::from_millis(2));
    }
    let sample = serde_json::json!({"theme":"night", "theme_revision":revision}).to_string();
    server.provide_dashboard(|| Some((sample.as_bytes().to_vec(), theme)));
    let first = client.join().unwrap();
    assert!(first.starts_with(b"HTTP/1.1 200 OK"));
    let text = std::str::from_utf8(&first)
        .unwrap()
        .split_once("\r\n\r\n")
        .unwrap()
        .1;
    assert!(text.len() < 1024 * 1024);
    assert!(!text.contains(".png") && !text.contains("aurora") && !text.contains("WinRes/Themes"));
    let response: serde_json::Value = serde_json::from_str(text).unwrap();
    let appearance = &response["appearance"];
    assert_eq!(appearance["graphs"], "levels");
    assert_eq!(appearance["guide"]["name"], "Lumi");
    assert_eq!(appearance["guide"]["voice"], "vega");
    assert_eq!(appearance["colors"]["accent"], "#53f9c2");
    for (key, size) in [("header", [400, 52]), ("portrait", [160, 56])] {
        let png: Vec<u8> = serde_json::from_value(appearance[key].clone()).unwrap();
        let icon = eframe::icon_data::from_png_bytes(&png).unwrap();
        assert_eq!([icon.width, icon.height], size);
    }
    let cached = req.replace("Host:", &format!("X-WinRes-Theme: {revision}\r\nHost:"));
    assert!(call(port, &cached).ends_with(sample.as_bytes()));
    assert!(call(port, &req.replace(&server.http.key, "")).starts_with(b"HTTP/1.1 403"));
    assert!(call(port, &req.replace("/inspect", "/lumi.png")).starts_with(b"HTTP/1.1 404"));
    refresh(&mut server, false);
    let paused = call(port, &req);
    assert!(paused.starts_with(b"HTTP/1.1 204") && paused.ends_with(b"\r\n\r\n"));
}

#[test]
fn two_page_loads_can_fetch_their_assets_while_live_feeds_wait() {
    let mut server = Server::start(0, Context::default(), None).unwrap();
    refresh(&mut server, true);
    let port = server.port();
    let pending: Vec<_> = ["/inspect", "/frame"]
        .into_iter()
        .map(|path| {
            let text = request(&server).replace("/frame", path);
            thread::spawn(move || call(port, &text))
        })
        .collect();
    let deadline = Instant::now() + Duration::from_secs(2);
    while !server.exploring() || !server.http.feed.watching() {
        assert!(
            Instant::now() < deadline,
            "waiting for the two live requests"
        );
        thread::sleep(Duration::from_millis(1));
    }
    // Open both sets before reading the first response, as can happen
    // when a private proxy forwards multiple browser requests together.
    let assets = [
        "/",
        "/viewer.css",
        "/viewer.js",
        "/app.webmanifest",
        "/icon.png",
        "/byte.png",
        "/skyline.png",
        "/pixel.ttf",
    ];
    let mut clients: Vec<_> = assets
        .iter()
        .chain(&assets)
        .map(|path| {
            let socket = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            (path, socket)
        })
        .collect();
    for (path, client) in &mut clients {
        write!(
            client,
            "GET {path} HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n"
        )
        .unwrap();
    }
    for (path, mut client) in clients {
        let mut response = Vec::new();
        client.read_to_end(&mut response).unwrap();
        assert!(response.starts_with(b"HTTP/1.1 200 OK"), "{path}");
        if *path == "/viewer.js" {
            let script = std::str::from_utf8(&response).unwrap();
            assert!(script.contains("const WinResCharts") && script.contains("const inspector"));
        }
    }
    refresh(&mut server, false);
    for pending in pending {
        assert!(pending.join().unwrap().starts_with(b"HTTP/1.1 204"));
    }
}
