# WinRes CLI

WinRes 0.5.0 includes a CLI in the same Windows x64 executable. Use it to read the [Swarm archive](SwarmAnalytics.md), compare capacity, record advisory jobs and configure the running app. The [agent guide](agent/SKILL.md) is an optional example for tools that support local skills.

## PowerShell

Run these commands from the directory containing `WinRes.exe` or substitute its full path. Use a pipeline so interactive PowerShell waits for the GUI executable to finish. Capture `$LASTEXITCODE` immediately. The examples use PowerShell 7.

```powershell
.\WinRes.exe --version | Out-String
.\WinRes.exe swarm --help | Out-String
.\WinRes.exe settings status --json | ConvertFrom-Json
.\WinRes.exe swarm now --json | ConvertFrom-Json
```

A history query reads a consistent local SQLite snapshot. It can run after WinRes closes. It never starts a monitor, an SSH connection or a workload. Fresh readings require a running, recording WinRes instance. Use **F1 → History** and choose **Load only** to start. Add process recording only if you need the sampled names.

## Manage saved hosts

```powershell
.\WinRes.exe swarm hosts --json | ConvertFrom-Json
.\WinRes.exe swarm add build@forge --label Forge --dry-run --json | ConvertFrom-Json
.\WinRes.exe swarm add build@forge --label Forge --json | ConvertFrom-Json
.\WinRes.exe swarm add desk --source windows-wsl --label Desktop --dry-run | Out-String
.\WinRes.exe swarm containers build@forge --state on --dry-run | Out-String
.\WinRes.exe swarm remove build@forge --dry-run | Out-String
```

