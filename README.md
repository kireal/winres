# WinRes

[![Windows CI](https://github.com/kireal/winres/actions/workflows/windows.yml/badge.svg?branch=main)](https://github.com/kireal/winres/actions/workflows/windows.yml)

A pixel-art resource monitor for **Windows x64**, written in Rust. Follow live CPU, GPU, memory, power, network and disk activity, then ask Byte what happened while you were away.

**[Download WinRes.exe](https://github.com/kireal/winres/releases/latest/download/WinRes.exe)** · [Portable ZIP](https://github.com/kireal/winres/releases/latest/download/WinRes-windows-x64.zip) · [Releases and checksums](https://github.com/kireal/winres/releases/latest)

Open the EXE directly. No installer, administrator access or account is needed. Tested on Windows 11 x64 with OpenGL graphics. The build is unsigned. [Check your download](docs/Guide.md#check-your-download).

![WinRes with six resource panels, Byte’s activity recap and a sortable process table](docs/WinRes.png)

*WinRes showing 30 minutes of simulated activity. The readings, process names and icons in this preview are examples.*

## Try it

- **Inspect a chart.** Click any panel and choose a range from 30 seconds to one hour. Check per-core CPU use, a separate CPU temperature graph when available, GPU memory and per-drive traffic.
- **Find a process.** Press `/`, type `cpu>2 ram>1g`, then click a heading to sort. Press `G` to group by name or `W` to compare CPU, GPU and combined power estimates.
- **Inspect containers.** Press `C` to see running Docker containers grouped by WSL distribution or the local Windows engine. Filter, sort and inspect CPU, memory, disk rates and task counts where available. [See the container view](docs/Guide.md#containers).
- **Ask Byte.** Press `B` and try “What happened in the last 30 minutes?”, “Who was writing to disk?” or “How hot did the GPU get?” Byte uses local rules and up to an hour of in-memory history, starting when WinRes opens. With Containers open, ask “Which container uses the most memory?” for the latest reading. No model or network service is needed.
- **Tune the display.** Press `F1` to set the sampling interval, adjust motion or see license notices. `Space` pauses sampling.

**Missing CPU temperature or total power?** Press `1` or `4` to see the sensor source. WinRes can read [optional HWiNFO sensors](docs/Guide.md#cpu-temperature-and-system-power) when Windows lacks a reading. A whole-system reading needs a supported meter or a discharging battery. **CPU + GPU** is a component subtotal. Process watts are estimates.

[User guide](docs/Guide.md) · [Shortcuts](docs/Guide.md#controls) · [Process filters](docs/Guide.md#find-a-process) · [Launch options](docs/Guide.md#launch-options)

## Build or contribute

Use stable Rust for `x86_64-pc-windows-msvc`, Visual Studio C++ Build Tools and the Windows SDK. From PowerShell in the repository root, run the following.

```powershell
cargo run --release --locked
```

Run `.\build.ps1 -Check` to check formatting, run Clippy and tests and package the app in `dist`. [Windows CI](https://github.com/kireal/winres/actions/workflows/windows.yml) produces a standalone EXE for pushes to main and pull requests.

[Contributing](CONTRIBUTING.md) · [Implementation and benchmarks](docs/Sources.md) · [Report an issue](https://github.com/kireal/winres/issues)

Released under the [MIT license](LICENSE). Fonts and dependencies retain their [own licenses](THIRD-PARTY.txt).
