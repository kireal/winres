# Using WinRes

## Start here

Open **WinRes.exe** directly or extract the portable ZIP first. It runs as a standard user. The app embeds its fonts, artwork and icon. It uses the graphics driver’s OpenGL support for drawing. No service, account or AI runtime is needed.

- **Hover over a graph** to inspect a sample. A fixed readout beside the graph shows the time and values. The marker follows the selected sample. After a missed reading, the line connects the last and next measurements. **No sample** indicates an interval without a reading.
- **Hover over the strip above Power** to check a logical CPU thread. A clock, when available, estimates active frequency over the measurement interval. Blank or dashed clocks mean the performance counter was unavailable. Click the CPU panel or press `1` for the full grid. The CPU and Power graphs use the full width of their panels.
- **Click any panel** to expand it. Choose **30s**, **1m**, **5m**, **15m**, **30m** or **1h** in the panel header. Hover to compare the selected sample with **Current** in the table below. Use the GPU panel to select a device when several are present.
- **Click a process** for its parent, age, thread count, power estimates and resource breakdown. Click a heading to sort, then click again to reverse. Unavailable readings sort last.
- **Press C** or click **Containers** to switch between the process table and [running Docker containers](#containers).
- **Press B** to show or hide Byte. A narrow window or full process list opens Byte in a floating panel. Move the pointer across WinRes and watch Byte’s eyes and the little ship. Try the mug, plant, keyboard and monitors. Click Byte for a wave. A selected answer stays on screen. Click the speech bubble to resume automatic observations or skip to the next one.
- **Press F1** to adjust sampling and motion. The default interval is one second. Choose 0.5, 1, 2 or 5 seconds. For fewer redraws choose a longer interval and switch off **Smooth updates**. **Byte reactions** has its own switch and defaults to on. Byte still responds to the pointer between readings, even at five seconds. Disabling **GPU hardware sensors** avoids optional driver queries that may wake a discrete GPU.

### Choose a theme

Press `F1` and pick a portrait. The dashboard, tooltips, detail charts and companion update together. Your choice is saved on this PC. With a local theme installed, use the page controls beside **Theme** to see it. Reselect it to reload edited files.

[See all five themes](Themes.md). Byte is the default guide. The same controls and questions work with Vega, Riff, Skye and Quill. `Ctrl+B` focuses the question box. `B` opens or hides the current guide. Settings shows the active guide’s name next to the reactions switch.

### Arrange the dashboard

Choose **Layout** at the bottom of the window or press `Ctrl+L`. Drag a tile to change its position and drag its edge to resize. Use the tile menu to hide a graph and **Add back** to restore it. The process table fills the space left by hidden graphs. The layout belongs to **This PC** across all themes. Swarm retains its combined view.

- **Presets** offers Reset, Essentials, Compute, Transfers and Processes only.
- Use `←` or `→` to select a tile, `Shift` with an arrow to move it, `+` or `−` to resize it and `Delete` to hide it. `A` moves focus to **Add back**.
- `Ctrl+Z` undoes an edit. `Ctrl+Y` or `Ctrl+Shift+Z` redoes it. **Done** or `Ctrl+Enter` applies the layout. **Cancel** or `Esc` discards the draft.

### Keep monitoring in the background

Click **X** or press `Ctrl+W` to hide the monitor in the Windows notification area. Current sampling and any enabled recording continue. Click the WinRes icon, use **Show** in its menu or reopen the EXE without arguments to restore the window. Check the overflow area if the icon is hidden. If the icon cannot be created WinRes minimizes instead. To exit, use `Ctrl+Q`, `Alt+F4` or **Quit** on the icon. Exit the old version before replacing the EXE.

## Check your download

The executable is unsigned. Download [SHA256SUMS.txt](https://github.com/kireal/winres/releases/latest/download/SHA256SUMS.txt) from the same [release](https://github.com/kireal/winres/releases) as your file. In PowerShell, open the folder containing the download and run the following command.

```powershell
Get-FileHash -Algorithm SHA256 .\WinRes.exe
```

Compare the full hash to the line for `WinRes.exe`, ignoring letter case. For the portable ZIP, use the ZIP filename and its own line in the checksum file. If they differ, discard the download and check the release version before trying again.

## Inspect a burst

In any chart detail, choose **Top processes** to open the full local process list ranked by that resource. Disk selects reads or writes according to the higher current rate. The ranking follows live process counters even when you inspect an earlier chart sample.

Look for a labeled peak on a quiet CPU, GPU, network or disk chart. Hover over the label to see the peak, its earlier baseline and any coincident local process activity. A busy process at the same time is a clue. Several processes can contribute to one spike.

## Ask Byte

Try **What happened in the last 30 minutes?**, **Who was writing to disk?**, **RAM change**, **GPU memory**, **Energy 1h**, **GPU temperature** or **CPU 15m**. Click **Recap**, **I/O bursts**, **Top apps**, a highlighted event or a summary reading for more detail. Type `help` for examples.

Use the arrow beside a finding to inspect the process Byte names. When the exact instance is unavailable you may see matching names instead. Ask for a recent interval such as `CPU 15m`. Byte explains when a clock time or calendar day is unavailable. Open [the report](SwarmAnalytics.md) to explore earlier recorded samples.

Byte recognizes short questions with local rules. It reports observed peaks, busy periods, changes in load and RAM, transfer volumes and watt-hours. **Top apps** shows how long each leading executable topped the individual CPU or GPU readings. That duration differs from cumulative CPU time. A recap favors sustained activity over a brief recent change. Ask for “CPU peak” to see the highest reading instead. Several programs can be active at a peak. When Byte names a disk reader or writer, the byte count covers only the intervals when that process led. Temperature questions use the highest readings available in the window.

On **This PC**, Byte’s session starts when WinRes opens. Byte shows the time actually observed in the selected window. Averages, traffic and energy are weighted by elapsed time. Pauses and long gaps do not count. An asterisk indicates incomplete coverage for that reading. Byte uses the most recently observed main GPU and keeps energy readings from different meters separate. Host measurements, leading app names and summaries for running processes stay in memory for up to one hour. Quitting WinRes clears that in-memory session. The separate [Swarm archive](#history) starts off. Questions stay on this PC.

### App patterns

Open **App Patterns** in Byte and choose **15 min**, **30 min** or **1 hour**. Each row shows one process, the measured change or load and the time observed. Click a row for Byte’s explanation, including its PID. Click the tab again for another finding. **Highlights** returns to the whole PC. Individual process details also show a finding when available.

| Ask Byte | What to look for |
| --- | --- |
| `Which apps are growing?` | A steady rise in CPU or RAM use across at least three minutes |
| `CPU bursts 30m` | Repeated CPU spikes separated by quiet periods |
| `Who is using a lot of RAM?` | A large recent working set |
| `Sustained GPU load` | A busy GPU engine over at least a minute |
| `Heavy disk writes` or `Bandwidth hogs` | Measured writes or combined network traffic |
| `CPU for example.exe`, `RAM for “My App” 30m` or `PID 1234` | Findings for a specific executable or instance, including those outside the short list |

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

## Swarm

The **Swarm** tab in the list and the **Swarm** switch above the charts serve different purposes. Use `Ctrl+K` or `M` to open the machine list below the local panels. Switch the top bar to **Swarm** for combined CPU, RAM, disk, network, a cross-host process ranking and Byte’s Swarm questions.

### Add a host

1. Use a destination you already manage and trust. Confirm you can log in with the Windows OpenSSH client without a password prompt. Verify a new host’s identity independently before trusting it. WinRes never accepts an unknown or changed host key for you.
2. Open **Swarm → Add Host**. Enter a saved SSH alias, a name or an address, optionally with a username. Use an SSH alias for custom ports. A short display label keeps addresses out of the table.
3. Choose **Mac or Linux** for a Mac, Linux machine or Linux guest. Choose **Windows via WSL** for an SSH login into WSL that should measure the Windows host. That option requires working Windows interop and access to Windows PowerShell from the guest.
4. Wait for the baseline and the next sample. Click a machine for its charts and process leaders. Click **Containers** in a detail to opt in to that machine’s Docker view. The local **Containers** tab works independently.

The app uses `%SystemRoot%\System32\OpenSSH\ssh.exe` with non-interactive login and strict host checks. Your existing SSH configuration applies. No remote agent installation is required. Linux uses a fixed collector with `/proc`, `awk`, `timeout` and `dd`. A Mac running macOS 13 or later receives a temporary universal helper. The remote launcher verifies its digest and ad hoc signature before starting it as the login user. Read the [collector protocol](SwarmProtocol.md) before adding machines you manage.

### Reading the combined view

Machines are sampled only while the Swarm list or combined view is selected, including when the window is covered. **F1 → History → While WinRes is open** extends sampling to other views. `Space` pauses collection. Leaving Swarm with the default setting disconnects the remote collectors. Remove a machine to stop monitoring it. Earlier recordings remain available.

**Delayed** means an expected reading is late. **Offline** indicates the collector cannot reach the machine. Hover over a status for details.

Combined CPU uses each reporting machine’s logical capacity. A process’s **Swarm CPU** is its share of total measured capacity. The combined dashboard avoids double-counting recognized nested machines. Check the host count and hover for contributors. Missing readings, stale connections and unknown capacities can change which machines contribute. Inspect an individual row before interpreting a change in the total.

### Tasks across machines

Choose **Tasks** next to **Usage** on the Swarm dashboard, or press `G` from the process ranking. The busiest tasks appear first. Each row names the work, the agent and the machines involved. The totals at the bottom cover the listed tasks. Click **CPU cores** or **RAM** to change the order.

Select a task, then a machine under it to graph its contribution. Click it again to see the whole task. Filter by task, activity, agent, session or host.

**Reported** means the launcher supplied the task name through the [agent board](CLI.md#link-an-ssh-job) or a [fleet report](CLI.md#report-worker-processes). **Inferred** means WinRes recognized a tool or command hint. A bare interpreter can appear as **Python job** with **Unknown purpose**. Grouping runs locally in Rust and needs no model login. WinRes does not send process data to an AI service.

**Shared overhead** covers a launcher or shell that supports several assignments. **Other agent use** combines assistants and helpers with no clear assignment. Both contribute to the totals and stay out of the task count. Open **Process trees** for individual helpers and idle SSH connections.

The totals cover active, measured work. A core is one logical CPU at full load. `~` marks incomplete readings and `—` means no measurement. [Measurement details](#reading-the-numbers) explain memory limitations.

Open **Task report** to [compare the personal Swarm with one machine](SwarmAnalytics.md#report-on-tasks). The report separates overhead from task totals. **Freeze** holds the readings while you compare machines. **Copy text** exports all tasks in the selected scope.

### Trace a run between machines

Choose **Run tree** on an expanded task to see the underlying run. Its total can be higher because it includes the launcher and its other tasks. Choose **Back** or press `Esc` to restore the breakdown. On the Swarm dashboard, choose **More → Process trees**. **Top 5** shows paths to the five CPU leaders. **Groups** shows the global tree. Use **Trees** above the host list for the full browser, or **Process tree** in one machine’s details.

Choose **More → By launcher** in the full tree to see each process and its host. Folding a branch keeps its totals. The dashboard tree shows a share of Swarm CPU. The full grouped tree shows branch cores and RAM. A single process’s CPU percentage is relative to its own host.

A shared agent and session put reported branches together. **Linked** means the agent supplied a matching SSH label. **Inferred** marks one possible hop when a reported run contains one unambiguous client and server branch. With several candidates the branches stay side by side. An unreported SSH session stays separate. Identical process names and PIDs on other machines never establish a link. Use a unique session per run.

These desktop views pause the whole [browser viewer](Viewer.md), including Explore. Opening them requests the current tree over the existing sampler connection. The tree itself is held in memory. The [recording setting](#history) still controls sampled leader history.

### Monitor a fleet

Choose **Swarm → Fleets** to see separate groups reported by agents. The button appears within a few seconds of the first report. **Personal** opens the combined dashboard for This PC and saved SSH hosts. Select a fleet on the left to inspect its latest report. The most recently updated fleet opens first. Switch between fleets without changing your saved hosts.

![A synthetic render fleet with progress, load, memory and last contact times](Fleets.png)

Click **Stale** to find overdue workers, or choose a state and sort by **Age**, **Progress**, **CPU** or **Memory**. The sheet checks for updates every two seconds. A dash means a reading is unavailable. A stale row keeps its last state and measurements for reference. Only fresh running workers contribute to totals. A stale worker may still be running.

Choose **Tasks** on a fleet that [reports worker processes](CLI.md#report-worker-processes). The same summary and tree controls work inside the selected fleet. Only fresh running workers contribute to task costs. **Workers** restores the worker list. State filters stay in place when their counts change. Choose **All** to clear a filter.

Ask the agent supervising your launcher to [publish a snapshot](CLI.md#monitor-a-fleet) on each successful status check. WinRes keeps the latest report until the agent replaces or forgets it. These workers stay out of personal charts, history, Byte, job placement and the browser viewer. Opening Fleets pauses viewer sharing.

### History

**F1 → History** controls an optional local SQLite archive. **Off** is the default and keeps any older recordings. **Load only** records resource totals, machine identity and coverage. **Load + processes** additionally samples the busiest executable names. No questions or command lines enter the archive. Anyone running software as your account can read these files.

Open the [Swarm report](SwarmAnalytics.md) with `Ctrl+R` to compare timelines for 1 hour, 24 hours or 7 days. **Refresh** reads the latest completed minutes. For shorter intervals, use the [CLI](CLI.md). **Clear history** deletes the saved measurements after confirmation. See [storage and retention](CLI.md#storage-and-privacy) for exact scope.

### Browser viewer

Use **F1 → Viewer** to start a [read-only viewer](Viewer.md) for this session. A private link lets its holder inspect recent readings and mirror permitted views. Keep it private. The server listens only on `127.0.0.1`. Using it on another device requires a separate private connection you control.

## Find a process

Press `G` to group by application. Known Windows apps group with recognized helpers and matching command trees. Other executables group by name. Open a group and choose **Show processes** for its members. Parent and start times help distinguish recycled process IDs.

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

### See what uses CPU and memory

Choose **Usage** in **Processes** or on your personal **Swarm** dashboard. Switch between **This PC** and **Swarm** to compare the same view at both scales.

The Swarm card keeps **Usage** and **Tasks** side by side. Choose **Usage** to see which apps and agents are busy, or **Tasks** to see what they are doing. **More** opens the choices for **Process trees** and **Top processes**. The expand icon stays at the far right.

The summary normally shows the five largest groups and combines smaller groups under **Other**. **Top usage** ranks each group by its larger share of measured CPU or RAM. The order changes gradually while the numbers and bars show current readings. Click **CPU cores** or **RAM** to sort by that reading alone. Open a row to see the work on each machine. Click **Other** for the full list.

Workers reporting the same agent and session appear together across machines. Elsewhere, Usage groups related processes by app or tool name and collects local system services under **Windows services**. Two programs with the same name can share a row even if they belong to independent jobs. Choose **Tasks** for a breakdown by assignment and **Tree** for individual launchers.

Only live, contributing hosts count toward the totals. The bars show shares of the measured processes in view. Summed process memory can count shared pages more than once.

### Graph a group

In **Usage**, click an app or agent. The graphs below the list follow that group across its machines. On a narrow panel, open the larger window for the breakdown. Click a machine or activity to isolate its contribution. Click it again, **Group total** or **Back** to restore the group.

Hover over any graph to compare all readings at the same moment. Choose **More → Freeze** in the toolbar or **Freeze** in the detail window to hold the view. WinRes keeps up to five minutes of samples in memory while monitoring the view. A newly tracked group starts with its first reading. A gap means no measurement.

**PC I/O** adds reads and writes. **PC power ~** estimates power from CPU and GPU activity. Both cover only the selected processes on **This PC** and appear when counters are available. Select a remote activity to see its CPU and RAM alone.

For a local app and its helpers, open **Processes**, press `G` and click the app to see the same graphs in **Group Details**.

### Follow a process tree

Choose **Tree** in Processes or press `T`. The charts stay in place. **Process** restores your list, filter and grouping. Press `F` to make the table larger. **Show tree** in a process inspector opens that branch. Use **More → Agent tools** to find known launchers such as Claude or Codex with their parents and children. Open **Tasks** to summarize their work.

Click the small plus or minus to open or close a branch. Click a process name to focus its ancestry and children. **Back** or `Esc` restores the previous view. Search by name, PID or activity such as `Build`. Paths to matches stay open. Choose **More → Expand all** or **More → Collapse all** to change every branch.

A branch includes its own usage and the usage of all visible and folded descendants. A PID identifies a process on one host at a particular start time. A detached child can lose its parent, and several logical agents inside one process share one set of measurements.

## Controls

| Key | Action |
| --- | --- |
| `Space` | Pause or resume sampling |
| `1` through `6` | CPU, GPU, memory, power, network or disk details |
| `B` / `Ctrl+B` | Toggle the guide / focus its question box |
| `Ctrl+L` | Edit the local dashboard layout |
| `Ctrl+9` | Open local App Patterns |
| `M` / `Ctrl+K` | Toggle the machine list / open Swarm |
| `Ctrl+R` | Open the report for live tasks or saved history |
| `T` | Open the process tree |
| `Ctrl+W` / `Ctrl+Q` | Hide in the notification area / exit WinRes |
| `C` | Switch between processes and containers |
| `F` / `G` | Full list / group by application |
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

`--theme ID` previews a built-in or installed theme in that window. It preserves the saved choice until you explicitly pick a theme. Use [theme set](CLI.md#choose-a-theme) to change the saved choice from PowerShell.

```powershell
.\WinRes.exe --theme cascade
.\WinRes.exe --view byte
.\WinRes.exe --view containers
.\WinRes.exe --view processes --size 1440x900
.\WinRes.exe --still --counters-only
.\WinRes.exe --snapshot .\dashboard.png --private --after 20
```

`--view` accepts `dashboard` (without Byte), `byte`, `patterns`, `groups`, `processes`, `tree`, `usage`, `tasks`, `containers`, `cpu`, `gpu`, `memory`, `power`, `network`, `disk`, `settings`, `licenses`, `swarm`, `swarm-overview`, `swarm-tree`, `swarm-groups`, `swarm-usage`, `swarm-tasks`, `swarm-byte`, `swarm-settings`, `fleets`, `fleet-tree`, `fleet-launchers`, `fleet-tasks`, `history`, `report`, `agents` or `viewer`. The viewer option opens its controls without enabling sharing. `--size` uses logical pixels. `--still` starts with both chart smoothing and Byte reactions off. `--counters-only` disables optional vendor GPU probes. Explicit dashboard and Byte layouts, sensor or motion overrides and snapshot sessions leave saved preferences unchanged.

`--snapshot` saves one PNG after 10 seconds by default and exits. `--after` accepts 1 to 900 seconds. For the graphical app, `--private` applies to snapshots. CLI commands accept their own `--private` option. Private snapshots mask process names and IDs, container and engine identifiers, image names, status messages and selected hardware labels. Review the picture before sharing it. Resource values, uptime, drive letters and other details can remain visible.

Snapshot sessions do not start monitoring saved SSH targets or write to the archive. A report or agent-board snapshot can read earlier records. Use `--private` for examples and review the PNG before sharing. For JSON output and return codes see the [CLI guide](CLI.md).

[Back to WinRes](../README.md) · [Sources and performance notes](Sources.md)