Use a verified [SSH login](Guide.md#add-a-host). `auto` selects macOS or Linux, including a Linux guest. `windows-wsl` measures Windows through a trusted WSL login. Use `--source` to disambiguate a target registered for both. Only enable a remote Docker view on machines where that access is appropriate.

Host commands edit the local list. An open app may connect on its next check if monitoring is active. Review `would_change` before applying an edit. Removing a host keeps earlier records. Use `--private` to suppress identifying details in command output.

## Configure the running app

```powershell
.\WinRes.exe settings configure --view swarm --interval-ms 2000 --dry-run --json | ConvertFrom-Json
.\WinRes.exe settings configure --recording load --json | ConvertFrom-Json
.\WinRes.exe settings configure --monitor swarm --byte on --json | ConvertFrom-Json
.\WinRes.exe viewer status --private --json | ConvertFrom-Json
```

The first WinRes window for this account and profile owns a local named pipe. Close a settings dialog if an edit conflicts with it. A preview validates the change without saving, starting the viewer or connecting. The [viewer](Viewer.md) starts disabled on each launch. A successful settings change preserves pause state.

| Option | Accepted values and behavior |
| --- | --- |
| `--view` | `this-pc` or `swarm`, for this session |
| `--interval-ms` | `500`, `1000`, `2000` or `5000` |
| `--monitor` | `swarm` for selected views only, `always` for the lifetime of the app |
| `--recording` | `off`, `load` or `processes` |
| `--byte` | `on` or `off` |
| `--local-containers` | `on` or `off` for the local machine detail. The main Containers tab is independent |

## Query history

```powershell
.\WinRes.exe swarm load --since 15m --json | ConvertFrom-Json
.\WinRes.exe swarm top --host 'This PC' --since 1h | Out-String
.\WinRes.exe swarm explain --since 30m | Out-String
.\WinRes.exe swarm anomalies --since 24h | Out-String
.\WinRes.exe swarm apps --host '#2' --since 7d | Out-String
.\WinRes.exe swarm report --since 7d --by day --json | ConvertFrom-Json
.\WinRes.exe swarm runs --since 7d | Out-String
.\WinRes.exe swarm sessions --since 1d | Out-String
```

Use `m`, `h` and `d` for minutes, hours and days. Use `--host` with a display name or a quoted history ID such as `'#2'`. The saved host list and the history IDs can differ. The latter identify records in this archive. `runs` lists recorder sessions across the profile.

| Command | Question it answers |
| --- | --- |
| `now` | Which machines are reporting, and how old is each latest sample? |
| `load` | What was the measured load and how much of the period was observed? |
| `top`, `apps` | Which names led sampled CPU activity, and how did their observed CPU and RAM compare? |
| `explain`, `anomalies` | Which changes stood out, and which names were present at the same time? |
| `efficiency` | How often would a workload profile have fit in the observed minutes? |
| `report` | What happened in each UTC minute, hour or day? Use `--until YYYY-MM-DD` for an exclusive UTC end date. |
| `runs`, `sessions` | When did recording and individual machine sessions begin and end? |

The report UI and richer analytics use completed minutes. `now` and `load` include the latest recorded readings. Check `writer_active`, `hosts[].latest.fresh`, `coverage_pct` and the resource-specific observation times before drawing conclusions. A missed reading carries no weight. CPU uses measured busy core time divided by measured capacity. Partial boundary buckets require prorating.

## Choose where to run work

```powershell
.\WinRes.exe swarm place --cores 4 --ram-gib 8 --disk-gib 20 --since 15m --min-coverage 80 --json | ConvertFrom-Json
.\WinRes.exe swarm resolve --profile rust-build --duration 45m --json | ConvertFrom-Json
.\WinRes.exe swarm efficiency --profile local-llm --since 7d | Out-String
```

`place` lists eligible hosts. Current and recent spare CPU must meet the request. RAM and free system-volume space use the smaller of current and observed minimum headroom. A missing required counter rules out a host. Active holds reduce capacity. Verify the OS, toolchain, GPU, access and target path separately.

| Profile | Logical CPUs | Available RAM | Free system volume |
| --- | ---: | ---: | ---: |
| `rust-build` | 4 | 8 GiB | 20 GiB |
| `python-heavy` | 4 | 16 GiB | 10 GiB |
| `local-llm` | 8 | 32 GiB | 40 GiB |

Override one or more thresholds with `--cores`, `--ram-gib` and `--disk-gib`. A zero removes that requirement. Profiles, `resolve` and `reserve` normally require at least 80% recent coverage. `resolve` also needs `--duration` from 1 minute through 7 days. It looks back across up to 30 days of minute data and requires at least three assessed intervals and a match in at least 80% of full intervals, including unknowns in the denominator. If evidence is insufficient it returns no selection. A match is an estimate drawn from past observations.

## Agent board

The board is local to one WinRes profile. It records what participating tools report. A reservation is advisory. These commands never launch a process, enforce a quota or stop a running job.

After starting a process through your regular workflow, log it with `start --host`. For example, record the PowerShell session running these checks. A log-only entry does not hold resources.

```powershell
$entry = .\WinRes.exe swarm start --host 'This PC' --process pwsh.exe --pid $PID --agent Build --session local-01 --task 'Check package' --why 'Release verification' --json | ConvertFrom-Json
if ($LASTEXITCODE -eq 0) {
    $jobId = $entry.job_id
    .\WinRes.exe swarm board --json | ConvertFrom-Json
    .\WinRes.exe swarm finish $jobId --json | ConvertFrom-Json
}
```

To coordinate before starting, use `reserve` with placement options and the same four labels. Attach the actual process once using `start ID --process NAME --pid N`. If launch fails, finish the reservation. Keep labels short and free of sensitive information.

```powershell
.\WinRes.exe swarm reserve --profile rust-build --duration 45m --agent Build --session local-02 --task 'Compile' --why 'Release check' --json | ConvertFrom-Json
.\WinRes.exe swarm board --private --json | ConvertFrom-Json
```

Renew active entries with `swarm renew ID` roughly every 45 seconds and use `swarm finish ID` at completion. A two-minute lapse releases the hold and marks the entry unconfirmed. Verify the process before retrying. `swarm board --clear-inactive` removes finished and unconfirmed rows only.

## JSON and return codes

Use `--json` for scripts and check `schema_version`, currently `1`. Missing values appear as null or absent fields. Timestamps use Unix milliseconds. Rates use bytes per second. `--private` reduces identifying output but does not change collection or storage. Successful job writes return their ID so the caller can renew or finish.

| Code | Meaning |
| ---: | --- |
| 0 | Success |
| 1 | Invalid option, command or host edit |
| 2 | No matching data or candidate, invalid job transition or rejected live operation |
| 3 | App unavailable, unconfirmed response, storage problem or concurrent edit. Check status before retrying. |
| 4 | Unrecognized database version |

## Storage and privacy

All data is local to `%LOCALAPPDATA%\WinRes`. The directory is separate from the portable executable. Display preferences use `preferences.ini`. SSH destinations, labels and container opt-ins use `swarm.json`.

- `History\swarm.sqlite3` keeps one-minute totals for 30 days. Older complete UTC days roll up to per-session hourly records until cleared. It retains display names, processor models, platform and a digest of the host identifier. Without a label the display name may include an address.
- **Load + processes** samples leaders roughly every five to six seconds and retains up to five executable names per minute per host session. Recording must be running for the hourly cleanup of names older than seven days. The database excludes command lines, executable paths, PIDs, SSH keys, container names and questions.
- A background writer commits approximately every five seconds. A forced exit may lose the final batch. Check dropped observation counts and coverage.
- **Off** stops future recording. **Clear history** removes archived activity for all hosts. Recording starts a new run if it remains enabled.
- `History\leases.json` is separate. It can contain identifying job labels, process names and PIDs. It holds up to 128 entries. Inactive entries expire from the board after 24 hours or sooner under capacity pressure. Clearing history leaves these entries in place.

The files are unencrypted and other software running under your account can read them. Use the CLI for access and avoid editing database files while WinRes is running.
