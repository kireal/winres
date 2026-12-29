//! Explicit edits of the same validated host list the app uses. No SSH or SQLite.
use super::{Host, MAX_HOSTS, Source, location, read, write};
use serde_json::json;
use std::{fmt::Write, path::Path};

struct Request {
    action: &'static str,
    target: Option<Host>,
    source: Option<Source>,
    containers: Option<bool>,
    dry_run: bool,
    private: bool,
    json: bool,
}

impl Request {
    fn parse(args: &[String]) -> Result<Self, &'static str> {
        let mut args = args.iter().map(String::as_str);
        let action = match args.next() {
            Some("hosts") => "hosts",
            Some("add") => "add",
            Some("remove") => "remove",
            Some("containers") => "containers",
            _ => return Err("Unknown host command."),
        };
        let mut address = None;
        let mut label = None;
        let mut source = None;
        let mut containers = None;
        let (mut private, mut json, mut dry_run) = (false, false, false);
        while let Some(flag) = args.next() {
            match flag {
                "--private" => private = true,
                "--json" => json = true,
                "--dry-run" if action != "hosts" => dry_run = true,
                "--state" if action == "containers" && containers.is_none() => {
                    containers = Some(crate::control::settings::toggle(args.next())?);
                }
                "--label" if action == "add" && label.is_none() => {
                    label = Some(
                        args.next()
                            .filter(|s| !s.starts_with("--") && !s.trim().is_empty())
                            .ok_or("Give --label a display name.")?,
                    );
                }
                "--source" if action != "hosts" && source.is_none() => {
                    source = Some(match args.next() {
                        // Resolve and reserve report the saved login as ssh.
                        Some("auto" | "ssh") => Source::Auto,
                        Some("windows-wsl") => Source::WindowsWsl,
                        _ => return Err("Choose --source auto or --source windows-wsl."),
                    });
                }
                value if !value.starts_with('-') && address.is_none() && action != "hosts" => {
                    address = Some(value)
                }
                _ => return Err("Unexpected argument. Run winres swarm --help."),
            }
        }
        if action == "containers" && containers.is_none() {
            return Err(
                "Choose --state on or off. Use winres swarm hosts to check existing settings.",
            );
        }
        let target = if action == "hosts" {
            None
        } else {
            let mut h = Host::new(
                address.ok_or("Specify one saved SSH target.")?,
                label.unwrap_or(""),
            )?;
            h.source = source.unwrap_or_default();
            Some(h)
        };
        Ok(Self {
            action,
            target,
            source,
            containers,
            dry_run,
            private,
            json,
        })
    }

    fn apply(&self, hosts: &mut Vec<Host>) -> Result<(), &'static str> {
        let Some(target) = self.target.as_ref() else {
            return Ok(());
        };
        if self.action == "add" {
            if let Some(existing) = hosts.iter().find(|h| h.duplicate_of(target)) {
                if existing.address() == target.address()
                    && (target.label().is_empty() || target.label() == existing.label())
                {
                    return Ok(());
                }
                return Err("That destination and source are already saved. Edit it in WinRes.");
            }
            if hosts.len() >= MAX_HOSTS {
                return Err("Swarm already has 12 remote hosts.");
            }
            hosts.push(target.clone());
        } else {
            // Never remove a different login or a coincidentally matching label.
            let mut matches = hosts.iter().enumerate().filter(|(_, h)| {
                h.address() == target.address() && self.source.is_none_or(|s| s == h.source)
            });
            let first = matches.next().map(|(i, _)| i);
            if matches.next().is_some() {
                return Err(
                    "That address has two sources. Choose --source auto or --source windows-wsl.",
                );
            }
            if let Some(on) = self.containers {
                let i = first.ok_or("Choose a saved SSH address. Check winres swarm hosts.")?;
                hosts[i].containers = on;
            } else if let Some(i) = first {
                hosts.remove(i);
            }
        }
        Ok(())
    }

    fn output(&self, hosts: &[Host], difference: bool) -> String {
        let mut plain = String::new();
        if self.action != "hosts" {
            let action = if !difference {
                "No change."
            } else if self.dry_run {
                "Preview only. The list would change."
            } else {
                "Saved. WinRes will pick up the change while running."
            };
            let _ = writeln!(plain, "{action}");
        }
        let mut entries = Vec::new();
        for (i, h) in hosts.iter().enumerate() {
            let source = if h.source == Source::WindowsWsl {
                "windows-wsl"
            } else {
                "auto"
            };
            let nested = h.nested_in(hosts.iter());
            let name = if self.private {
                // Host N is the archive ID in every history query.
                format!("Saved host {}", i + 1)
            } else {
                h.name().to_string()
            };
            if self.json {
                let mut item =
                    json!({"name":name,"source":source,"nested":nested,"containers":h.containers});
                if !self.private {
                    item["address"] = json!(h.address());
                    item["label"] = json!(h.label());
                }
                entries.push(item);
            } else {
                let address = if self.private { "" } else { h.address() };
                let scope = if nested { " (nested)" } else { "" };
                let detail = if h.containers { "on" } else { "off" };
                let _ = writeln!(
                    plain,
                    "{name}\t{address}\t{source}{scope}\tcontainers {detail}"
                );
            }
        }
        if self.json {
            json!({"schema_version":1, "command":self.action, "dry_run":self.dry_run,
                "changed":difference && !self.dry_run, "would_change":difference,
                "hosts":entries})
            .to_string()
        } else {
            if hosts.is_empty() {
                plain.push_str("No saved remote hosts.");
            }
            plain.trim_end().into()
        }
    }
}

