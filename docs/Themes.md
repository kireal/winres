# Windows themes

Press `F1` and pick a portrait. Your choice takes effect immediately and is saved on this PC. To try a theme for one launch, use `.\WinRes.exe --theme cascade` in PowerShell. Press `B` to show or hide the guide, or `Ctrl+B` to ask a question. Changing themes keeps your readings, selected adapter, graph history, dashboard layout and draft question.

![Fluent dashboard with Pulse, smooth charts and the Windows sidebar](themes/fluent-dashboard.png)

## Compare the designs

Extract the portable ZIP and open [docs/themes/index.html](themes/index.html) in a browser. The gallery runs offline and uses simulated measurements, processes and hardware. Press `1` through `6` to choose a design. Press `C` for **Compare**. Drag the divider, or focus it and use the arrow keys. Use **Full size** to inspect an original image. The address keeps the chosen theme, view and comparison partner.

| Design | Guide | What changes |
| --- | --- | --- |
| [Night Pixel](themes/night-dashboard.png) | Byte | The default skyline, pixel lettering and interactive desk |
| [Expanse](themes/expanse-dashboard.png) | Vega | A space panorama, angular panels and bright cyan curves |
| [Winamp Classic](themes/winamp-dashboard.png) | Riff | Segmented meters, peak indicators and an equalizer driven by CPU readings |
| [Cascade](themes/cascade-dashboard.png) | Skye | A blue jay over a mountain lake, cool whites and blue accents |
| [Studio](themes/studio-dashboard.png) | Quill | Light surfaces and a sidebar that collapses as the window narrows |
| [Fluent](themes/fluent-dashboard.png) | Pulse | Optional local pack with smooth artwork, neutral surfaces and a static activity icon |

The first five designs are available in the standalone EXE. Each animated guide has five expressions. Click its portrait for a greeting, or ask “Which apps are growing?” Each guide uses the same local analysis. A theme changes the wording and appearance. It cannot change sampling, enable recording or download a model.

## Add Fluent

From the extracted folder in PowerShell, run these commands once.

```powershell
.\WinRes.exe theme validate .\docs\theme-packs\fluent | Out-String
.\WinRes.exe theme install .\docs\theme-packs\fluent | Out-String
```

Choose **F1 → Local → Fluent**. If Settings was open during installation, close it and reopen it to refresh the list. Try `.\WinRes.exe --theme fluent` for one window or `.\WinRes.exe theme set fluent | Out-String` to save it. **Built-in → Night Pixel** restores the original design. The Windows taskbar and notification area retain the WinRes application icon.

![Local theme picker with Fluent selected](themes/fluent-settings.png)

For a second example, install [Aurora](theme-packs/aurora/) in the same way. It uses a static portrait of Lumi, a custom header and segmented graphs. WinRes copies only the manifest and referenced images to `%LOCALAPPDATA%\WinRes\Themes\<id>`. A new installation leaves your active theme unchanged.

## Arrange the graphs

Click **Layout** or press `Ctrl+L`. Drag tiles to move them, drag an edge to resize, or select a preset. Choose **Done** to apply the layout. The [layout guide](Guide.md#arrange-the-dashboard) includes the keyboard controls. Compare [the editor](themes/cascade-edit.png) with [a rearranged dashboard](themes/cascade-layout.png).

## Make your own

Start with `.\WinRes.exe theme new harbor --base cascade | Out-String`. Edit the copied `theme.json` and PNGs. Run `.\WinRes.exe theme validate harbor | Out-String` and select the pack again to reload edits. Read the [format and examples](../themes/README.md) and the [CLI reference](CLI.md#choose-a-theme).

If a saved pack is missing or damaged, WinRes opens with Night Pixel. The saved ID stays available while you repair the files. `.\WinRes.exe theme list --json | ConvertFrom-Json` reports any problems in `issues`. To choose a permanent fallback, use `.\WinRes.exe theme set night | Out-String`.
