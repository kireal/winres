use super::analysis::Profile;
use super::{DAY, MINUTE, analysis};

pub(super) const USAGE: &str = "\
WinRes · Swarm hosts, fleets and local history

  winres swarm hosts [--json]
  winres swarm add TARGET [--label NAME] [--source auto|windows-wsl] [--dry-run] [--json]
  winres swarm containers TARGET --state on|off [--source auto|windows-wsl] [--dry-run] [--json]
  winres swarm remove TARGET [--source auto|windows-wsl] [--dry-run] [--json]

  winres swarm list [--json]
  Get-Content -Raw fleet.json | .\\WinRes.exe swarm sync NAME [--dry-run] [--json]
  winres swarm show NAME [--json]
  winres swarm forget NAME [--dry-run] [--json]

  winres swarm [load] [--since 15m] [--host NAME] [--json]
  winres swarm now [--json]
  winres swarm place [--profile NAME] [--cores N] [--ram-gib N] [--disk-gib N]
                     [--since 15m] [--min-coverage PERCENT] [--json]
  winres swarm resolve --duration 20h --cores 2 --ram-gib 10 [--json]
  winres swarm reserve [--duration 20h] <placement options> <job details>
  winres swarm start ID --process NAME [--pid N [--command-hint TOKEN] [--ssh-link LABEL]]
  winres swarm start --host NAME --process NAME [--pid N [--command-hint TOKEN] [--ssh-link LABEL]] <job details>
  winres swarm renew ID | finish ID [--json]
  winres swarm board [--clear-inactive] [--json]
  winres swarm top [--since 60m] [--host NAME] [--json]
  winres swarm apps [--since 1h] [--host NAME] [--json]
  winres swarm explain [--since 15m] [--host NAME] [--json]
  winres swarm anomalies [--since 24h] [--host NAME] [--json]
  winres swarm efficiency [--since 7d] [--profile NAME] [--host NAME] [--json]
  winres swarm report [--since 7d] [--until YYYY-MM-DD] [--by minute|hour|day] [--json]
  winres swarm runs [--since 7d] [--json]
  winres swarm sessions [--since 7d] [--host NAME] [--json]

List, sync, show and forget manage monitor-only fleets in Swarm → Fleets.
Sync replaces one named fleet from stdin. Forget removes its local report.
Use a lowercase name with digits or hyphens. Supply the full roster each time.
Send schema_version 1, observed_ms (Unix ms) and workers with id and state.
States: pending, running, done, failed, interrupted, terminated, unknown.
Optional: label, ttl_seconds (default 300). Workers may include observed_ms,
label, progress_pct, cpus, cpu_pct, used_ram_bytes and total_ram_bytes.
Optional processes rows use pid, ppid, start_ticks and name. Set launcher
with agent and session plus a task label to combine work across workers.
Agent and session take up to 48 characters without slashes.
No fleet command contacts a provider or changes personal hosts or placement.

Add and remove change saved SSH targets. Running WinRes picks up changes
when monitoring. Remove keeps recorded history. Use --dry-run to preview.
Container detail is off by default. It collects only when that machine is open.
All commands support --json and --private. --host accepts a display name or #ID.
Use m, h or d for minutes, hours or days. Reports use UTC bucket boundaries.
--until ends a report just before the specified UTC day.
Load is weighted by observed time. Coverage excludes pauses and missed intervals.
Job details: --agent NAME --session ID --task LABEL --why REASON.
Use short labels without secrets. Start with --host only logs a job.
Use the same agent, session and task across machines. Pair an ssh PID and
its remote job with the same --ssh-link. Use one label per dispatch.
Use a known --command-hint like cargo's test or python3's train.py.
Reserve and resolve take place options, default 80% recent coverage.
A duration also requires 3+ past intervals and 80% sustained matches.
Renew reservations every 45s. Holds expire after 120s without renewal.
A direct start holds nothing and lasts 2h per check-in. Finish either when done.
The board is local and advisory. No command runs or terminates jobs.
Use board --clear-inactive to delete finished and unconfirmed entries.
Placement compares fresh CPU and requested RAM and system volume space with
recent headroom. --min-coverage requires 0–100% observation time for each.
Profiles set cores, RAM GiB and disk GiB. Placement profiles default to 80%
minimum coverage. Check GPU, software and OS separately before running work.
  rust-build 4/8/20       python-heavy 4/16/10       local-llm 8/32/40
