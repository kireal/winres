//! Local opt-in destinations. This file only stores targets, labels, source choices and per-host opt-ins.
pub mod cli;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    net::IpAddr,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub const MAX_HOSTS: usize = 12;
const LIMIT: u64 = 16 * 1024;
const READ_ERROR: &str = "Check swarm.json for invalid data, permissions or a symlink.";
const WRITE_ERROR: &str = "Cannot save swarm.json. Check folder permissions and try again.";
const INVALID_TARGET: &str =
    "Use an SSH alias, name, IP or user@host. Put port settings in SSH config.";

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    #[default]
    Auto,
    WindowsWsl,
}

fn automatic(source: &Source) -> bool {
    *source == Source::Auto
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Host {
    address: String,
    label: String,
    #[serde(default, skip_serializing_if = "automatic")]
    pub source: Source,
    /// Inspect container CPU and RAM only while this host's detail is visible.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub containers: bool,
}

impl Host {
    pub fn new(address: &str, label: &str) -> Result<Self, &'static str> {
        let address = address.trim();
        let label = label.trim();
        if address.is_empty() {
            return Err("Enter an SSH alias, name or IP address.");
        }
        if address.len() > 255 || !address.is_ascii() || address.starts_with('-') {
            return Err(INVALID_TARGET);
        }
        let (prefix, name) = if let Some((user, name)) = address.split_once('@') {
            if user.is_empty() || user.len() > 64 || !user.bytes().all(component) {
                return Err(INVALID_TARGET);
            }
            (format!("{user}@"), name)
        } else {
            (String::new(), address)
        };
        let normalized = if let Ok(ip) = name.parse::<IpAddr>() {
            ip.to_string()
        } else if let Some(ip) = name.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            ip.parse::<std::net::Ipv6Addr>()
                .map_err(|_| INVALID_TARGET)?
                .to_string()
        } else {
            let trimmed = name.strip_suffix('.').unwrap_or(name);
            if trimmed.is_empty()
                || !trimmed.bytes().all(component)
                || trimmed
                    .split('.')
                    .any(|s| s.is_empty() || s.starts_with('-'))
            {
                return Err(INVALID_TARGET);
            }
            name.to_owned()
        };
        if label.chars().count() > 36
            || label.chars().any(|c| {
                c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
        {
            return Err("Use a single display name of up to 36 characters.");
        }
        Ok(Self {
            address: format!("{prefix}{normalized}"),
            label: label.to_owned(),
            source: Source::Auto,
            containers: false,
        })
    }

    pub fn address(&self) -> &str {
        &self.address
    }
    pub fn label(&self) -> &str {
        &self.label
    }
    pub fn name(&self) -> &str {
        if !self.label.is_empty() {
            self.label()
        } else if let Some(machine) = self.orb_machine() {
            machine
        } else {
            self.destination()
        }
    }
    pub fn history_key(&self) -> String {
        let target = if self.orb_machine().is_some() {
            self.address()
        } else {
            self.destination()
        };
        format!(
            "{}:{}",
            if self.source == Source::Auto {
                "ssh"
            } else {
                "wsl"
            },
            target.trim_end_matches('.').to_ascii_lowercase()
        )
    }
    fn destination(&self) -> &str {
        self.address.rsplit('@').next().unwrap_or_default()
    }
    // OrbStack routes machine@orb by the SSH user field. Two such
    // destinations can name different VMs behind the same local endpoint.
    fn orb_machine(&self) -> Option<&str> {
        let (machine, name) = self.address.split_once('@')?;
        name.eq_ignore_ascii_case("orb").then_some(machine)
    }
    /// Known containment relations only. An SSH alias or IP cannot tell
    /// us about arbitrary virtualization on another host.
    pub fn nested_in<'a>(&self, hosts: impl Iterator<Item = &'a Self>) -> bool {
        self.orb_machine().is_some()
            || (self.source == Source::Auto
                && hosts
                    .filter(|candidate| candidate.source == Source::WindowsWsl)
                    .any(|other| {
                        self.destination()
                            .trim_end_matches('.')
                            .eq_ignore_ascii_case(other.destination().trim_end_matches('.'))
                    }))
    }
    pub fn duplicate_of(&self, other: &Self) -> bool {
        if self.source != other.source {
            return false;
        }
        if self.orb_machine().is_some() || other.orb_machine().is_some() {
            return self.address.eq_ignore_ascii_case(&other.address);
        }
        self.destination()
            .trim_end_matches('.')
            .eq_ignore_ascii_case(other.destination().trim_end_matches('.'))
    }
}

fn component(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"._-".contains(&b)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    version: u8,
    hosts: Vec<Host>,
}

fn location() -> Option<PathBuf> {
    Some(crate::support_dir().ok()?.join("swarm.json"))
}

fn read(path: &Path) -> Result<Vec<Host>, &'static str> {
    let file = match crate::platform::open_file(path, false) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(_) => return Err(READ_ERROR),
    };
    if !file
        .metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= LIMIT)
    {
        return Err(READ_ERROR);
    }
    let mut bytes = vec![];
    file.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| READ_ERROR)?;
    let data: Saved = serde_json::from_slice(&bytes).map_err(|_| READ_ERROR)?;
    if bytes.len() as u64 > LIMIT || data.version != 1 || data.hosts.len() > MAX_HOSTS {
        return Err(READ_ERROR);
    }
    let mut result = vec![];
    for host in data.hosts {
        let mut checked = Host::new(&host.address, &host.label).map_err(|_| READ_ERROR)?;
        checked.source = host.source;
        checked.containers = host.containers;
        if checked != host || result.iter().any(|prev| checked.duplicate_of(prev)) {
            return Err(READ_ERROR);
        }
        result.push(checked);
    }
    Ok(result)
}