fn run(args: &[String], path: Option<&Path>) -> Result<String, (i32, &'static str)> {
    let request = Request::parse(args).map_err(|e| (1, e))?;
    let path = path.ok_or((3, "Cannot locate the WinRes settings folder."))?;
    let prior = read(path).map_err(|e| (3, e))?;
    let mut hosts = prior.clone();
    request.apply(&mut hosts).map_err(|e| (1, e))?;
    let difference = prior != hosts;
    if difference && !request.dry_run {
        write(path, &prior, &hosts).map_err(|e| (3, e))?;
    }
    Ok(request.output(&hosts, difference))
}

pub fn command(args: &[String]) -> Option<(i32, String)> {
    if !matches!(
        args.first()?.as_str(),
        "hosts" | "add" | "remove" | "containers"
    ) || args.iter().any(|a| matches!(a.as_str(), "--help" | "-h"))
    {
        return None;
    }
    Some(execute(args, location().as_deref()))
}

fn execute(args: &[String], path: Option<&Path>) -> (i32, String) {
    match run(args, path) {
        Ok(text) => (0, text),
        Err((code, message)) if args.iter().any(|s| s == "--json") => (
            code,
            json!({"schema_version":1, "exit_code":code, "error":message}).to_string(),
        ),
        Err((code, message)) => (code, message.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::{fs, time::SystemTime};

    fn args(input: &str) -> Vec<String> {
        input.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn only_exact_unambiguous_logins_can_be_removed() {
        let mut hosts = vec![];
        let mut change = |s: &str| {
            Request::parse(&args(s))?.apply(&mut hosts)?;
            Ok::<_, &'static str>(hosts.clone())
        };
        change("add dev@work --label Build").unwrap();
        assert!(change("add root@work").is_err());
        assert_eq!(change("remove work").unwrap().len(), 1);
        assert_eq!(change("remove Build").unwrap().len(), 1);
        assert_eq!(change("add dev@work").unwrap()[0].label(), "Build");
        assert_eq!(
            change("add dev@work --source windows-wsl").unwrap().len(),
            2
        );
        assert!(change("remove dev@work").is_err());
        assert!(change("containers dev@work --state on").is_err());
        let updated = change("containers dev@work --state on --source windows-wsl").unwrap();
        assert!(updated[1].containers && !updated[0].containers);
        // Accept the source as returned by resolve and reserve.
        let same = change("containers dev@work --state off --source ssh").unwrap();
        assert_eq!(same, updated);
        let retained = change("remove dev@work --source auto").unwrap();
        assert_eq!(retained.len(), 1);
        assert_eq!(retained[0].source, Source::WindowsWsl);
        assert!(change("remove dev@work").unwrap().is_empty());
    }

    #[test]
    fn malformed_edits_never_become_queries_or_another_operation() {
        for s in [
            "hosts --source auto",
            "containers",
            "containers desk",
            "containers desk --state yes",
            "containers desk --state off --state on",
            "remove desk --state on",
            "add",
            "remove",
            "remove desk extra",
            "add desk --label --json",
            "add test --label Test --label Other",
            "add desk --source unknown",
            "add desk --source auto --source auto",
            "add desk --port 22",
            "add -Q",
            "remove desk --all",
            "remove desk --label Test",
            "add user@work:22",
            "add work/path",
            "add user@machine;command",
        ] {
            assert!(Request::parse(&args(s)).is_err(), "{s}");
        }
        assert!(command(&args("load")).is_none());
        assert!(command(&args("add --help")).is_none());
    }

    #[test]
    fn saved_edits_are_private_atomic_and_idempotent_and_dry_runs_touch_nothing() {
        let dir = std::env::temp_dir().join(format!(
            "winres-settings-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let file = dir.join("swarm.json");
        let query = |s: &str| -> Value {
            serde_json::from_str(&run(&args(&format!("{s} --json")), Some(&file)).unwrap()).unwrap()
        };
        assert_eq!(query("hosts")["hosts"], json!([]));
        let preview = query("add guest@orb --label Lab --dry-run");
        assert_eq!(preview["would_change"], true);
        assert_eq!(preview["changed"], false);
        assert_eq!(preview["hosts"][0]["nested"], true);
        assert!(!dir.exists());
        let applied = query("add guest@orb --label Lab");
        assert_eq!(applied["changed"], true);
        assert_eq!(applied["hosts"], preview["hosts"]);
        let hidden = query("hosts --private").to_string();
        assert!(!hidden.contains("Lab") && !hidden.contains("guest"));
        assert!(hidden.contains("Saved host 1"));
        assert_eq!(query("hosts")["hosts"][0]["containers"], false);
        assert_eq!(
            query("containers guest@orb --state on --dry-run")["would_change"],
            true
        );
        assert_eq!(query("hosts")["hosts"][0]["containers"], false);
        assert_eq!(query("containers guest@orb --state on")["changed"], true);
        assert_eq!(query("hosts")["hosts"][0]["containers"], true);
        assert_eq!(query("containers guest@orb --state on")["changed"], false);
        assert!(run(&args("containers other --state on"), Some(&file)).is_err());
        let before = fs::read(&file).unwrap();
        assert_eq!(query("add guest@orb --label Lab")["changed"], false);
        assert_eq!(query("remove guest@orb --dry-run")["would_change"], true);
        let lock = crate::config_lock::ConfigLock::acquire(&dir).unwrap();
        let (code, json) = execute(&args("add new --json"), Some(&file));
        assert_eq!(code, 3);
        assert_eq!(
            serde_json::from_str::<Value>(&json).unwrap()["exit_code"],
            3
        );
        assert_eq!(fs::read(&file).unwrap(), before);
        drop(lock);
        assert_eq!(query("remove guest@orb")["changed"], true);
        assert_eq!(query("remove guest@orb")["changed"], false);
        assert!(file.is_file() && dir.join("edit.lock").is_file());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        fs::remove_file(file).unwrap();
        fs::remove_file(dir.join("edit.lock")).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
