# Replay a Swarm and coordinate jobs

WinRes works without recording. To save activity across launches, choose **F1 → History → Load only**. Switch to **Load + processes** if you also want sampled CPU leaders. You can use these reports on one PC. Add [Swarm machines](Guide.md#swarm) to compare hosts.

## Read a report

Open **Swarm → Report** or press `Ctrl+R`. Pick **1h**, **24h** or **7d**. Each report is a snapshot of completed minutes. Choose **Refresh** for a newer one. Hover, click or use the arrow keys to inspect the same time on all rows. **Replay** moves the cursor through the interval.

![Six simulated hosts on a shared timeline with a four-minute gap on Relay](SwarmReport.png)

- **CPU** compares utilization. A machine with eight measured logical CPUs at 50% for an hour contributes four busy core-hours and four spare core-hours. Machines with more logical CPUs carry more weight.
- **Free RAM**, **Disk I/O** and **Network** share one scale per metric. A low bar and a gap have different meanings. Hatching marks missing data. Dim bars indicate partial measurements. Check each host’s coverage before comparing periods.
- **Job fit** uses the selected resource thresholds and the measurements available in each interval. **Apps** compares appearances, CPU and RAM for saved leaders. A quiet app can be absent even if it ran for hours.
- The event controls jump to a CPU rise or a disk peak. Byte’s summary follows the selected host and time. A sampled CPU leader might have been busy for unrelated reasons.

The CPU event detector needs a rise of at least 20 percentage points above five consecutive prior minutes in the same session. Each minute needs at least 80% CPU coverage. A disk peak requires positive measured I/O and 80% disk coverage. A RAM growth comparison needs at least three distinct observed minutes for the same host and executable in each half of the interval. It compares mean sampled minute peaks. A name can represent different PIDs.

## Report on tasks

Choose **Swarm → Report → Tasks now** or click **Task report** in Byte. Select **Personal Swarm** for the combined cost or a machine for its contribution alone. From **This PC**, press **Ctrl+R** and choose **Tasks now** for a local report.

Click a task to see its [resource history](Guide.md#graph-a-group) and the split by machine. Select a machine to isolate its contribution. Inferred groups can combine independent commands. Reported sessions stay separate.

- Click **CPU cores** or **RAM** to rank tasks. Sorting keeps the selected task and its graph open. Long lists show the top five and combine the rest under **Other**. Click **Show all** to see them.
- Choose **Freeze** to hold the same readings while switching between machines. **Resume** returns to live readings.
- **Copy text** includes the local timestamp and every task in the selected scope, including collapsed rows. The combined report includes each machine’s share. Exports include task, agent and session labels and omit process IDs and command lines.

**Usage** includes ordinary apps and whole runs. The **Tasks** table also shows shared overhead and unassigned agent activity. Byte and the task report count only work assigned to tasks. The report lists excluded overhead separately. Only machines with current readings contribute. A `~` marks partial readings, and shared memory can count more than once.

Task grouping uses the live process trees and agent declarations. The graphs keep up to five minutes of recent readings in memory. **History** saves measurements and optional sampled app names without task identities. Freeze or copy a task report while the work is running.

## Ask Byte

Open **Usage**, **Tasks** or a process tree and press `Ctrl+B`. Choose **Task CPU**, **Task RAM** or **By agent**. In Swarm, **By host** groups tasks by machine. Try `Which task uses the most RAM?` or `Task CPU on This PC`. Ask `Where is Load training data running?` with your own task name. Byte uses the same live measurements as the report.

![Byte compares the CPU and memory costs of simulated build and test tasks](Tasks.png)

Switch the top bar to **Swarm** and press `Ctrl+B`. Byte applies local rules to the live dashboard, saved activity and advisory board. Questions never initiate an SSH session. Live process rankings require the combined dashboard to be visible. On narrow windows the floating guide can cover that view.

| Ask | Evidence |
| --- | --- |
| `recap 30m` | Utilization, coverage and the highest host sample |
| `Which machine is unexpectedly busy?` | Largest qualifying CPU rise |
| `What was running when disk activity peaked?` | The peak minute and any saved CPU leader |
| `CPU for Python now` | Share of Swarm capacity among matching live leaders. Only five leaders per machine are sampled. |
| `Which apps grew in memory?` | Change in average sampled peaks by name and host |
| `Studio yesterday` | Two complete UTC days for that label with adequate CPU coverage |
| `efficiency 7d` | Busy and spare core-hours over the observed period |
| `Where should I run four agents?` | A capacity estimate using one logical CPU and 2 GiB per agent |

For a workload with different requirements, use [CLI placement](CLI.md#choose-where-to-run-work). Missing history, machine counters or coverage can prevent a recommendation.

## Agent board

Choose **Swarm → Agents**. The board refreshes every five seconds while open. It groups active records above recent ones. Hover to read clipped labels. The example below contains synthetic jobs.

![Three active and three recently finished jobs in the local agent board](Agents.png)

Participating tools report their own session, task, purpose, process name and optional PID. A **Log only** entry records a launch for two hours after the latest check-in. A reservation also subtracts the requested CPU, RAM and disk headroom from subsequent placement decisions. Renew it about every 45 seconds and finish it when done. Two minutes without a check-in releases the hold. An **Unconfirmed** process can still be running. Check it before repeating a job.

The board cannot schedule jobs, impose quotas or stop work. See [agent commands](CLI.md#agent-board) and [what is saved](CLI.md#storage-and-privacy).
