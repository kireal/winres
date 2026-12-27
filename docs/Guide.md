# Using WinRes

## Start here

Open **WinRes.exe** directly or extract the portable ZIP first. It runs as a standard user. The app embeds its fonts, artwork and icon. It uses the graphics driver’s OpenGL support for drawing. No service, account or AI runtime is needed.

- **Hover over a graph** to inspect a sample. A fixed readout beside the graph shows the time and values. The marker follows the selected sample. After a missed reading, the line connects the last and next measurements. **No sample** indicates an interval without a reading.
- **Hover over the strip above Power** to check a logical CPU thread. Click the CPU panel or press `1` for the full grid. The CPU and Power graphs use the full width of their panels.
- **Click any panel** to expand it. Choose **30s**, **1m**, **5m**, **15m**, **30m** or **1h** in the panel header. Hover to compare the selected sample with **Current** in the table below. Use the GPU panel to select a device when several are present.
- **Click a process** for its parent, age, thread count, power estimates and resource breakdown. Click a heading to sort, then click again to reverse. Unavailable readings sort last.
- **Press C** or click **Containers** to switch between the process table and [running Docker containers](#containers).
- **Press B** to show or hide Byte. A narrow window or full process list opens Byte in a floating panel. Move the pointer across WinRes and watch Byte’s eyes and the little ship. Try the mug, plant, keyboard and monitors. Click Byte for a wave. A selected answer stays on screen. Click the speech bubble to resume automatic observations or skip to the next one.
- **Press F1** to adjust sampling and motion. The default interval is one second. Choose 0.5, 1, 2 or 5 seconds. For fewer redraws choose a longer interval and switch off **Smooth updates**. **Byte reactions** has its own switch and defaults to on. Byte still responds to the pointer between readings, even at five seconds. Disabling **GPU hardware sensors** avoids optional driver queries that may wake a discrete GPU.

## Check your download

The executable is unsigned. Download [SHA256SUMS.txt](https://github.com/kireal/winres/releases/latest/download/SHA256SUMS.txt) from the same [release](https://github.com/kireal/winres/releases) as your file. In PowerShell, open the folder containing the download and run the following command.

```powershell
Get-FileHash -Algorithm SHA256 .\WinRes.exe
```

Compare the full hash to the line for `WinRes.exe`, ignoring letter case. For the portable ZIP, use the ZIP filename and its own line in the checksum file. If they differ, discard the download and check the release version before trying again.

## Ask Byte

Try **What happened in the last 30 minutes?**, **Who was writing to disk?**, **RAM change**, **GPU memory**, **Energy 1h**, **GPU temperature** or **CPU 15m**. Click **Recap**, **I/O bursts**, **Top apps**, a highlighted event or a summary reading for more detail. Type `help` for examples.

Byte recognizes short questions with local rules. It reports observed peaks, busy periods, changes in load and RAM, transfer volumes and watt-hours. **Top apps** shows how long each leading executable topped the individual CPU or GPU readings. That duration differs from cumulative CPU time. A recap favors sustained activity over a brief recent change. Ask for “CPU peak” to see the highest reading instead. Several programs can be active at a peak. When Byte names a disk reader or writer, the byte count covers only the intervals when that process led. Temperature questions use the highest readings available in the window.

History starts when WinRes opens. Byte shows the time actually observed in the selected window. Averages, traffic and energy are weighted by elapsed time. Pauses and long gaps do not count. An asterisk indicates incomplete coverage for that reading. Byte uses the most recently observed main GPU and keeps energy readings from different meters separate. Host measurements, leading app names and summaries for running processes stay in memory for up to one hour. Closing WinRes clears this history. Questions stay on this PC.

### App patterns

Open **App Patterns** in Byte and choose **15 min**, **30 min** or **1 hour**. Each row shows one process, the measured change or load and the time observed. Click a row for Byte’s explanation, including its PID. Click the tab again for another finding. **Highlights** returns to the whole PC. Individual process details also show a finding when available.

| Ask Byte | What to look for |
| --- | --- |
| `Which apps are growing?` | A steady rise in CPU or RAM use across at least three minutes |
| `CPU bursts 30m` | Repeated CPU spikes separated by quiet periods |
| `Who is using a lot of RAM?` | A large recent working set |
| `Sustained GPU load` | A busy GPU engine over at least a minute |
| `Heavy disk writes` or `Bandwidth hogs` | Measured writes or combined network traffic |
| `CPU for example.exe` or `PID 1234` | Findings for a specific executable or instance, including those outside the short list |

Repeat a question to cycle through matching findings. Byte keeps a selected finding attached to that process even when the list reorders. If several processes share a name, use the PID from the table. Growing RAM use can reflect a cache or a larger workload. It does not prove a memory leak.

Byte checks about every ten seconds. Some findings can appear after 15–30 seconds. Sustained activity and bursts need at least a minute. After a pause, Byte starts a fresh trend. The overview shows up to twelve findings across different apps and metrics. **Partial list** means the 2,048-process tracking limit was reached during the selected window. [See the detection rules](Sources.md#app-patterns).

## CPU temperature and system power

Press `1` to see CPU load and per-core usage. The load graph fills the panel until a CPU sensor reports a temperature. WinRes then adds a gold graph in degrees Celsius and a row of statistics. If a sensor misses one reading, the graph stays in place and **Current** shows a dash. A second miss hides the temperature graph. WinRes never substitutes a motherboard, GPU, chipset or unnamed thermal zone for a CPU die sensor.

![Illustrative CPU detail panel showing separate load and temperature graphs](CPU.png)

*Example with simulated readings. The line above the per-core meters identifies the temperature sensor.*

If the temperature is missing, try these steps.

1. Open HWiNFO64 in **Sensors-only** mode, or open its **Sensors** window.
2. Right-click the HWiNFO icon by the clock. In its main **Settings**, enable **Shared Memory Support** and keep Sensors running. Windows may ask for administrator approval to start HWiNFO. WinRes itself runs as a standard user.
3. Press `F1` in WinRes and check the **HWiNFO** line. **Connected** means WinRes can read fresh data. **Running · no feed** means HWiNFO is open but the shared data is missing. **Access denied** means Windows blocked the reader. **Waiting for data** means WinRes is retrying the sensor snapshot. If sharing expires, enable it again. WinRes reconnects automatically. Press `1` to check the selected sensor.
4. Press `4` for Power. Check the **System** source. A digital PSU may need a separate monitoring connection. Many desktop power supplies do not report input or output watts to Windows.

HWiNFO can share supported CPU package, Ryzen die, system, platform and PSU readings. A compatible local WMI publisher can also provide CPU readings or supported PSU output. WinRes never launches those programs, installs a driver or changes their settings.

Ask Byte **CPU temperature** for the latest and highest reading, **total power** for the latest watts, **average watts 30m** for the observed average or **energy 30m** for watt-hours. Byte labels incomplete power coverage. A platform reading covers the components exposed by firmware. PSU input includes conversion losses. PSU output measures the power delivered to the PC.

## Containers

Press `C` or click **Containers** above the process list. Press `C` again to return with your process filter and sort intact. Press `F` for a full list. Click a heading to sort within each engine, or press `S` to change columns and `R` to reverse the order. Search by name, image, WSL distribution or the first characters of an ID. Hover over a row or use the arrow keys and `Enter` for details.

![Container list showing separate CPU, memory, disk and task columns](Containers.png)

*Example with fictional containers and simulated readings.*

Ask Byte **Which container leads CPU?**, **Docker memory** or **Which WSL container writes the most?** Byte compares the most recent readings within each engine. A paused view keeps its last snapshot. Leaving the view clears the container list and Byte’s summary. Container activity is excluded from the host history.

- **WSL.** WinRes looks for Docker Engine in running distributions. The usual system Docker installation needs an active daemon, its local socket, the Docker CLI and permission for your normal WSL user to list containers. Linux CPU uses 100% per virtual CPU, so one container can exceed 100%. Memory excludes inactive file cache when reported. PIDs include threads. Resource counters require a supported cgroup v2 layout.
- **Windows.** A running local Docker engine with a machine-wide Docker CLI can also supply containers. Docker Desktop can show Linux containers here. Windows container CPU uses a share of machine capacity. Docker rounds some numbers, particularly disk totals, so derived rates are approximate.
- **Refresh.** The first sample identifies running containers. A second sample supplies rates. After that, WinRes waits five seconds between checks. Switching away, pausing or minimizing stops new checks. A distro without a running daemon is rechecked at most once per minute while the view is open. Polling may keep a running distro active.
- **Scope.** There are no start, stop or delete controls. WinRes reads local container metadata and counters only. It does not request logs, commands or environment variables. Remote contexts, Podman and rootless Docker sockets are unsupported. Missing counters display a dash. [Collector details and limitations](Sources.md#container-data).

## Find a process

Use `/` or `Ctrl+F`. Type part of a name or a PID, or combine filters with spaces. All terms must match.

| Search | Result |
| --- | --- |
| `cpu>2 ram>1g` | Uses more than 2% of total CPU and 1 GiB of RAM |
| `gpu>0 vram>=512m` | Active GPU users holding at least 512 MiB |
| `net>50k` | More than 50 KiB/s sent and received together |
| `write>1m threads>=4` | Over 1 MiB/s of writes and at least four threads |
| `cpuw>5 gpuw<3` | Estimated CPU power over 5 W and measured GPU activity corresponding to under 3 W |
| `power>=1w` | At least one watt of combined estimated active power |

Other fields include `pid` and `read`. Byte units use powers of 1024. A filter on a missing counter does not match, including comparisons with zero. A dash means the reading was unavailable. A zero is an observed value. Grouping combines executables with the same name. The Count column sorts by the number of instances. In grouped view, PID filters can match any member. All PID conditions must apply to the same member. Resource filters apply to the displayed group totals.

## Controls

| Key | Action |
| --- | --- |
| `Space` | Pause or resume sampling |
| `1` through `6` | CPU, GPU, memory, power, network or disk details |
| `B` | Toggle Byte |
| `C` | Switch between processes and containers |
| `F` / `G` | Full list / group processes by name |
| `S` / `R` | Next sort key / reverse order |
| `W` | Cycle CPU, GPU and combined power sorting. Right-click the power heading to choose directly |
| `↑` `↓` / `Enter` | Select a row / open its details |
| `/` or `Ctrl+F` | Search the active list |
| `P` / `F11` | Always on top / fullscreen |
| `F1` / `Esc` | Settings / back |

The footer, Settings and the six detail panels share one graph range. WinRes keeps up to an hour of readings in memory even when a short range is selected. After a pause the graph stays in place until a fresh reading arrives, then connects the two observations. Paused time stays out of the averages. Byte’s analysis window is independent. WinRes saves changed display options on normal exit in `%LOCALAPPDATA%\WinRes\preferences.ini`. Delete this file with the app closed to restore the defaults.

## Reading the numbers

**Power.** Check the scope next to the watts. **System** requires a supported system meter, PSU reading or discharging battery. Open Power to see the source. PSU output, wall input and battery discharge measure different points. **CPU + GPU** is a subtotal of the CPU package and measured discrete graphics boards. Every discrete board must have a reading for this subtotal. Each GPU reading can cover the board or the graphics chip alone. Check the GPU detail view for the source. Other components and PSU losses can add to the draw. An integrated GPU can share package power and is never added twice. **CPU only** or **GPU only** means only that part was available.

**Process power.** The `~` marks an estimate. WinRes multiplies measured CPU core power by each process’s share of total CPU capacity. When core readings are incomplete, it uses package watts. It apportions discrete GPU board power by process activity. Idle power and unobserved activity can remain unassigned. Combined estimates include whichever components have readings. The process detail panel shows each component separately.

**CPU, RAM and graphics.** CPU percentages use total logical processor capacity. The clock estimate combines a reference frequency with Windows processor performance readings. Core meters in the power view refer to physical cores when exposed by the hardware. Cached memory overlaps other memory categories. Process working sets and GPU allocations can include shared pages. GPU load follows the busiest reported engine. The process list accounts for all adapters. A slow hardware sensor can leave watts, clock or temperature blank. Windows GPU load, memory and process counters update independently.

**Traffic and disk.** Network and Disk I/O show their current rates beside the title. In a small window, the downward arrow means download and the upward arrow means upload. R means read and W means write. Hover over the heading to see interface or drive names. Process network traffic combines both directions and Windows may charge some traffic to System. On Windows builds without recognized per-process disk and network counters, the table labels general I/O explicitly and leaves network unavailable. Physical disk throughput and bytes attributed to processes can differ due to caching. Capacity and free space refresh separately about every 30 seconds.

## Launch options

```powershell
.\WinRes.exe --view byte
.\WinRes.exe --view containers
.\WinRes.exe --view processes --size 1440x900
.\WinRes.exe --still --counters-only
.\WinRes.exe --snapshot .\dashboard.png --private --after 20
```

`--view` accepts `dashboard` (without Byte), `byte`, `processes`, `containers`, `cpu`, `gpu`, `memory`, `power`, `network`, `disk`, `settings` or `licenses`. `--size` uses logical pixels. `--still` starts with both chart smoothing and Byte reactions off. `--counters-only` disables optional vendor GPU probes. Explicit dashboard and Byte layouts, sensor or motion overrides and snapshot sessions leave saved preferences unchanged.

`--snapshot` saves one PNG after 10 seconds by default and exits. `--after` accepts 1 to 900 seconds. `--private` only affects snapshots. It masks process names and IDs, container and engine identifiers, image names, status messages and selected hardware labels. Review the picture before sharing it. Resource values, uptime, drive letters and other details can remain visible.

[Back to WinRes](../README.md) · [Sources and performance notes](Sources.md)