Override resources explicitly with --cores, --ram-gib and --disk-gib.
Apps, explain, anomalies and efficiency cover up to seven days of history.
Efficiency shows historical job fit and defaults to rust-build thresholds.
Process results use sampled CPU leaders. They can miss brief or quiet jobs.
No query initiates a connection or starts WinRes.
Run winres theme --help to list or change the appearance, even when closed.
Run winres settings --help to configure the dashboard, sampling and history.

Viewer controls use the running app. Run winres viewer --help.";

#[derive(PartialEq, Eq, Debug, Copy, Clone)]
pub(super) enum Action {
    Load,
    Now,
    Place,
    Top,
    Apps,
    Explain,
    Anomalies,
    Efficiency,
    Report,
    Runs,
    Sessions,
}
impl Action {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Load => "load",
            Self::Now => "now",
            Self::Place => "place",
            Self::Top => "top",
            Self::Apps => "apps",
            Self::Explain => "explain",
            Self::Anomalies => "anomalies",
            Self::Efficiency => "efficiency",
            Self::Report => "report",
            Self::Runs => "runs",
            Self::Sessions => "sessions",
        }
    }
    pub(super) fn analysis(self) -> bool {
        matches!(
            self,
            Self::Apps | Self::Explain | Self::Anomalies | Self::Efficiency
        )
    }
}

pub(super) struct Options {
    pub(super) action: Action,
    pub(super) since: i64,
    pub(super) width: i64,
    pub(super) host: Option<String>,
    pub(super) json: bool,
    pub(super) private: bool,
    pub(super) profile: Option<Profile>,
    pub(super) need: [f64; 3],
    pub(super) coverage: f64,
    pub(super) until: Option<i64>,
}

impl Options {
    pub(super) fn requirements(&self) -> serde_json::Value {
        let [cores, ram_gib, disk_gib] = self.need;
        let mut fields = serde_json::json!({
            "cores":cores,"ram_gib":ram_gib,"disk_gib":disk_gib,
            "min_coverage_pct":self.coverage,
        });
        if let Some(profile) = self.profile {
            fields["profile"] = profile.name().into();
        }
        fields
    }

