# WinRes theme packs

WinRes embeds five themes in the EXE. Each is a folder containing `theme.json` and optional PNGs. Local themes use the same format. You can use [Fluent](../docs/theme-packs/fluent) for a simple Windows design or [Aurora](../docs/theme-packs/aurora) to see custom artwork and LED charts.

| Pack | Manifest | What to look at |
| --- | --- | --- |
| [Night Pixel](night/) | [theme.json](night/theme.json) | A separate header mark, pixel skyline and five Byte expressions |
| [Expanse](expanse/) | [theme.json](expanse/theme.json) | A panoramic header, cyan and orange readings, and Vega’s voice |
| [Winamp Classic](winamp/) | [theme.json](winamp/theme.json) | Equalizer levels and Riff’s five poses |
| [Cascade](cascade/) | [theme.json](cascade/theme.json) | A mountain lake, blue controls, a separate badge and Skye the blue jay |
| [Studio](studio/) | [theme.json](studio/theme.json) | The responsive sidebar, indigo selection and Quill |
| [Fluent](../docs/theme-packs/fluent/) | [theme.json](../docs/theme-packs/fluent/theme.json) | Neutral panels, a Windows-style sidebar and a static Pulse icon |
| [Aurora](../docs/theme-packs/aurora/) | [theme.json](../docs/theme-packs/aurora/theme.json) | A local example using a custom header, Lumi and level charts |

## Make a copy

```powershell
.\WinRes.exe theme new harbor --base studio | Out-String
Get-ChildItem "$env:LOCALAPPDATA\WinRes\Themes\harbor"
```

Edit the copied files, then run the following commands. The last two apply the change and confirm the active theme.

```powershell
.\WinRes.exe theme validate harbor | Out-String
.\WinRes.exe theme set harbor --dry-run | Out-String
.\WinRes.exe theme set harbor | Out-String
.\WinRes.exe theme status | Out-String
```

Repeat `set` after editing a color or replacing a PNG. The running app reloads the same ID. No restart or rebuild is needed. For a portable draft, add `--out ".\My theme"` to `new`. You can also copy a folder from this repository and change its `id` and `name`.

## Start with one file

This complete file inherits Studio’s artwork and layout.

```json
{
  "schema_version": 1,
  "id": "harbor",
  "name": "Harbor",
  "base": "studio",
  "colors": {
    "accent": "#076058",
    "active_bg": "#def5ee",
    "active_edge": "#80bcb3"
  },
  "guide": {
    "name": "Pip",
    "role": "Harbor pilot",
    "greeting": "I’m {name}. Choose a reading to see what changed."
  }
}
```

To install a file or a folder someone sent you, substitute its path below. The installer checks the manifest and copies only the files it references. It refuses an occupied ID and leaves the current selection alone.

```powershell
.\WinRes.exe theme validate .\harbor | Out-String
.\WinRes.exe theme install .\harbor --dry-run | Out-String
.\WinRes.exe theme install .\harbor | Out-String
.\WinRes.exe theme set harbor | Out-String
```

## Format rules

The [JSON Schema](schema.json) describes the structure. Use `winres theme validate` to check local files, decoded dimensions, reserved IDs and contrast. An unrecognized field is an error. Keep the manifest under 64 KiB.

- `schema_version` is `1`. Choose a unique `id` with 1–32 lowercase ASCII letters, digits or hyphens, starting with a letter. The five preset IDs, guide voice names, Windows device names and `help` are reserved. The installed folder uses the ID. The display `name` has up to 32 characters.
- `base` is `night`, `expanse`, `winamp`, `cascade` or `studio`. It selects the layout, fonts and control shapes, and supplies any omitted colors and art. A custom theme always starts from a preset. The five originals supply their full palettes and identify their own rendering style.
- `graphs` accepts `curve` or `levels`. The latter adds segmented bars and peak ticks. Overlapping readings on the same axis keep curves.
- `colors` accepts any subset of the 34 named `#RRGGBB` roles in the examples. Pair `accent` with `active_bg`, `secondary` with `alt_bg` and `text` with `bubble_bg`. Check the reported contrast warnings on selected and hovered rows.
- `guide` may set `name` (up to 8 characters, excluding commas and colons), `role` (24), `greeting` and `waiting` (200 each). In both messages, `{name}` expands to the chosen name. `voice` selects `byte`, `vega`, `riff`, `skye` or `quill` for replies based on measured activity. It also supplies a portrait when you omit `portrait`. Switching themes preserves guide visibility, so press `B` to see a hidden guide.
- `header` supplies a panorama. `mark` replaces the small mark beside WinRes inside the window. `guide.portrait` supplies a scene. A static scene needs no `frames` field. For expressions, set `guide.frames` to `5` and stack five equal-height scenes vertically in idle, greeting, focused, surprised and resting order. Center the face in each 160∶56 scene so small, square report portraits also work.
- Put PNGs beside the JSON. Filenames have up to 96 ASCII letters, digits, dots, underscores or hyphens, end in `.png` and cannot start with a dot. Use ordinary files with distinct names even when case is ignored. Avoid reserved Windows names such as `CON.png`. Paths, hard links, reparse points, URLs and animated PNGs are rejected. Each file can be up to 4 MiB, 4096 pixels on either axis and 2,097,152 pixels total.

If an edit is invalid, fix the reported field or file and apply again. A failed switch keeps the running theme. If a saved pack is unavailable at launch, WinRes displays Night Pixel and retains the saved ID. Use `winres theme set night` to return to the default permanently.

See [the gallery and theme guide](../docs/Themes.md) or [the PowerShell reference](../docs/CLI.md#choose-a-theme).