fn write(path: &Path, old: &[Host], hosts: &[Host]) -> Result<(), &'static str> {
    let parent = path.parent().ok_or(WRITE_ERROR)?;
    crate::platform::ensure_dir(parent).map_err(|_| WRITE_ERROR)?;
    let _guard = crate::config_lock::ConfigLock::acquire(parent).map_err(|e| {
        if e.kind() == std::io::ErrorKind::WouldBlock {
            "Another WinRes change is in progress. Retry."
        } else {
            WRITE_ERROR
        }
    })?;
    if read(path)? != old {
        return Err("The saved list changed. Check the updated hosts and retry.");
    }
    let encoded = serde_json::to_vec_pretty(&Saved {
        version: 1,
        hosts: hosts.to_vec(),
    })
    .map_err(|_| WRITE_ERROR)?;
    if encoded.len() as u64 > LIMIT || hosts.len() > MAX_HOSTS {
        return Err(WRITE_ERROR);
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp = path.with_extension(format!("{}.{}.tmp", std::process::id(), stamp));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(|_| WRITE_ERROR)?;
    let result = file
        .write_all(&encoded)
        .and_then(|_| file.sync_all())
        .and_then(|_| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map_err(|_| WRITE_ERROR)
}

/// Compare file identity without reading or parsing JSON on every sample.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Revision(u64, u64, u64);

pub fn revision() -> Option<Revision> {
    let m = fs::symlink_metadata(location()?).ok()?;
    Some(Revision(
        m.creation_time(),
        m.last_write_time(),
        m.file_size(),
    ))
}

pub fn load() -> Result<Vec<Host>, &'static str> {
    read(&location().ok_or(READ_ERROR)?)
}

pub fn save(old: &[Host], hosts: &[Host]) -> Result<(), &'static str> {
    write(&location().ok_or(WRITE_ERROR)?, old, hosts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_addresses_include_alias_dns_user_and_ipv6() {
        for address in [
            "studio-mac",
            "dev@mac-mini.local",
            "10.0.0.4",
            "user@2001:db8::1",
            "office_mini",
        ] {
            assert_eq!(Host::new(address, "").unwrap().address(), address);
        }
        let host = Host::new("  user@[2001:db8:0:0:0:0:0:1] ", "  Desk  ").unwrap();
        assert_eq!(host.address(), "user@2001:db8::1");
        assert_eq!(host.name(), "Desk");
        assert_eq!(Host::new("dev@lab", "").unwrap().name(), "lab");
        assert!(
            Host::new("dev@Lab.local.", "")
                .unwrap()
                .duplicate_of(&Host::new("lab.local", "").unwrap())
        );
    }
    #[test]
    fn orbstack_machine_names_distinguish_hosts_behind_the_same_alias() {
        let a = Host::new("debian@orb", "").unwrap();
        let b = Host::new("alpine@orb", "Build").unwrap();
        assert_eq!(a.name(), "debian");
        assert_eq!(b.name(), "Build");
        assert!(!a.duplicate_of(&b) && !b.duplicate_of(&a));
        assert!(a.duplicate_of(&Host::new("debian@ORB", "Other").unwrap()));
        assert!(
            Host::new("a@server", "")
                .unwrap()
                .duplicate_of(&Host::new("b@server", "").unwrap())
        );
    }

    #[test]
    fn reject_mistyped_destinations_credentials_and_options() {
        for v in [
            "",
            "  ",
            "ssh desk",
            "-v",
            "u@-desk",
            "desk:2222",
            "user:pw@desk",
            "@desk",
            "a@b@c",
            "a..b",
            ".",
            "bad/address",
            "name\nnext",
            "host%h",
            "name=desk",
            "desk;other",
            "u@",
        ] {
            assert!(Host::new(v, "").is_err(), "{v}");
        }
        assert!(Host::new("desk", "abc\nde").is_err());
        assert!(Host::new("desk", &"x".repeat(37)).is_err());
    }
    #[test]
    fn hosts_are_private_and_invalid_files_are_never_overwritten() {
        let dir = std::env::temp_dir().join(format!(
            "winres-hosts-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&dir).unwrap();
        let p = dir.join("swarm.json");
        let hosts = vec![Host::new("dev@mac.local", "Remote Mac").unwrap()];
        assert_eq!(read(&p).unwrap(), vec![]);
        write(&p, &[], &hosts).unwrap();
        crate::platform::open_file(&p, false).unwrap();
        assert_eq!(read(&p).unwrap(), hosts);
        assert!(write(&p, &[], &[]).is_err());
        write(&p, &hosts, &[]).unwrap();
        assert!(read(&p).unwrap().is_empty());
        for bad in [
            r#"{"version":2,"hosts":[]}"#,
            r#"{"version":1,"hosts":[{"address":"-v","label":"x"}]}"#,
            r#"{"version":1,"hosts":[{"address":"x","label":"","password":"wrong"}]}"#,
            "invalid",
        ] {
            fs::write(&p, bad).unwrap();
            assert!(read(&p).is_err());
            assert!(write(&p, &[], &hosts).is_err());
            assert_eq!(fs::read_to_string(&p).unwrap(), bad);
        }
        fs::remove_file(&p).unwrap();
        fs::remove_file(dir.join("edit.lock")).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
