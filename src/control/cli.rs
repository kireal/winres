use super::{Action, Command, Reply, Request, Status, directory, exchange, settings};
use serde_json::json;
use std::io::{self, Write};

const USAGE: &str = "WinRes · read-only web viewer

  winres viewer status [--json] [--private]
  winres viewer configure [--port N] [--https-host NAME | --local-only]
  winres viewer enable [--port N] [--https-host NAME | --local-only]
  winres viewer disable
  winres viewer copy-link

Run WinRes first. Controls use a local named pipe restricted to this Windows account.
All commands accept --json and --private. The key is never printed.
The viewer binds to 127.0.0.1 only. Choose port 1024–65535 (default 8787).
--https-host accepts one existing private proxy hostname. --local-only
clears it. Neither option configures a proxy or opens a network interface.
Disable before changing an active viewer. Quit or disable revokes the link.
copy-link replaces this PC's clipboard with the private viewing link.";

pub(super) fn parse(args: &[String]) -> Result<Request, &'static str> {
    let mut args = args.iter().map(String::as_str).peekable();
    let action = match args.peek().copied() {
        Some("enable") => Action::Enable,
        Some("disable") => Action::Disable,
        Some("configure") => Action::Configure,
        Some("copy-link") => Action::CopyLink,
        Some("status") | None => Action::Status,
        Some(s) if s.starts_with('-') => Action::Status,
        _ => return Err("Unknown viewer command. Run winres viewer --help."),
    };
    if args.peek().is_some_and(|s| !s.starts_with('-')) {
        args.next();
    }
    let mut req = Request {
        action,
        port: None,
        https_host: None,
    };
    while let Some(flag) = args.next() {
        match flag {
            "--json" | "--private" => (),
            "--port" if req.port.is_none() => {
                req.port = Some(
                    args.next()
                        .and_then(|s| s.parse().ok())
                        .ok_or("Choose a port from 1024 to 65535.")?,
                )
            }
            "--https-host" if req.https_host.is_none() => {
                req.https_host = Some(
                    args.next()
                        .filter(|s| !s.is_empty())
                        .ok_or("Specify a private HTTPS hostname.")?
                        .to_ascii_lowercase(),
                )
            }
            "--local-only" if req.https_host.is_none() => req.https_host = Some(String::new()),
            _ => return Err("Unexpected viewer option. Run winres viewer --help."),
        }
    }
    req.validate()?;
    Ok(req)
}

fn format_status(req: &Request, mut status: Status, json: bool, private: bool) -> String {
    if private {
        status.https_host = None;
    }
    if json {
        let mut result = json!(status);
        result["schema_version"] = json!(1);
        result["command"] = json!(req.action);
        return result.to_string();
    }
    let state = if !status.enabled {
        "off"
    } else if status.private_view {
        "on · private screen"
    } else if status.watching {
        "on · viewing"
    } else {
        "on · ready"
    };
    let mut line = format!("Viewer {state} · 127.0.0.1:{}", status.port);
    if let Some(host) = status.https_host {
        line.push_str(&format!(" · https://{host}"));
    }
    if req.action == Action::CopyLink {
        line.push_str("\nSent the private link to the Windows clipboard.");
    }
    line
}

pub fn command() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    let domain = args.next()?;
    let domain = match domain.to_str()? {
        s @ ("viewer" | "http" | "settings" | "theme") => s,
        _ => return None,
    };
    let args = args
        .map(|v| v.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    // A bare "help" can also be a folder name or a theme argument.
    if args.first().is_some_and(|a| a == "help")
        || args.iter().any(|a| matches!(a.as_str(), "--help" | "-h"))
    {
        println!(
            "{}",
            match domain {
                "theme" => super::theme::USAGE,
                "settings" => settings::USAGE,
                _ => USAGE,
            }
        );
        return Some(0);
    }
    let json = args.iter().any(|a| a == "--json");
    let private = args.iter().any(|a| a == "--private");
    let outcome = if domain == "theme" {
        super::theme::run(&args, json)
    } else {
        live(&args, domain == "settings", json, private)
    };
    let mut out = io::stdout().lock();
    Some(match outcome {
        Ok(s) => {
            let _ = writeln!(out, "{s}");
            0
        }
        Err((code, e)) => {
            if json {
                let _ = writeln!(
                    out,
                    "{}",
                    json!({"schema_version":1,"error":e,"exit_code":code})
                );
            } else {
                let _ = writeln!(io::stderr(), "{e}");
            }
            code
        }
    })
}

fn live(args: &[String], app: bool, json: bool, private: bool) -> Result<String, (i32, String)> {
    let request = if app {
        settings::parse(args).map(Command::Settings)
    } else {
        parse(args).map(Command::Viewer)
    };
    request.map_err(|e| (1, e.to_owned())).and_then(|req| {
        let unavailable = if app {
            "Cannot confirm settings. Open this version of WinRes on this account and check winres settings status."
        } else {
            "Cannot confirm viewer state. Open WinRes on this account and check winres viewer status."
        };
        let answer = directory()
            .and_then(|dir| exchange(&dir, &req))
            .map_err(|_| (3, unavailable.to_owned()))?
            .map_err(|e| (2, e))?;
        match (req, answer) {
            (Command::Viewer(r), Reply::Viewer(v)) => Ok(format_status(&r, v, json, private)),
            (Command::Settings(r), Reply::Settings(v)) => Ok(settings::format(&r, &v, json)),
            _ => Err((3, unavailable.to_owned())),
        }
    })
}
