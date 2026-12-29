---
name: winres
description: Use the local WinRes CLI on Windows to inspect resources, explain recent load, or record advisory jobs when requested.
---

# WinRes on Windows

Use an existing installation of WinRes 0.6.1 or newer. Resolve the executable from a user-supplied path, the project’s verified build or an existing trusted installation. Read the [CLI guide](../CLI.md) for the JSON contract. These examples use PowerShell with WinRes in the current directory.

## Check capacity

```powershell
.\WinRes.exe --version | Out-String
.\WinRes.exe swarm now --json --private | ConvertFrom-Json
.\WinRes.exe swarm load --since 15m --json --private | ConvertFrom-Json
.\WinRes.exe swarm place --profile rust-build --json --private | ConvertFrom-Json
```

Check the exit code, freshness, observation coverage and resource requirements. Report missing measurements explicitly. Ask for the resources the task actually needs. For long jobs, use `resolve --duration` to require historical evidence. If resolution declines, explain the missing evidence. Check platform, software, GPU and permissions separately before suggesting a machine.

## Explain activity

Use `swarm explain --since 1h --json`, `swarm apps --since 1h --json` or `swarm anomalies --since 24h --json` for explicit activity questions. Respect local privacy and avoid exposing identifiable names in shared output. Sampled CPU leaders are partial observations. Attribute an event only to the extent supported by the data.

## Record jobs when requested

Record only work the user has authorized. Keep labels short and non-sensitive. A successful reservation returns a job ID. Report the real process name and PID with `start`, use `renew` about every 45 seconds while monitoring that job and call `finish` when done. A missing check-in releases the hold after 120 seconds. Check the process before retrying work. Direct starts without a reservation expire after two hours without renewal. Use a distinct session per run. Supply optional hints or SSH links only for verified process pairs as described in [the CLI guide](../CLI.md#link-an-ssh-job). The board cannot launch, suspend or terminate any job.

Querying capacity does not authorize a connection or changes to recording, saved hosts or viewer settings. Use `--dry-run` to preview host and settings edits when appropriate. Never include a viewer link in output.
