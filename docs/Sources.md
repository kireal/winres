# Implementation and sources

## Design

WinRes takes its compact CPU, GPU and power overview from [macmon](https://github.com/vladkens/macmon/tree/73d58f51f609cc7c4285440a76e931dfd20f3e11). The resource panels, meters, paired traffic charts and sortable process list follow [btop](https://github.com/aristocratos/btop/tree/d6bc536030fb0485a0cc944f47a18ee61c258aa3). Both repositories were used as references. WinRes introduced the original Windows collectors, Byte, skyline, pixel glyphs and artwork. Later shared monitor features come from the sibling MacRes project.

The interface uses [Jersey 10](https://github.com/google/fonts/tree/main/ofl/jersey10) for pixel headings, [Geist](https://github.com/vercel/geist-font) for text and [JetBrains Mono](https://github.com/JetBrains/JetBrainsMono) for readings. Their Open Font License files are in `assets/fonts` and the packaged notices.

## MacRes parity

WinRes 0.6.2 adapts the [MacRes theme architecture](https://github.com/kireal/macres/pull/7) from [commit ef9311a](https://github.com/kireal/macres/tree/ef9311a0aba2cdd3edeb246b855540fcc686ac54). The sibling projects share their MIT license. WinRes is a standalone Windows x64 executable.

| Area | Windows implementation |
| --- | --- |
| Appearance | Each egui window owns its active design and lazily uploads textures. The five built-in packs share their JSON format with local packs in `%LOCALAPPDATA%\WinRes\Themes`. Cascade and the optional Fluent pack were created for WinRes. |
| Layout | Local tiles store their order, size and visibility separately from the active design. WinRes preserves the Windows GPU selector, HWiNFO status, taskbar behavior and WSL container support. |
| Charts, burst annotations, process grouping and Byte | Rust and egui. Windows image names, PID and creation time identify tasks. Recognized helpers can inherit an app family from a verified parent. |
| Tree, Usage and Tasks | WinRes uses the Windows parent PID, creation time and session ID from the same system snapshot. It checks process identity before linking branches. Known Windows build and test tools can identify an activity. Service grouping uses session zero after matching known apps. |
| Fleets | A bounded, local JSON snapshot under `%LOCALAPPDATA%`. Per-account file locking serializes updates. Worker trees, reports and labels stay out of the viewer and archive. |
| Background monitoring | [Shell_NotifyIconW](https://learn.microsoft.com/en-us/windows/win32/api/shellapi/nf-shellapi-shell_notifyiconw) adds a temporary icon to the [notification area](https://learn.microsoft.com/en-us/windows/win32/shell/taskbar). The Windows control pipe can restore a hidden window. |
| Per-thread clocks | The same PDH processor performance array supplies the aggregate and logical CPU estimates. Numeric group and CPU ordering matches load meters. Missing or duplicate rows suppress per-CPU estimates. |
| Swarm | One Windows OpenSSH child per active remote host. The board reuses local samples. Remote commands come from fixed embedded collectors. |
| History and agent board | Bundled SQLite, a bounded writer queue, Windows file locks, Windows uptime checks and a separate advisory job file. Recording defaults to off. |
| Viewer | Read-only loopback HTTP, Windows socket events, shared on-demand frames and a data-only dashboard. The monitor renders with OpenGL. |
| Settings and CLI | One GUI-subsystem EXE, account-scoped local named pipes, Windows system motion and `%LOCALAPPDATA%\WinRes`. |

Apple-only Metal, desktop menus and local Apple silicon telemetry stay on macOS. Windows keeps its native title bar controls, GPU providers, memory accounting, optional temperature sources and WSL container view. GPU memory figures use Windows dedicated and shared counters.

### Remote collector provenance

The [collector protocol](SwarmProtocol.md) and sources ship in the source ZIP. The Windows build embeds a universal Mac sampler so adding a supported Mac does not require Xcode on this PC. The Mac helper is never executed on Windows. The live app only sends a collector to hosts selected for monitoring.

- The [MacRes 0.6.0 ZIP](https://github.com/kireal/macres/releases/download/v0.6.0/MacRes-apple-silicon.zip) has SHA-256 `21b4d15ab1e7a322476bf95610c6a9113337e786d5b39665fe8d130c5ea959f6`. Its universal remote sampler matches the one embedded here. The 0.6.2 theme update leaves this sampler unchanged.
- The decompressed 119,920-byte universal helper has SHA-256 `b0ea523cecef287982d9ec333e046472b8ed22e5ea67377e6de17d76ac484475`. `build.ps1` verifies the compressed asset before packaging. The Mac dispatcher checks the received bytes and ad hoc signature. An ad hoc signature conveys no external publisher identity.
- To rebuild on a Mac with the Xcode toolchain, create an empty output directory and run `bash scripts/build-sampler.sh /path/to/output` from the source root. The source is `native/swarm.c` with `native/tasks.h` and `native/volume.h`. Different toolchains can produce different binaries. Treat both outputs as one reviewed change and rerun the Windows command-length and protocol tests.
- The SSH command must fit the [Windows process command line](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-createprocessw). Fixed POSIX scripts use LF line endings. The build removes indentation and whole-line comments from the Linux collector to fit the limit while keeping statement boundaries. A regression test budgets UTF-16 units including quoting and the destination. The local control pipe uses an explicit account ACL and rejects network clients. See [Microsoft’s named pipe access rules](https://learn.microsoft.com/en-us/windows/win32/ipc/named-pipe-security-and-access-rights).

## Windows data path

- The host thread reads Windows processor, memory, process, disk and network statistics. The process snapshot uses PID plus creation time to detect reuse. The optional extension is accepted only for recognized record layouts. [Microsoft system information](https://learn.microsoft.com/en-us/windows/win32/api/winternl/nf-winternl-ntquerysysteminformation) and [System Informer structure definitions](https://github.com/winsiderss/systeminformer/blob/master/phnt/include/ntexapi.h).
- Interface counters use stable LUIDs. The total favors hardware interfaces to reduce double counting of virtual routes. Disk rates prefer physical disk counters. A separate worker checks local fixed-drive capacity every 30 seconds so an unresponsive drive cannot block the sampling loop. [Windows IP Helper](https://learn.microsoft.com/en-us/windows/win32/api/netioapi/nf-netioapi-getiftable2) and [Performance Data Helper](https://learn.microsoft.com/en-us/windows/win32/perfctrs/using-the-pdh-functions-to-consume-counter-data).
- GPU usage comes from Windows engine counters matched to DXGI devices. Groups combine process activity by engine before choosing the busiest engine. Shared graphics allocations may be charged to multiple owners. [Microsoft’s GPU accounting guide](https://devblogs.microsoft.com/directx/gpus-in-the-task-manager/).
- Optional driver queries supply clocks, temperature, fan and board power where supported. [NVIDIA NVML](https://docs.nvidia.com/deploy/nvml-api/latest/api/group__nvmlDeviceQueries.html) and [AMD ADL SDK](https://github.com/GPUOpen-LibrariesAndSDKs/display-library).
- CPU power uses Windows meter readings. Package and physical core meters may overlap. The component subtotal excludes integrated GPU power and requires readings from every detected discrete board. [Windows Energy Meter Interface](https://learn.microsoft.com/en-us/windows-hardware/drivers/powermeter/energy-meter-interface).
- HWiNFO integration reads an existing local mapping under the producer’s mutex. It checks structure bounds and timestamps, and reconnects on later polls. It can supply CPU sensors, supported system or PSU meters and missing readings for a uniquely matched graphics card. [Shared Memory Interface v2](https://www.hwinfo.com/forum/threads/shared-memory-interface-v2.1032/) and [HWiNFO editions](https://www.hwinfo.com/licenses/).

### Temperature and system meters

The HWiNFO reader uses the original sensor names and checks both the legacy and extended UTF-8 unit fields. It selects an instantaneous die or package reading before a die average, then reports the hottest socket. A Tctl-only offset, a CCD or a SoC reading is insufficient. The Windows fallback accepts CPU-labelled zones and identifies them as ACPI zones. [HWiNFO temperature guidance](https://www.hwinfo.com/forum/threads/cpu-temp-sensors-explanation.5597/) and [Windows thermal zones](https://learn.microsoft.com/en-us/windows-hardware/design/device-experiences/examples--requirements-and-diagnostics).

Whole-PSU input takes precedence over output when both are available. Estimated input and component power rails cannot supply the system figure. A sum reported by the PSU is labelled as such. Platform power and PSU output need not equal wall power. [HWiNFO PSU readings](https://www.hwinfo.com/forum/threads/psu-monitoring-in-hwinfo-supported-psus-and-available-readings.9056/) and [Psys support](https://www.hwinfo.com/forum/threads/hwinfo-v8-24-released.10433/).

WinRes also checks for existing [LibreHardwareMonitor-compatible](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/blob/v0.9.4/LibreHardwareMonitor/WMI/Sensor.cs) or [OpenHardwareMonitor-compatible](https://github.com/openhardwaremonitor/openhardwaremonitor/blob/master/WMI/Sensor.cs) WMI publishers. A namespace alone does not indicate a running provider. [Newer LibreHardwareMonitor versions removed the built-in WMI publisher](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/commit/aaf65f5e0fea7fbb5c2e8c6b116826b455ea2c5f). Recognized PSU outputs include the [Corsair total watts register](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/blob/v0.9.4/LibreHardwareMonitorLib/Hardware/Psu/Corsair/CorsairPsu.cs) and compatible [MSI PSU Out](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/blob/master/LibreHardwareMonitorLib/Hardware/Psu/Msi/MsiPsu.cs) readings.

A dedicated worker queries local WMI at two-second intervals with a 30-second discovery interval for inactive publishers. Failed refreshes clear the previous reading. The WMI schema does not timestamp readings, so a publisher that continues serving frozen values is indistinguishable from a constant reading. Use `cargo test --locked local_wmi_smoke -- --ignored --nocapture` to check discovery.

The [main HWiNFO settings](https://www.hwinfo.com/forum/threads/settings-tab-not-opening.11030/) are available from its notification area icon. The maintainer describes [time and access limits](https://www.hwinfo.com/forum/threads/cpu-package-temperature-monitoring-through-shared-memory.11452/). The status in WinRes distinguishes a missing mapping from a Windows access error. WinRes does not elevate itself.

## Container data

WinRes reuses the Windows process sample to detect WSL. While the container list is active, one worker checks [running WSL distributions](https://learn.microsoft.com/en-us/windows/wsl/basic-commands) and the local Docker named pipe. No worker is scheduled for this view on a normal dashboard launch. The interval is independent of the dashboard refresh setting. Queries run with bounded output and time limits. Results are deduplicated by full ID. The first follow-up is scheduled after one second when there are cumulative counters, then after five seconds per refresh.

**WSL.** WinRes asks WSL for the running list before dispatch. A fixed shell command checks the local socket and live daemon PID, then uses [Docker’s container list](https://docs.docker.com/reference/cli/docker/container/ls/) with an explicit Unix socket. It reads [cgroup v2](https://docs.kernel.org/admin-guide/cgroup-v2.html) files in the default systemd and cgroupfs layouts. CPU and disk rates use elapsed time for that engine and that container’s full ID. First samples, counter resets and long gaps leave the corresponding rates blank. A configured memory ceiling is shown in details. The list and execution commands are separate, so a distro that stops between the two commands could restart. Internal Docker Desktop distributions are skipped.

**Windows.** WinRes checks for the local Docker pipe before looking for the machine-wide CLI in Program Files. It uses a [local daemon address](https://docs.docker.com/reference/cli/docker/#specify-daemon-host--h---host) and calls [Docker stats](https://docs.docker.com/reference/cli/docker/container/stats/) only after a successful nonempty listing. A failed stats call still permits a list of names and images. Docker Desktop controls its own [Resource Saver](https://docs.docker.com/desktop/use-desktop/resource-saver/) behavior.

Run `cargo test --locked live_container -- --ignored --nocapture --test-threads=1` to test the worker and UI against local engines. This prints counts and sensor availability without container or image names.

## How Byte decides what to say

Byte handles Docker and WSL questions separately. It uses the latest container snapshot while that list is open, with a separate CPU leader per engine. A request for a past interval includes a reminder that container history is unavailable. The question leaves the host interval unchanged.

The journal is bounded by time and count. It stores compact readings and the leading process names for selected counters. Its maximum size is 7,204 entries, including boundary samples. It does not collect process command lines, document names or network destinations.

- A busy period needs at least 20 consecutive seconds at 80% CPU, 85% GPU, 85% RAM or 90% VRAM. Byte reports the longest qualifying run for each metric.
- A transfer burst must reach three times the previous average over 15 to 60 observed seconds. Minimum rates are 0.5 MiB/s for network traffic and 8 MiB/s for disk traffic.
- A RAM change becomes a highlight after 30 seconds if it reaches both 512 MiB and 2.5% of usable memory. A change in memory use alone cannot diagnose a leak.
- Byte compares the most recent minute with the preceding minute when both have at least 55 seconds of data. A difference of at least 22 percentage points can lead the recap when there is no sustained event, RAM change or transfer burst to report.
- **Top apps** adds up the intervals in which an individual process ranked first in CPU or main GPU use. The executable name with the longest lead wins each category. For a sustained event, Byte calculates a separate leader over that event alone. Disk attribution sums bytes recorded while each executable led the read or write counter. This is a lower bound on its activity.
- Energy is a numerical estimate from watts multiplied by observed seconds and divided by 3,600. Byte excludes gaps longer than 7.5 seconds and resumption baselines. It selects one meter for the window, preferring the broadest scope with at least half the coverage of the best-observed meter. It never adds energy from incompatible meters. GPU statistics and temperature peaks follow the most recently observed main adapter.

### App patterns

The [process tracker](https://github.com/kireal/winres/blob/main/src/patterns.rs) keys each running instance by PID and creation time. It integrates readings into 30-second intervals in memory, using at most an hour of history per process. About every ten seconds the sampler ranks findings for 15, 30 and 60 minutes. It excludes the oldest interval if that interval straddles the cutoff. The duration shown with a finding reflects the data used to calculate it.

| Finding | Minimum evidence |
| --- | --- |
| RAM growth | A rise of at least 96 MiB and either 10% of the initial average or 256 MiB |
| CPU growth | A rise of at least 3 percentage points and either 30% of the initial average or 8 points, ending at 4% or higher |
| Sustained CPU | At least 60 seconds, averaging 5% or more of the PC’s capacity and above 3% for at least three quarters of the time |
| Sustained GPU | At least 60 measured seconds and 80% coverage, averaging at least 25% on the busiest engine and reaching 15% for at least three quarters of measured time |
| CPU bursts | At least three rises to 12% or higher in a minute or more of observation. Each needs a quiet period of at least four seconds at 3% or less. Sustained activity takes priority. |
| Large working set | At least 30 seconds in the last minute, averaging at least 512 MiB and either 6% of physical RAM or 2 GiB |
| Disk writes | At least 512 MiB in total and 1 MiB/s on average over at least 15 measured seconds. Generic I/O is excluded. |
| Network traffic | At least 256 MiB sent and received combined and 256 KiB/s on average over at least 15 measured seconds |

Growth requires at least three minutes of continuous readings. Byte compares the first and final thirds and requires the middle average to be 20–80% of the way between them. The most recent average must retain at least 60% of the rise. A pause, missing process sample or gap longer than 7.5 seconds breaks a trend. Transfer totals keep bytes actually observed on either side of a gap.

The tracker follows up to 2,048 processes, prioritizing existing instances when a snapshot is larger. Byte flags affected windows. The [overview](https://github.com/kireal/winres/blob/main/src/ui/byte/patterns.rs) limits repetition of the same app or type of finding. Direct questions and the process panel use all qualifying results. Exited processes drop out of the tracker. The separate host journal can still identify a past leader. Private snapshots omit app patterns.

## Rendering and verification

The native window uses eframe with the glow OpenGL renderer. Rust prepares chart geometry, UI and text on the CPU. The graphics driver paints the resulting meshes. The sampler runs independently of frame rate. Windows GPU counters, optional GPU hardware sensors and power meters run on separate workers. They share a deadline of 900 ms at startup and 180 ms on later samples. The counter snapshot survives optional sensor timeouts. Late replies are discarded, and each worker accepts at most one request at a time. The UI takes the latest snapshot while retaining history. The process list renders only visible rows. Chart movement is limited to a short transition after a reading. Dense curves retain local high and low values. Hover inspection uses the same time axis as the drawn curve.

The chart history holds a rolling hour with at most 7,203 samples, including guards for motion. At the fastest interval the plot can contain 7,201 observations. Two reusable buffers per active trace let the UI keep the previous snapshot while preparing the next. The renderer keeps local highs and lows in time order within each device pixel. It joins readings across missing intervals for visual continuity. The timestamps, hover values, statistics and Byte reports use the original observations. On resume, the sampler sends the new baseline and first measured interval together.

The in-memory benchmark runs each built-in theme. It uses synthetic readings for 620 processes, 32 logical processors and a GPU, with Byte open. It measures CPU-side layout and tessellation at 1760×930 and 3840×2160. It excludes sampling, OS window handling, the graphics driver and presentation. Run it on the target machine to compare changes under a similar background load.

```powershell
cargo test --release --locked ui::tests::measure_dashboard_frames -- --ignored --nocapture
```

The second benchmark starts the actual Windows collectors and Byte, then measures process CPU time at a one-second sampling interval. It runs a four-second warmup followed by 20 seconds with motion and 12 seconds with still charts. It runs without a window and does not measure GL presentation. Run this benchmark on its own because it measures the entire test process.

```powershell
cargo test --release --locked ui::tests::measure_live_monitor -- --ignored --nocapture --test-threads=1
```

On Windows builds that expose the recognized 64-bit process layout, run `cargo test --locked live_process_extension_reports_disk_and_network -- --ignored` to check support for separate disk and network counters.

To measure the tracker alone, run `cargo test --release --locked patterns::tests::measure_hour_at_half_second_cadence -- --ignored --nocapture`.

The regular tests cover device identity, resets, grouping, filters, sampling gaps, helper timeouts, simulated HWiNFO data, display scaling, chart geometry, keyboard navigation, process trends, PID reuse and a synthetic hour of activity.

### Local performance measurements

In an optimized 0.5.0 Windows run with a 32-thread processor, 20 samples and 160 headless frames consumed 0.6094 CPU seconds in 20.03 seconds with motion on and 607 processes. With motion off, 12 samples and 12 frames used 0.3438 CPU seconds in 12.01 seconds with 587 processes. These are 0.095% and 0.089% of total logical CPU time. They include the local collectors, Byte and frame preparation. They exclude the native window, driver presentation, viewer clients, remote connections and recording.

At 3840 × 2160 with one hour of synthetic history, median CPU preparation and tessellation took 0.475 ms without motion and 1.916 ms during transitions in the same run. A second run under load measured 0.664 and 2.745 ms. These measurements are machine-specific. They do not compare Windows hardware with a Mac.

A separate native-window comparison used a fresh profile per run, 1760 × 930, one-second sampling, one hour of chart history, grouped processes, GPU sensors and Byte. Over 19 seconds after warmup, both 0.3.1 and 0.5.0 measured 0.221% of total CPU with chart motion on. With motion off, 0.3.1 measured 0.098% and 0.5.0 measured 0.116%. Working sets ranged from 116.4 to 117.7 MiB. These short samples ran sequentially under a changing system workload.

A separate synthetic archive with 13 hosts, 10,080 minutes and five process leaders per minute took 1.06 seconds for a weekly report on this PC. An on-demand mirror encoding test used a 3520 × 1860 dashboard and took a median 9.32 ms. The mirror and report use worker threads. Run `cargo test --release --locked -- --ignored --test-threads=1 --nocapture` to include optional local hardware, container and benchmark checks.


On a Ryzen 9 9950X3D running Windows 11, a v0.3.0 run with Byte and smooth updates enabled took 0.4062 CPU seconds over 20.02 seconds for the live collectors and headless dashboard together. This is 0.063% of the machine’s 32 logical processors combined. The test prepared 161 frames and ended with 424 processes. The one-hour synthetic chart test measured 0.88 ms median frame preparation at 1760 × 930 and 2.32 ms at 3840 × 2160. These timings exclude native window presentation and OpenGL driver work.

In isolation, the app tracker took about 13 microseconds per sample for 512 simulated processes sampled twice a second for an hour. Its interval buffers allocated 4.5 MiB. Ranking all three time windows together took an average of 0.74 ms over 32 repetitions. These figures cover just the tracker and exclude other app memory and data collection.

#### Earlier measurements

On the development PC, a Ryzen 9 9950X3D with 32 logical processors running Windows 11, the following were the median frame preparation times across five runs. Each run used 12 warm-up frames followed by 100 measured frames per configuration, with transitions enabled. These timings measure elapsed time on the CPU side. The machine was also running unrelated workloads. They are useful for sizing the work involved in a redraw, and should not be interpreted as native frame rates.

| Dashboard | Chart window | Median | 95th percentile |
| --- | --- | --- | --- |
| 1760 × 930 | 1 minute | 1.28 ms | 1.68 ms |
| 1760 × 930 | 15 minutes | 1.18 ms | 2.58 ms |
| 3840 × 2160 | 1 minute | 0.67 ms | 1.48 ms |
| 3840 × 2160 | 15 minutes | 1.54 ms | 3.11 ms |

In a live-counter test of v0.1.0 on this machine at 1760 × 930, the test process used 0.3438 CPU seconds in 20.02 seconds with smooth updates and Byte active. That is 0.054% of the total capacity of 32 logical processors. It prepared 161 frames, collected 20 samples and ended with 530 processes in the table. With motion disabled the next 12.03 seconds used 0.2500 CPU seconds (0.065% of total capacity) for 12 frames and 12 samples. These short tests exclude startup and native window presentation. They measure different workloads and do not establish a precise difference between motion settings.

For v0.2.0, a separate run with all 7,201 in-window samples and motion enabled measured median frame preparation of 1.50 ms at 1760 × 930 and 2.08 ms at 3840 × 2160. The 95th percentiles were 2.53 ms and 3.50 ms respectively. In the live test with the default one-minute graph range, motion and Byte, the process used 0.3906 CPU seconds in 20.02 seconds, or 0.061% of this machine's total CPU capacity. This was a headless dashboard test. It excludes OpenGL presentation and external Docker and WSL processes. Performance varies with hardware, workload, driver and process count.
