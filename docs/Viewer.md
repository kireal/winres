# Read WinRes in a browser

**F1 → Viewer** starts a read-only, on-demand dashboard. The server starts off every time you launch WinRes. It listens only on `127.0.0.1`. Opening the viewer does not create a tunnel, change firewall settings or enable roaming access.

## Start and stop

1. Choose a free port from 1024 to 65535. The default is `8787`. Leave **Private HTTPS host** empty for local use.
2. Select **Enable** and **Copy link**. Close the settings panel. Open the complete link in a browser on this PC.
3. Treat the link like a password. It grants access to recent graphs, machine names, CPU models, process names and any container data the monitor is already displaying. Keep it out of messages, logs and screenshots.
4. **Disable** or quit WinRes to revoke the link. A new session uses a fresh key. If the viewer locks, copy a new link from the active session.

The link’s fragment after `#` contains the session key. The page removes it from the address bar and keeps it in memory. Data requests carry the key in a header. The HTML, CSS, JavaScript, graphics and font are served from the EXE. No external asset server is needed.

## Explore

Explore follows the desktop theme, companion and chart style. It keeps its own responsive layout and time range. Local packs supply validated colors, guide labels and small image previews through authenticated snapshots. Their original PNG files, manifests and paths stay on the PC. A theme change refreshes the browser without interrupting chart inspection.

Choose **This PC** or **Swarm** independently of the desktop window. Open a row from the machine list to inspect one host. Use **30s**, **1m** or **5m**. Select a chart title to expand it. Slide, hover or use the arrow keys to inspect the same timestamp on all charts. **Live** returns to the current measurements.

Use **Swarm → Replay** to compare the recent graphs on a shared timeline. It only uses up to five minutes of live chart data. The full [archive report](SwarmAnalytics.md) is available on the PC.

Viewing a machine in a browser never starts a new collector. **Not monitoring** means the PC has no active stream for it. The desktop must already be monitoring the Swarm or collecting containers for them to appear.

## Mirror

Choose **Mirror** for the WinRes window’s current layout. **Full size** allows panning. **Fit window** restores the scaled view. The app renders its own window image on demand. The rest of the desktop stays outside the frame. A covered or minimized window may not produce a new image. Bring it forward or use **Explore**.

Settings, process details, Tree, Usage, Tasks, reports, Fleets, the agent board and private Byte questions pause both Explore and Mirror. Hiding the window keeps the viewer enabled. To revoke a link, disable the viewer or exit WinRes. Submit or clear a draft to resume. Earlier frames are revoked when entering a private view. Visible dashboard content, including process names and regular Byte answers, can still be shared. Inspect the screen before enabling the viewer.

## Another device

Use a private tunnel to the loopback port or a private HTTPS proxy you already control. Another device’s `127.0.0.1` refers to that device, so copying the loopback link alone only works locally. For a tunnel, forward the same local port on the viewing device to `127.0.0.1:8787` on the PC. Keep the forwarded listener private.

For a preconfigured private HTTPS proxy, enter the single hostname in **Private HTTPS host** without a scheme, port, wildcard or path. Route the site root to the loopback listener, preserve the expected host and request headers, turn off caching and avoid logging request headers. Limit access to trusted clients. WinRes does not configure TLS or the proxy.

## PowerShell

The [CLI](CLI.md) can change the running app’s viewer. Disable an active viewer before editing its settings. `copy-link` writes the private link to the clipboard only. `--private` hides the optional hostname from the status output.

```powershell
.\WinRes.exe viewer status --json --private | ConvertFrom-Json
.\WinRes.exe viewer configure --port 8787 --local-only | Out-String
.\WinRes.exe viewer enable | Out-String
.\WinRes.exe viewer copy-link | Out-String
.\WinRes.exe viewer disable | Out-String
```
