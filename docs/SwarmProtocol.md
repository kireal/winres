# Swarm collector protocol

WinRes 0.6.1 and MacRes 0.6.1 use the same request and response format for [macOS](https://github.com/kireal/winres/blob/v0.6.1/native/swarm.c), [Linux](https://github.com/kireal/winres/blob/v0.6.1/src/swarm/collect-linux.awk) and [Windows via WSL](https://github.com/kireal/winres/blob/v0.6.1/src/swarm/collect-windows.ps1). [The receiver](https://github.com/kireal/winres/blob/v0.6.1/src/swarm/ssh.rs) starts a collector on an explicitly selected SSH destination. Windows uses the [WSL launcher](https://github.com/kireal/winres/blob/v0.6.1/src/swarm/dispatch-wsl.sh) only when **Windows via WSL** was selected. It reports Windows host counters.

These frames are private to an established SSH channel. They carry no authentication or encryption of their own. Do not expose the parser on an open port or broadcast these lines. There is no UDP service, discovery protocol, automatic pairing or dependency on a running WinRes.

Agent-reported fleets use a separate [local JSON snapshot](CLI.md#monitor-a-fleet). They do not run this collector or open a network listener.

## Lifecycle

1. The receiver starts one non-interactive OpenSSH child with host-key checking enabled. It passes a fixed command and supplies the destination separately. The command encodes newlines, single quotes, history expansion and backslashes as octal escapes so different login shells deliver the same collector to `/bin/sh`. Existing trusted local SSH configuration still applies. The [Mac and Linux dispatcher](https://github.com/kireal/winres/blob/v0.6.1/src/swarm/dispatch.sh) chooses a sampler by OS. On macOS it checks the transferred file’s SHA-256 and ad hoc signature before running it in an owner-only temporary directory. It removes the file on exit or a handled termination signal. A forced shutdown can interrupt cleanup.
2. Send one baseline line on stdout with sequence 0 and optional processor model. Use ASCII, a period as the decimal separator, no terminal controls and LF termination. The receiver caps ordinary lines at 1,024 bytes before LF. The only exception is a requested [tree extension](#on-demand-process-tree). Put diagnostics on stderr. A bounded preamble is tolerated for login banners.
3. Wait for **one byte** on stdin. There is no newline. Return exactly one frame, flush it and wait again. The app normally requests one reading every 0.5, 1, 2 or 5 seconds. It permits only one outstanding request per host.
4. Stop on EOF, an unknown request or 15 seconds without a request. Leave no daemon. The app closes its connection when monitoring stops. The receiver allows 45 seconds for startup and 11 seconds for an outstanding sample. A reply delayed by two seconds or more breaks continuity. Three consecutive interrupted readings can end a slow session.

| Byte | Operation |
| --- | --- |
| `s` | Send host measurements only. Do no process scan. |
| `t` | Send measurements and, if available, a current CPU ranking. An intervening summary can discard the process baseline. |
| `h` | Request the ranking and keep the numeric process baseline across intervening summaries for sparse scans. Expire old baselines after about 12 seconds. |
| `p` | Send measurements, a ranking if available and a bounded process tree. Retain the numeric baseline as for `h`. |

A ranking request can return no leaders while establishing its first baseline or when process information is unavailable. A sender never writes history on the remote machine. The receiver decides whether to display the ranking, record it locally, both or neither.

## Frame layout

```text
KIND SEQ SECONDS IDLE USED TOTAL DOWN UP READ WRITE CAPACITY SPACE
```

| Field | Meaning |
| --- | --- |
| `KIND` | `MR1` macOS, `LR1` Linux host, `LC1` Linux cgroup, `WR1` Windows host. Keep the kind constant within a session. |
| `SEQ` | Unsigned integer. Start at 0 and increment by one per response. |
| `SECONDS` | Positive, monotonic sample time in seconds on the sender. Its origin can be arbitrary and must stay fixed. |
| `IDLE` | Idle percent across the measured capacity over the previous interval. The receiver displays `100 − IDLE`. Send `-` when unavailable. |
| `USED TOTAL` | Decimal physical memory bytes. `TOTAL` must be positive and `USED` may be `-`. Apply the same capacity scope to both. |
| `DOWN UP` | Bytes received and sent **during the interval**, each with a `B` suffix. Use `- -` for unavailable measurements. |
| `READ WRITE` | Disk bytes read and written **during the interval** with the same suffix and missing-value rules. |
| `CAPACITY` | `C` immediately followed by a positive logical CPU count, e.g. `C10` or `C1.5`. A missing capacity (`-`) cannot participate in weighted CPU totals. |
| `SPACE` | `F` followed by available and total system-volume bytes separated by a comma, e.g. `F30000000000,500000000000`. Use `-` if unavailable. |

Append `~MODEL` only to the baseline. Use at most 96 printable ASCII bytes without `~` or `|`. A ranking reply may append up to five `|PID,CPU,RSS,NAME` fields after `SPACE`. No space precedes a suffix. Sort by descending CPU. Keep PIDs distinct and require a matching start stamp before calculating a process delta. CPU is busy percent of the whole measured host, in [0, 100]. RSS is resident memory in bytes. Use a nonempty printable ASCII executable basename up to 63 bytes, without slashes, backslashes, vertical bars, command arguments, paths or environment data.

### On-demand process tree

The desktop requests `p` while viewing an applicable tree or task summary. It uses the same SSH channel, sampler and ranking scan. Skipped scans at fast chart rates use `s` and retain the previous tree. A new tree scan is due after roughly two seconds or at the next slower sampling interval. Closing the view stops these requests. The normal recording preference continues to control sampled leader history.

Only a `p` response may append `|P1` or `|P1+` after the optional ranking. A plus marks partial coverage. The tag can stand alone for an empty sample. Append up to 4,096 records in the form `|PID,PPID,START,CPU,RSS,NAME`. A dash in CPU or RSS means unavailable. Keep the entire line within 590,848 bytes and the ordinary part within 1,024 bytes before LF. A malformed or absent extension makes the tree unavailable without discarding a valid host reading.

PID must be positive and unique in the sample. PPID may be zero. START must be positive, stable over a process lifetime and comparable only within this host. The macOS sampler uses UTC start seconds. Linux uses start ticks from `/proc/PID/stat` and Windows uses the elapsed-time start counter with [Creating Process ID](https://learn.microsoft.com/en-us/previous-versions/aa394323%28v%3Dvs.85%29). CPU and RSS use the ranking units. Names follow the ranking rules. The extension contains no argument vector, environment, agent labels, command hints or connection addresses. No tree goes to the viewer or archive.

### Example exchange

The collector emits this baseline and waits.

```text
WR1 0 1.25 - 4294967296 17179869184 - - - - C16 F80000000000,512000000000~Example CPU
```

After `h`, it takes the first process baseline and returns host counters. After the next `h`, it has enough data to include a ranking.

```text
WR1 1 3.25 75 4500000000 17179869184 4096B 512B 2048B 0B C16 F80000000000,512000000000
WR1 2 5.25 62.5 5000000000 17179869184 2048B 256B 0B 1024B C16 F79999998976,512000000000|314,12.50,268435456,worker
```

The last frame represents 37.5% host CPU and 1,024 bytes per second received. The worker used 12.5% of the host, equivalent to two logical CPUs. Check these examples against the [decoder](https://github.com/kireal/winres/blob/v0.6.1/src/swarm/protocol.rs) and the [session tests](https://github.com/kireal/winres/blob/v0.6.1/src/swarm/ssh.rs).

## Compatibility

Normalize counter units before producing a frame. Use raw cumulative per-device counters and stable identities to derive deltas. A reset or change of backing devices should produce a missing pair for that interval. An implementation that only has rates must first integrate them over the exact elapsed sampling duration. Mark unknowns explicitly.

A skipped sequence or an elapsed interval outside the decoder’s accepted range creates a fresh baseline. Duplicated or decreasing sequence numbers and malformed core fields are rejected. A malformed or unsolicited process list is discarded independently. New incompatible fields need a distinct version and receiver support. Keep the [CLI JSON interface](CLI.md) separate from this transport.

## Opt-in containers

The [container reader](https://github.com/kireal/winres/blob/v0.6.1/src/swarm/containers.rs) uses a second SSH channel while the owner views an opted-in machine. A delayed resource sample hides the container rows and keeps an existing reader connected. A disconnect, pause, change of machine or revocation drops the reader. If the container request itself times out, toggle Containers off and on to retry. The [fixed command](https://github.com/kireal/winres/blob/v0.6.1/src/swarm/containers.sh) looks for a local Unix socket and uses a clean Docker CLI configuration. When several socket files exist, it checks for a responding Docker server once at first use. It sends `MC1 ready` or a short availability code. One `c` line requests one snapshot. Each data line contains `name|CPU percent|used memory / limit`. `MC1 end` terminates a successful snapshot, including an empty engine. `MC1 failed` ends an unavailable snapshot. The reader bounds a snapshot to 256 rows, 128 KiB and 10 seconds after startup. The limit and any unrecognized readings are discarded.

These CPU percentages use one logical CPU as 100%. They are independent of host capacity weights. The reader never contributes to aggregate host totals, the process ranking, or SQLite. For Windows via WSL, this separate channel sees the engine accessible to WSL.
