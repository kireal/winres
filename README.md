# WinRes

[![Windows CI](https://github.com/kireal/winres/actions/workflows/windows.yml/badge.svg?branch=main)](https://github.com/kireal/winres/actions/workflows/windows.yml)

A pixel-art resource monitor for **Windows x64**, written in Rust. Follow this PC’s CPU, GPU, memory, power, network and disks. Use Swarm to compare machines and ask Byte what changed.

**[Download WinRes.exe](https://github.com/kireal/winres/releases/latest/download/WinRes.exe)** · [Portable ZIP](https://github.com/kireal/winres/releases/latest/download/WinRes-windows-x64.zip) · [Releases and checksums](https://github.com/kireal/winres/releases/latest)

Open the EXE directly. No installer, administrator access or account is needed. Tested on Windows 11 x64 with OpenGL graphics. The build is unsigned. [Check your download](docs/Guide.md#check-your-download).

![WinRes showing six resource panels, a sortable process table and Byte investigating a sustained CPU spike](docs/themes/night-dashboard.png)

*The previews use simulated readings, machine names, jobs and icons.*

## Pick a theme

WinRes 0.6.2 adds five themes. Press `F1` and select a portrait. **Night Pixel** stays the default. **Cascade**, designed for Windows, pairs a mountain lake with Skye the blue jay. Press `Ctrl+B` and ask “Which apps are growing?”

[![Cascade with Skye, showing live-style readings above a sortable process table](docs/themes/cascade-dashboard.png)](docs/Themes.md)

[Fluent for Windows](docs/Themes.md#add-fluent) · [Expanse](docs/themes/expanse-dashboard.png) · [Winamp Classic](docs/themes/winamp-dashboard.png) · [Studio](docs/themes/studio-dashboard.png) · [Theme guide and gallery](docs/Themes.md) · [Make a theme](themes/README.md)

Choose **Layout** or press `Ctrl+L` to move, resize or hide charts. Try **Transfers** to put network and disk side by side. Switching themes keeps your layout, readings and selected time range.

## Try it

- **Inspect a chart.** Hover to see a reading in a fixed spot beside the graph. Click the panel to compare a past sample with the current reading over 30 seconds to one hour. Hover over a meter above Power to check a thread’s load and estimated clock. Press `1` for the [full CPU grid](docs/themes/night-cpu.png). In any detail view, **Top processes** ranks processes by that resource.
- **Find a process.** Press `/`, type `cpu>2 ram>1g`, then click a heading to sort. Press `G` to group apps and helpers or `W` to compare CPU, GPU and combined power estimates.
- **Follow a task.** Press `T` to open the [process tree](docs/Guide.md#follow-a-process-tree). Choose **Usage** to graph an app and its helpers or **Tasks** to see what each agent is running. Ask Byte `Which task uses the most RAM?` or open [Tasks now](docs/SwarmAnalytics.md#report-on-tasks) with `Ctrl+R`.
- **Inspect containers.** Press `C` to see running Docker containers grouped by WSL distribution or the local Windows engine. Filter, sort and inspect CPU, memory, disk rates and task counts where available. [See the container view](docs/Guide.md#containers).
- **Ask Byte.** Press `Ctrl+B` and try “What happened in the last 30 minutes?” or “Which apps are growing?” Use the arrow beside a finding to inspect the named process. Open [App Patterns](docs/Guide.md#app-patterns) for rising RAM or CPU use, recurring bursts and heavy activity by process. Ask about a specific app with `CPU for example.exe` or `PID 1234`. On This PC, Byte uses local rules and up to an hour of history in memory. Quitting WinRes clears this session.
- **Say hello.** Move across Byte’s desk, hover over the plant or mug, then click Byte for a wave. Click the speech bubble to return to automatic updates. In `F1`, **Byte reactions** works independently of **Smooth updates**.
- **Tune the display.** Press `F1` to set the sampling interval, adjust motion or see license notices. `Space` pauses sampling.
- **Keep recording in the background.** Click **X** or press `Ctrl+W` to hide WinRes. Click the notification icon or reopen the EXE to return. **Ctrl+Q** quits.

**Hardware sensors.** The CPU panel shows temperature only when a reading is available. Press `F1` for sensor status or `4` for power sources. WinRes can read [optional HWiNFO sensors](docs/Guide.md#cpu-temperature-and-system-power). Whole-system watts require a supported meter or a discharging battery. **CPU + GPU** is a component subtotal. Process watts are estimates.

[User guide](docs/Guide.md) · [Shortcuts](docs/Guide.md#controls) · [Process filters](docs/Guide.md#find-a-process) · [Launch options](docs/Guide.md#launch-options)

## Compare machines

Press `Ctrl+K` and choose **Add Host** to monitor a Mac, Linux machine or Windows PC through WSL. Use an SSH login you already trust. Switch to **Swarm** at the top for a combined dashboard. The CPU percentage accounts for each machine’s capacity. Click a row to open that machine’s charts, busiest processes and optional Docker view.

![Six simulated hosts sharing one Swarm dashboard with per-host readings, a CPU leaderboard and Byte’s capacity summary](docs/SwarmOverview.png)

**WinRes starts with no saved hosts, recording off and the web viewer disabled.** Your regular charts and Byte’s local observations work without a database. To compare sessions, open **F1 → History** and choose **Load only** or **Load + processes**. Inspect the last hour, day or week with `Ctrl+R`.

[Trace a task across machines](docs/Guide.md#tasks-across-machines) or compare workers from your own scheduler in [Fleets](docs/Guide.md#monitor-a-fleet). Send a complete JSON snapshot with `swarm sync`. Only fresh running workers count toward fleet totals.

![A simulated Windows desktop with Byte identifying the busiest task and grouping work by agent](docs/Tasks.png)

- [Swarm setup](docs/Guide.md#swarm) covers connection behavior and supported collectors.
- [Swarm reports and the agent board](docs/SwarmAnalytics.md) show how to replay a spike, compare capacity and track jobs.
- [Read-only viewer](docs/Viewer.md) lets you inspect graphs in a browser. It binds to this PC’s loopback address only.

## Use from PowerShell

Preview a theme with `.\WinRes.exe --theme cascade`. To save one for future launches, run `.\WinRes.exe theme set cascade | Out-String`. [More theme commands](docs/CLI.md#choose-a-theme).

The same EXE also runs [CLI commands](docs/CLI.md). These examples assume the EXE is in the current directory. Piping a GUI executable makes interactive PowerShell wait for the result. For history queries, enable recording first and let WinRes collect samples.

```powershell
.\WinRes.exe settings status --json | ConvertFrom-Json
.\WinRes.exe swarm load --since 15m --json | ConvertFrom-Json
.\WinRes.exe swarm explain --since 1h | Out-String
.\WinRes.exe swarm place --profile rust-build --json | ConvertFrom-Json
```

The CLI can also preview host edits, configure the open window and coordinate advisory capacity reservations. Scheduling and launching workloads stay with you.

## Build or contribute

Use stable Rust for `x86_64-pc-windows-msvc`, Visual Studio C++ Build Tools and the Windows SDK. From PowerShell in the repository root, run the following.

```powershell
cargo run --release --locked
```

Install Git for Windows for the collector shell tests. Run `.\build.ps1 -Check` to check formatting, run Clippy and tests and package the app in `dist`. [Windows CI](https://github.com/kireal/winres/actions/workflows/windows.yml) produces a standalone EXE for pushes to main and pull requests.

[Contributing](CONTRIBUTING.md) · [Implementation and benchmarks](docs/Sources.md) · [Report an issue](https://github.com/kireal/winres/issues)

WinRes shares its monitor UI, Swarm protocol and analysis code with [MacRes](https://github.com/kireal/macres). See [implementation notes](docs/Sources.md#macres-parity) for Windows adaptations and collector provenance.

Released under the [MIT license](LICENSE). Fonts and dependencies retain their [own licenses](THIRD-PARTY.txt).
