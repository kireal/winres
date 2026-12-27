# WinRes

[![Windows CI](https://github.com/kireal/winres/actions/workflows/windows.yml/badge.svg?branch=main)](https://github.com/kireal/winres/actions/workflows/windows.yml)

A pixel-art resource monitor for **Windows x64**, written in Rust. Follow live CPU, GPU, memory, power, network and disk activity, then ask Byte what happened while you were away.

**[Download WinRes.exe](https://github.com/kireal/winres/releases/latest/download/WinRes.exe)** · [Portable ZIP](https://github.com/kireal/winres/releases/latest/download/WinRes-windows-x64.zip) · [Releases and checksums](https://github.com/kireal/winres/releases/latest)

Open the EXE directly. No installer, administrator access or account is needed. Tested on Windows 11 x64 with OpenGL graphics. The build is unsigned. [Check your download](docs/Guide.md#check-your-download).

![WinRes showing six resource panels and a sortable process table. Byte spotted a 1.08 GiB rise in an app’s average RAM use.](docs/WinRes.png)

*WinRes showing 30 minutes of simulated activity. The readings, process names and icons in this preview are examples.*

## Try it

- **Inspect a chart.** Hover to see a reading in a fixed spot beside the graph. Click the panel to compare a past sample with the current reading over 30 seconds to one hour. Hover over a meter just above Power to check one CPU thread.
- **Find a process.** Press `/`, type `cpu>2 ram>1g`, then click a heading to sort. Press `G` to group by name or `W` to compare CPU, GPU and combined power estimates.
- **Inspect containers.** Press `C` to see running Docker containers grouped by WSL distribution or the local Windows engine. Filter, sort and inspect CPU, memory, disk rates and task counts where available. [See the container view](docs/Guide.md#containers).
- **Ask Byte.** Press `B` and try “What happened in the last 30 minutes?” or “Which apps are growing?” Open [App Patterns](docs/Guide.md#app-patterns) for rising RAM or CPU use, recurring bursts and heavy activity by process. Ask about a specific app with `CPU for example.exe` or `PID 1234`. Byte uses local rules and up to an hour of history in memory. Closing WinRes clears it.
- **Say hello.** Move across Byte’s desk, hover over the plant or mug, then click Byte for a wave. Click the speech bubble to return to automatic updates. In `F1`, **Byte reactions** works independently of **Smooth updates**.
- **Tune the display.** Press `F1` to set the sampling interval, adjust motion or see license notices. `Space` pauses sampling.

**Hardware sensors.** The CPU panel shows temperature only when a reading is available. Press `F1` for sensor status or `4` for power sources. WinRes can read [optional HWiNFO sensors](docs/Guide.md#cpu-temperature-and-system-power). Whole-system watts require a supported meter or a discharging battery. **CPU + GPU** is a component subtotal. Process watts are estimates.

[User guide](docs/Guide.md) · [Shortcuts](docs/Guide.md#controls) · [Process filters](docs/Guide.md#find-a-process) · [Launch options](docs/Guide.md#launch-options)

## Build or contribute

Use stable Rust for `x86_64-pc-windows-msvc`, Visual Studio C++ Build Tools and the Windows SDK. From PowerShell in the repository root, run the following.

```powershell
cargo run --release --locked
```

Run `.\build.ps1 -Check` to check formatting, run Clippy and tests and package the app in `dist`. [Windows CI](https://github.com/kireal/winres/actions/workflows/windows.yml) produces a standalone EXE for pushes to main and pull requests.

[Contributing](CONTRIBUTING.md) · [Implementation and benchmarks](docs/Sources.md) · [Report an issue](https://github.com/kireal/winres/issues)

Released under the [MIT license](LICENSE). Fonts and dependencies retain their [own licenses](THIRD-PARTY.txt).