    pub(super) fn parse(args: &[String], now: i64) -> Result<Self, &'static str> {
        let mut input = args.iter().map(String::as_str).peekable();
        let action = match input.peek().copied() {
            Some("now") => Action::Now,
            Some("top") => Action::Top,
            Some("apps") => Action::Apps,
            Some("explain") => Action::Explain,
            Some("anomalies") => Action::Anomalies,
            Some("efficiency") => Action::Efficiency,
            Some("place") => Action::Place,
            Some("runs") => Action::Runs,
            Some("sessions") => Action::Sessions,
            Some("report") => Action::Report,
            Some(s) if !s.starts_with('-') && s != "load" => return Err("Unknown Swarm command."),
            _ => Action::Load,
        };
        if input.peek().is_some_and(|s| !s.starts_with('-')) {
            input.next();
        }
        let mut opt = Self {
            action,
            since: match action {
                Action::Runs | Action::Sessions | Action::Report | Action::Efficiency => 7 * DAY,
                Action::Anomalies => DAY,
                Action::Top | Action::Apps => 60 * MINUTE,
                _ => 15 * MINUTE,
            },
            width: 60 * MINUTE,
            host: None,
            json: false,
            private: false,
            profile: None,
            need: [0.; 3],
            coverage: 0.,
            until: None,
        };
        let mut needs = [None; 3];
        let mut coverage = None;
        let accepts_need = matches!(action, Action::Place | Action::Efficiency);
        while let Some(flag) = input.next() {
            let mut value = || input.next().ok_or("Missing option value.");
            match flag {
                "--json" => opt.json = true,
                "--private" => opt.private = true,
                "--host" if action != Action::Runs => {
                    let name = value()?.trim();
                    if name.is_empty() || name.starts_with("--") {
                        return Err("Provide a display name or #ID.");
                    }
                    opt.host = Some(name.to_lowercase());
                }
                "--since" if action != Action::Now => {
                    let s = value()?;
                    opt.since = interval(s).ok_or("Choose a duration from 1m to 3650d.")?;
                }
                "--until" if action == Action::Report => {
                    opt.until =
                        Some(midnight(value()?).filter(|end| *end <= now).ok_or(
                            "Choose an existing UTC date in YYYY-MM-DD format, up to today.",
                        )?);
                }
                "--min-coverage" if action == Action::Place => {
                    coverage = Some(
                        value()?
                            .parse::<f64>()
                            .ok()
                            .filter(|v| (0.0..=100.0).contains(v))
                            .ok_or("Choose a percentage from 0 to 100 for --min-coverage.")?,
                    );
                }
                "--profile" if accepts_need => {
                    if opt.profile.is_some() {
                        return Err("Choose one workload profile.");
                    }
                    let name = value()?;
                    opt.profile = Some(
                        Profile::ALL
                            .into_iter()
                            .find(|p| p.name() == name)
                            .ok_or("Choose rust-build, python-heavy or local-llm.")?,
                    );
                }
                "--by" if action == Action::Report => {
                    opt.width = match value()? {
                        "minute" => MINUTE,
                        "hour" => 60 * MINUTE,
                        "day" => DAY,
                        _ => return Err("Choose minute, hour or day."),
                    }
                }
                "--cores" | "--ram-gib" | "--disk-gib" if accepts_need => {
                    let i = match flag {
                        "--cores" => 0,
                        "--ram-gib" => 1,
                        _ => 2,
                    };
                    needs[i] = Some(
                        value()?
                            .parse::<f64>()
                            .ok()
                            .filter(|v| v.is_finite() && (0.0..=1e9).contains(v))
                            .ok_or("Resource thresholds must be nonnegative finite numbers.")?,
                    );
                }
                _ => return Err("Unknown option for this command. Run winres swarm --help."),
            }
        }
        let defaults = match (opt.profile, action) {
            (Some(profile), _) => profile.need(),
            (None, Action::Place) => [0.; 3],
            _ => analysis::DEFAULT_NEED,
        };
        opt.need = std::array::from_fn(|i| needs[i].unwrap_or(defaults[i]));
        opt.coverage =
            coverage.unwrap_or(if opt.profile.is_some() || action == Action::Efficiency {
                80.
            } else {
                0.
            });
        if action.analysis() && opt.since > 7 * DAY {
            return Err("Choose a window up to 7 days for Swarm analytics.");
        }
        if action == Action::Top && opt.since > 7 * DAY {
            return Err("Process history covers the past 7 days.");
        }
        if action == Action::Report
            && (opt.since / opt.width > 10_080
                || (opt.width == MINUTE && opt.until.unwrap_or(now) - opt.since < now - 30 * DAY))
        {
            return Err(
                "Choose a shorter interval or a coarser report, up to 10080 buckets per host.",
            );
        }
        Ok(opt)
    }
}

pub(super) fn interval(s: &str) -> Option<i64> {
    let (n, unit) = if let Some(v) = s.strip_suffix('d') {
        (v, DAY)
    } else if let Some(v) = s.strip_suffix('h') {
        (v, 60 * MINUTE)
    } else {
        (s.strip_suffix('m').unwrap_or(s), MINUTE)
    };
    n.parse::<i64>()
        .ok()
        .and_then(|n| n.checked_mul(unit))
        .filter(|n| (MINUTE..=3650 * DAY).contains(n))
}

