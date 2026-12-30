# WinRes CLI

WinRes 0.6.2 includes a CLI in the same Windows x64 executable. Use it to read the [Swarm archive](SwarmAnalytics.md), compare capacity, record advisory jobs and configure the running app. The [agent guide](agent/SKILL.md) is an optional example for tools that support local skills.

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

## Monitor a fleet

Use `swarm sync` on the monitoring PC under the same Windows account as WinRes. Publish a full snapshot from your existing launcher or scheduler. This works with the GUI closed. Open [Swarm → Fleets](Guide.md#monitor-a-fleet) to see your workers.

This example previews a report, applies it and reads it back. Use a new fleet name for each run. In PowerShell 7, a UTF-8 file also works with `Get-Content -Raw .\fleet.json | .\WinRes.exe swarm sync demo --json`.

```powershell
$report = @{
    schema_version = 1
    observed_ms = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
    workers = @(
        @{ id='render-01'; state='running'; cpus=8; cpu_pct=75; progress_pct=22 }
        @{ id='render-02'; state='pending' }
    )
} | ConvertTo-Json -Depth 8 -Compress
$report | .\WinRes.exe swarm sync demo --dry-run --json | ConvertFrom-Json
if ($LASTEXITCODE -eq 0) {
    $report | .\WinRes.exe swarm sync demo --json | ConvertFrom-Json
}
.\WinRes.exe swarm list --json | ConvertFrom-Json
.\WinRes.exe swarm show demo --json | ConvertFrom-Json
```

Use one publisher and a distinct name per run. A name has 1–32 lowercase ASCII letters, digits or hyphens, cannot begin with a hyphen and cannot be `personal`. WinRes saves the latest report for up to eight fleets with up to 32 workers each.

### Send a full snapshot

Send one JSON object on stdin, at most 64 KiB. The times below are examples. Use the actual times the launcher observed the run and workers, in Unix milliseconds.

```json
{
  "schema_version": 1,
  "label": "Spot training",
  "observed_ms": 1700000000000,
  "ttl_seconds": 300,
  "workers": [
    {"id": "i-example-01", "state": "running", "label": "Shard 1", "progress_pct": 42, "cpus": 4, "cpu_pct": 75},
    {"id": "i-example-02", "state": "pending"},
    {"id": "i-example-03", "state": "running", "observed_ms": 1699999600000}
  ]
}
```

- Include `schema_version: 1`, `observed_ms` and the complete `workers` array. Each worker requires a unique `id` and `state`. Omit unavailable measurements. Unknown fields, invalid values or duplicate IDs reject the entire submission.
- Use a stable instance ID of 1–64 ASCII letters, digits, dots, underscores or hyphens. A replacement gets a new ID even if it takes the same shard. Optional fleet and worker labels allow up to 48 printable characters without surrounding whitespace.
- Use `pending`, `running`, `done`, `failed`, `interrupted`, `terminated` or `unknown`. Use `done` for completed work and `terminated` for a known instance shutdown. Neither implies the other.
- Optional `progress_pct` and `cpu_pct` range from 0 to 100. CPU covers the whole worker. Include a positive integer `cpus` to weight it in the fleet total. Memory uses `used_ram_bytes` and `total_ram_bytes`. A capacity alone gives no utilization.
- Set worker `observed_ms` for an older observation. It defaults to the fleet time and cannot exceed it. If status is new but telemetry is old, omit the old metrics. The default `ttl_seconds` is 300, adjustable from 10 to 86400. Choose a value longer than the normal reporting interval.

Check `added`, `removed` and `would_change` in the preview. Apply the same observation without `--dry-run`, then publish a new snapshot on each successful poll. A preview never writes. A successful apply returns `changed`. Replaying identical content in any worker order leaves the observation time intact. A different report needs a strictly newer timestamp. WinRes rejects observations over 30 seconds ahead of this PC.

### Report worker processes

A worker may include a `processes` array for [Tasks and process trees](Guide.md#tasks-across-machines). Report only the jobs you supervise. Keep the whole snapshot within 64 KiB, with at most 256 processes per worker. The receiver sorts them by PID. Omit the field for a status-only worker.

The following two worker objects belong in the same `workers` array. The first dispatches the second, which is loading data. Their costs add up to 12.04 CPU cores and 2 GiB of RAM.

```json
[
  {
    "id": "driver", "state": "running", "cpus": 4,
    "processes": [
      {"pid": 42, "ppid": 0, "start_ticks": 110, "name": "ssh",
       "cpu_pct": 1, "memory_bytes": 16777216,
       "launcher": {"agent": "Claude", "session": "build-47"},
       "task": "Load training data", "ssh_link": "gpu-1"}
    ]
  },
  {
    "id": "gpu-1", "state": "running", "cpus": 24,
    "processes": [
      {"pid": 42, "ppid": 0, "start_ticks": 34, "name": "python3",
       "cpu_pct": 50, "memory_bytes": 2130706432,
       "launcher": {"agent": "Claude", "session": "build-47"},
       "task": "Load training data", "ssh_link": "gpu-1", "command_hint": "load_data.py"}
    ]
  }
]
```

- Give every process a positive unique `pid`, `ppid` (0 for a root or unknown parent), positive `start_ticks` and an executable basename `name` up to 63 bytes. Keep the start value stable for a process's lifetime. Use a single comparable clock within a worker. A new process reusing a PID needs a new start value.
- Optional `cpu_pct` is a percentage of the entire worker. Include worker `cpus` to convert it to cores. Report `memory_bytes` for the process itself. Do not include its children in either measurement.
- Put `launcher` on the root of the work you report. Use 1–48 printable characters per field without leading or trailing whitespace, slashes, backslashes or vertical bars. The same agent and session identify a run inside this fleet only. Add a printable `task` label up to 120 characters to distinguish assignments. Use the same label on every contributing branch.
- `ssh_link` requires a launcher on the same process. Use one distinct label per SSH dispatch as described [below](#link-an-ssh-job). A known `command_hint` can identify an operation. The [accepted executable and token pairs](https://github.com/kireal/winres/blob/v0.6.1/src/process/activity.rs) are deliberately limited. Never send raw commands, environment variables, paths or credentials.
- `swarm show NAME --json` includes the submitted rows and a process count. `--private` keeps only the count. The next complete snapshot replaces the rows. Process reports do not change worker-level utilization or placement.

### Read and retire reports

- `list` returns `fleets[]` summaries. `show NAME` adds `fleet.workers[]`. Check `fresh` on both the fleet and its rows. `states` includes the last reported states of stale workers. Only `fresh_running` workers can contribute to load. `contributors.cpu` and `contributors.ram` count the workers measured for each total. Missing readings are null.
- Omitted workers disappear on the next sync. Their absence says nothing about termination. If a poll fails or returns only part of the roster, skip that sync. Send `"workers": []` only for a confirmed empty fleet.
- When the publisher has stopped, preview `.\WinRes.exe swarm forget demo --dry-run` and remove the local report with `.\WinRes.exe swarm forget demo`. This also clears its timestamp. A later sync can recreate it. No fleet command starts or terminates an instance.
- A missing `show` exits 2. For exit 3 check the JSON `reason`. Retry a `busy` lock, reread the fleet after a timestamp `conflict`, or check file permissions and contents for `storage`. Exit 1 distinguishes invalid input (`invalid_input`) from a full eight-fleet store (`limit`). Empty lists and forgetting an absent fleet succeed.

Reports live in `%LOCALAPPDATA%\WinRes\Fleets\reports.json`. Other software running as you can read them. Keep credentials, prompts, paths and command lines out of labels. `--private` removes identifiers from output. Fleets stay separate from personal SSH hosts, recording, the viewer, job placement and reservations. WinRes needs no cloud credentials for this workflow.

## Choose a theme

`theme` works when the app is closed. With a running WinRes 0.6.2 window, `set` updates that window and the next launch. Close an older running copy first. The launch option `--theme` affects only the new window. Its value must be an ID.

```powershell
.\WinRes.exe theme list --json | ConvertFrom-Json
.\WinRes.exe theme status --json | ConvertFrom-Json
.\WinRes.exe theme set cascade --dry-run --json | ConvertFrom-Json
.\WinRes.exe theme set Skye | Out-String
.\WinRes.exe theme set "Winamp Classic" | Out-String
.\WinRes.exe --theme studio
```

Use `theme set` with an ID, a quoted display name or a guide name. Use the ID when two local packs share a name. In the JSON result, `theme` identifies the selected or previewed design and `saved_theme` identifies the preference on disk. `running` distinguishes a live change from a next-launch change. `revision` identifies a local pack edit. A closed-app status reports `fallback: true` if the saved files fail to load.

```powershell
.\WinRes.exe theme new glacier --base cascade --out ".\My theme" | Out-String
.\WinRes.exe theme validate ".\My theme\theme.json" | Out-String
.\WinRes.exe theme install ".\My theme" --dry-run | Out-String
.\WinRes.exe theme install ".\My theme" | Out-String
.\WinRes.exe theme set glacier | Out-String
```

Omit `--out` to create an editable copy in `%LOCALAPPDATA%\WinRes\Themes`. Installation copies the manifest and referenced artwork into a new folder. It refuses to overwrite an existing theme. Edit the installed files and run `theme set glacier` again to reload them. See [theme packs](../themes/README.md) for the schema and limits.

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
| `--theme` | Built-in or installed theme ID, including `cascade` |
| `--byte` | `on` or `off` for the current guide |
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

Renew reservations roughly every 45 seconds. A two-minute lapse releases a hold. A log-only start without a reservation stays confirmed for two hours and can be renewed. Use `swarm renew ID` while the job runs and `swarm finish ID` at completion. Check an unconfirmed process before retrying. `swarm board --clear-inactive` removes finished and unconfirmed rows only.

### Link an SSH job

Record both processes on the monitoring PC. The example assumes `$clientPid` and `$workerPid` are known, `ssh.exe` is running locally and `#2` in `swarm now --json` is the intended destination. Use the exact process names shown by the collectors. These declarations record a job that is already running.

```powershell
$run = @('--agent','Build','--session','build-47','--task','Load training data','--ssh-link','gpu-1')
$client = .\WinRes.exe swarm start --host 'This PC' --process ssh.exe --pid $clientPid @run --why 'Dispatch the job' --json | ConvertFrom-Json
$worker = .\WinRes.exe swarm start --host '#2' --process python3 --pid $workerPid @run --command-hint load_data.py --why 'Prepare input batches' --json | ConvertFrom-Json
```

Keep each returned `job_id` private. Finish it when that process ends. Use `swarm start ID` with the process and optional hints to attach to an existing reservation.

The desktop matches an active declaration by stable host, PID and exact executable name. It pins the first matching process start while the view is open. The agent and session identify the run. Use the same `--task` to sum one assignment across machines. Use different task names for different assignments within a run. Give every independent run a unique session. Labels are advisory and do not authenticate a caller.

`--ssh-link` is optional and needs `--pid`. Match a 1–48 character label of ASCII letters, digits, dots, dashes or underscores on exactly one outgoing `ssh` or `ssh.exe` client and one supervised remote process. Different parallel dispatches need different labels. If the exact pairing is unknown, leave it out. The grouping uses an explicit shared ID, following the [context propagation principle](https://opentelemetry.io/docs/concepts/context-propagation/). [OpenSSH connection sharing](https://man.openbsd.org/ssh_config.5#ControlMaster) allows several sessions to use one transport.

`--command-hint` also needs `--pid`. Use one recognized token such as `test` for `cargo` or `train.py` for `python3`. Omit it when uncertain. The board includes accepted hints, activity labels and link IDs in ordinary JSON. Private output omits them. Use a matching app and CLI build for these optional fields because older readers can reject unknown fields in the local files.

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
