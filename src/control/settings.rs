//! Typed, local-only settings. No paths, commands or credentials cross this channel.
use crate::archive::Mode;
use serde::{Deserialize, Serialize};

pub(super) const USAGE: &str = "WinRes · settings for the running app

  winres settings status [--json]
  winres settings configure [--view this-pc|swarm] [--interval-ms 500|1000|2000|5000]
      [--monitor swarm|always] [--recording off|load|processes]
      [--byte on|off] [--local-containers on|off] [--dry-run] [--json]

Run WinRes on this account. Use --dry-run to preview without saving or connecting.
--view changes the live dashboard for this session. Other choices are saved.
--monitor swarm monitors saved hosts in Swarm only. always includes This PC.
Switching to Swarm or choosing always may trigger SSH approval. Paused stays paused.
processes saves sampled names for seven days. off keeps existing history.
--local-containers controls only this PC's machine detail. The Containers tab
is independent. Use winres swarm containers for a saved remote machine.
For the read-only HTTP viewer, use winres viewer --help. All accept --private.";

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Operation {
    #[default]
    Status,
    Configure,
}
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum View {
    ThisPc,
    Swarm,
}
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Monitor {
    Swarm,
    Always,
}

#[derive(Serialize, Deserialize, Clone, Copy, Default, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub settings: Operation,
    pub view: Option<View>,
    pub interval_ms: Option<u64>,
    pub monitor: Option<Monitor>,
    pub recording: Option<Mode>,
    pub byte: Option<bool>,
    pub local_containers: Option<bool>,
    pub dry_run: bool,
}
impl Request {
    pub fn persists(&self) -> bool {
        self.interval_ms.is_some()
            || self.monitor.is_some()
            || self.recording.is_some()
            || self.byte.is_some()
            || self.local_containers.is_some()
    }
    pub fn validate(&self) -> Result<(), &'static str> {
        let edit = self.persists() || self.view.is_some();
        match self.settings {
            Operation::Status if edit || self.dry_run => {
                return Err("Use settings configure to change a setting.");
            }
            Operation::Configure if !edit => {
                return Err("Choose at least one setting. Run winres settings --help.");
            }
            _ => (),
        }
        if self
            .interval_ms
            .is_some_and(|v| !crate::ui::CADENCES.contains(&v))
        {
            return Err(INTERVAL);
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status {
    pub view: View,
    pub interval_ms: u64,
    pub monitor: Monitor,
    pub recording: Mode,
    pub byte: bool,
    pub local_containers: bool,
    pub paused: bool,
    pub changed: bool,
    pub would_change: bool,
    pub dry_run: bool,
}

const INTERVAL: &str = "Choose --interval-ms 500, 1000, 2000 or 5000.";
pub(crate) fn toggle(value: Option<&str>) -> Result<bool, &'static str> {
    match value {
        Some("on") => Ok(true),
        Some("off") => Ok(false),
        _ => Err("Choose on or off."),
    }
}

pub(super) fn parse(args: &[String]) -> Result<Request, &'static str> {
    let mut req = Request::default();
    let mut args = args.iter().map(String::as_str).peekable();
    match args.peek().copied() {
        Some("configure") => {
            req.settings = Operation::Configure;
            args.next();
        }
        Some("status") => {
            args.next();
        }
        _ => (),
    }
    while let Some(flag) = args.next() {
        match flag {
            "--json" | "--private" => (),
            "--dry-run" if !req.dry_run => req.dry_run = true,
            "--interval-ms" if req.interval_ms.is_none() => {
                req.interval_ms = Some(args.next().and_then(|s| s.parse().ok()).ok_or(INTERVAL)?);
            }
            "--recording" if req.recording.is_none() => {
                req.recording = Some(
                    args.next()
                        .and_then(Mode::parse)
                        .ok_or("Choose --recording off, load or processes.")?,
                );
            }
            "--view" if req.view.is_none() => {
                req.view = Some(match args.next() {
                    Some("this-pc") => View::ThisPc,
                    Some("swarm") => View::Swarm,
                    _ => return Err("Choose --view this-pc or swarm."),
                });
            }
            "--monitor" if req.monitor.is_none() => {
                req.monitor = Some(match args.next() {
                    Some("swarm") => Monitor::Swarm,
                    Some("always") => Monitor::Always,
                    _ => return Err("Choose --monitor swarm or always."),
                });
            }
            "--byte" if req.byte.is_none() => req.byte = Some(toggle(args.next())?),
            "--local-containers" if req.local_containers.is_none() => {
                req.local_containers = Some(toggle(args.next())?);
            }
            _ => return Err("Unexpected settings option. Run winres settings --help."),
        }
    }
    req.validate()?;
    Ok(req)
}

pub(super) fn format(req: &Request, state: &Status, json: bool) -> String {
    if json {
        let mut reply = serde_json::json!(state);
        reply["schema_version"] = 1.into();
        reply["command"] = serde_json::json!(req.settings);
        return reply.to_string();
    }
    let view = match state.view {
        View::ThisPc => "This PC",
        View::Swarm => "Swarm",
    };
    let monitor = if state.monitor == Monitor::Always {
        "while open"
    } else {
        "Swarm only"
    };
    let yes = |on| if on { "on" } else { "off" };
    let prefix = if state.dry_run {
        "Preview only · "
    } else {
        ""
    };
    let paused = if state.paused { " · paused" } else { "" };
    format!(
        "{prefix}{view}{paused} · {} ms · monitor {monitor} · recording {} · Byte {} · local container detail {}",
        state.interval_ms,
        state.recording.label(),
        yes(state.byte),
        yes(state.local_containers)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn read(input: &str) -> Result<Request, &'static str> {
        parse(
            &input
                .split_whitespace()
                .map(str::to_owned)
                .collect::<Vec<_>>(),
        )
    }
    #[test]
    fn only_explicit_bounded_updates_can_be_applied() {
        assert_eq!(read("--private --json").unwrap(), Request::default());
        let req = read("configure --interval-ms 5000 --byte on --view swarm --monitor always --recording load --local-containers off --dry-run --json").unwrap();
        assert!(req.dry_run && req.persists());
        assert_eq!(req.monitor, Some(Monitor::Always));
        assert_eq!(req.recording, Some(Mode::Load));
        assert_eq!(req.local_containers, Some(false));
        assert!(!read("configure --view this-pc").unwrap().persists());
        for bad in [
            "configure",
            "status --view swarm",
            "status --dry-run",
            "configure --interval-ms 1",
            "configure --byte yes",
            "configure --monitor automatic",
            "configure --recording all",
            "configure --view swarm --view this-pc",
            "configure --local-containers",
            "configure --port 8080",
        ] {
            assert!(read(bad).is_err(), "{bad}");
        }
    }
}