// Convert a UTC calendar date without implicitly applying the user's
// local time zone or normalizing invalid dates into the next month.
fn midnight(s: &str) -> Option<i64> {
    if s.len() != 10
        || !s.is_ascii()
        || &s[4..5] != "-"
        || &s[7..8] != "-"
        || !s[..4]
            .bytes()
            .chain(s[5..7].bytes())
            .chain(s[8..].bytes())
            .all(|ch| ch.is_ascii_digit())
    {
        return None;
    }
    let year: i64 = s[..4].parse().ok()?;
    let month: usize = s[5..7].parse().ok()?;
    let day: i64 = s[8..].parse().ok()?;
    let leaps = |y: i64| y / 4 - y / 100 + y / 400;
    let february = 28 + leaps(year) - leaps(year - 1);
    let months = [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if year < 1970 || !(1..=12).contains(&month) || !(1..=months[month - 1]).contains(&day) {
        return None;
    }
    let days = (year - 1970) * 365 + leaps(year - 1) - leaps(1969)
        + months[..month - 1].iter().sum::<i64>()
        + day
        - 1;
    Some(days * DAY)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &str) -> Result<Options, &'static str> {
        Options::parse(
            &args
                .split_whitespace()
                .map(str::to_owned)
                .collect::<Vec<_>>(),
            0,
        )
    }

    #[test]
    fn profiles_supply_defaults_but_explicit_zeroes_win_in_any_order() {
        let plain = parse("place").unwrap();
        assert_eq!((plain.need, plain.coverage), ([0.; 3], 0.));
        for (name, resources) in [
            ("rust-build", [4., 8., 20.]),
            ("python-heavy", [4., 16., 10.]),
            ("local-llm", [8., 32., 40.]),
        ] {
            let opt = parse(&format!("place --profile {name}")).unwrap();
            assert_eq!((opt.need, opt.coverage), (resources, 80.));
            assert_eq!(opt.requirements()["profile"], name);
        }
        let flags = "--cores 1.5 --ram-gib 0 --min-coverage 0";
        for input in [
            format!("place {flags} --profile local-llm"),
            format!("place --profile local-llm {flags}"),
        ] {
            let opts = parse(&input).unwrap();
            assert_eq!((opts.need, opts.coverage), ([1.5, 0., 40.], 0.));
        }
        let fit = parse("efficiency --disk-gib 0").unwrap();
        assert_eq!((fit.need, fit.coverage), ([4., 8., 0.], 80.));
    }

    #[test]
    fn analytics_use_closed_minute_windows_and_reject_irrelevant_flags() {
        for (cmd, window) in [
            ("apps", 60 * MINUTE),
            ("explain", 15 * MINUTE),
            ("anomalies", DAY),
            ("efficiency", 7 * DAY),
        ] {
            assert_eq!(parse(cmd).unwrap().since, window);
            assert!(parse(&format!("{cmd} --since 10081m")).is_err());
        }
        for input in [
            "place --profile",
            "place --profile gpu",
            "place --profile rust-build --profile local-llm",
            "apps --profile rust-build",
            "load --profile rust-build",
            "efficiency --min-coverage 1",
            "efficiency --cores inf",
            "anomalies --cores 4",
        ] {
            assert!(parse(input).is_err(), "{input}");
        }
    }
    #[test]
    fn exclusive_dates_reject_invalid_utf8_boundaries_and_bad_leap_days() {
        assert_eq!(midnight("1970-01-01"), Some(0));
        assert_eq!(midnight("2027-07-02"), Some(21_001 * DAY));
        assert_eq!(midnight("2000-02-29"), Some(11_016 * DAY));
        for value in [
            "1900-02-29",
            "2100-02-29",
            "2025-02-29",
            "2025-02-00",
            "0000-01-01",
            "2000-01-+1",
            "200中-01-a",
            "2000+01+12",
        ] {
            assert!(midnight(value).is_none(), "{value}");
        }
    }
}
