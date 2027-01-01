<p align="center"><img src="docs/images/banner.svg" width="100%" alt="Rusty Stage: Compose a private presentation window for screen sharing"></p>
<h1 align="center"><img src="docs/images/icon.svg" width="40" height="40" align="middle" alt=""> Rusty Stage</h1>
<p align="center">
  <a href="https://github.com/rusty-win-tools/Stage/actions/workflows/windows.yml"><img src="https://github.com/rusty-win-tools/Stage/actions/workflows/windows.yml/badge.svg?branch=main" alt="Windows CI and release"></a>
  <a href="https://github.com/rusty-win-tools/Stage/actions/workflows/security.yml"><img src="https://github.com/rusty-win-tools/Stage/actions/workflows/security.yml/badge.svg?branch=main" alt="Repository security"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
</p>
<p align="center"><a href="#windows-downloads">Install</a> &middot; <a href="#present">Present</a> &middot; <a href="#build">Build</a> &middot; <a href="https://github.com/rusty-win-tools/Stage/blob/main/docs/images/icon.ico?raw=true">Windows icon</a></p>

Stage is a presenter console with a separate, resizable Windows output. **Share only the window named `Rusty Stage — Output`**, never the console or your entire display.

## Windows downloads

Choose the download that matches **Settings > System > About > System type**. No GitHub account is required.

| Your PC | Installer | Portable |
| --- | --- | --- |
| Intel or AMD (x64) | [Install x64](https://github.com/rusty-win-tools/Stage/releases/latest/download/Stage-windows-x64.msi) | [x64 ZIP](https://github.com/rusty-win-tools/Stage/releases/latest/download/Stage-windows-x64.zip) |
| Windows on Arm (ARM64) | [Install ARM64](https://github.com/rusty-win-tools/Stage/releases/latest/download/Stage-windows-arm64.msi) | [ARM64 ZIP](https://github.com/rusty-win-tools/Stage/releases/latest/download/Stage-windows-arm64.zip) |

- **Installer:** Close the app before updating. Run the MSI, then open **Rusty Stage** from Start. It installs for your account only. Uninstall in **Settings > Apps** without removing your data or portable copies.
- **Portable:** Extract the **entire ZIP** into a new folder and run `Stage.exe`. Keep `rusty-stage-engine.exe`, the runtime, resources and subfolders together.

Both formats contain the WinUI 3 app, its local Rust engine, .NET and the Windows App SDK.
`Stage.exe` alone is not a portable copy. To check the download in PowerShell, run
`Get-FileHash .\Stage-windows-x64.msi -Algorithm SHA256`, replacing the filename with your MSI or ZIP.
Compare the hash with the entry in [SHA256SUMS.txt](https://github.com/rusty-win-tools/Stage/releases/latest/download/SHA256SUMS.txt) from the same release.

## Present

1. Choose **Add source**, pick an app window and drag on the private preview to crop it. **Draw mask** adds opaque black rectangles. Check the source and select **Apply to layout**. The picker lists visible, titled app windows; restore minimized windows and refresh if needed.
2. Add more sources or duplicate one for a different crop. Select **Grid**, **Lead** (formerly the Spotlight arrangement, enlarges the first region) or **Inset**, or drag regions and resize at their lower-right corners. Use the numbered selectors for overlapping regions. Right-click for layering, editing and removal. **Zoom** and pan work inside each approved crop.
3. Select **Open output**. The separate window opens black. Drag its surface to move it, resize at its edges or double-click to maximize. Choose this window in your meeting or streaming software. Check your layout in the console, then select **Go live**.
4. **Freeze** holds the last presented frame. **Blank** cuts to black, even while frozen. Neither shortcut resumes output. Review the current layout preview, then explicitly choose **Go live** to resume. The preview continues updating while the output is closed, blank or frozen.

The output contains only the composed sources against black, not guides, labels, source titles added by Stage, controls or notices. Content inside the source itself, including its title bar, is visible unless cropped or masked. Stage does not transmit the output; the sharing app controls transmission and may cache the last frame. Blank the output before ending a share.

## Spotlight a window

Select a region and choose **Spotlight only**. **Shift+click** another region or its number to add or remove its window, or use **Include** / **Exclude**. A colored outline and dot on the numbered selector identify spotlighted regions in the console. All crops of a connected window stay together. **Dim others** adjusts the other windows from normal (0%) to black (100%); **Clear** restores normal brightness. Dimming applies while at least one spotlighted region is visible.

The effect changes the composed preview and live output, not the original apps, their frames, your placement, zoom or masks. A frozen output stays frozen. **Dimming is not redaction**: use masks, hide a region, or blank the output for private information.

## Read a private script

Open **Teleprompter**. Type, paste, drop a file or choose **Import…** and confirm the script. Stage accepts UTF-8 `.txt` and `.md` as plain text, up to 32,000 characters. Edits pause and rewind. Scripts and file paths are not saved by Stage.

**Open reader** places a resizable, always-on-top window at the top center of the console’s display. Drag the title bar under your webcam or use **By camera** to recenter it. Stage does not access a camera. Use **Play** / **Pause**, **Rewind**, the position slider, speed (points/second) and font size in either the reader or Teleprompter page. Drag or type into the numeric controls. Scrolling over the text seeks and pauses. Keep the console running.

The reader and script editor are presenter-only; neither enters the output compositor. **Share `Rusty Stage — Output` only.** Windows capture exclusion can be unavailable or ignored by other tools. Sharing a display, the console, the reader, or a source that itself mirrors those windows can expose your script.

## Controls

| Shortcut | Action |
| --- | --- |
| Ctrl+Alt+B | Blank output globally |
| Ctrl+Alt+F | Freeze output globally |
| Esc in the output | Blank output |
| Ctrl+1…9 | Switch layouts in the console |
| S / Shift+S | Spotlight only the selected window / toggle it in the spotlight |
| Ctrl+P | Open the Teleprompter page |
| Space / Home / Esc in the reader | Play or pause / rewind / close the reader |
| Ctrl+N / Ctrl+D | Add a source / duplicate the selected region |
| Enter / Delete | Edit crop and masks / ask to remove a region |
| Arrows / Shift+Arrows | Move / resize the selected region |
| Ctrl+F / Esc | Search the picker / dismiss a console dialog |
| Ctrl+B | Toggle sidebar |

Global shortcuts register only while the output is open. Check the console for conflicts and use the buttons if a shortcut is unavailable. Adding or editing sources freezes live output automatically. **Layout switches, movement, stacking, visibility and zoom affect live output immediately.** Freeze or blank before making private adjustments.

## Safeguards and limitations

- Only windows you explicitly choose are captured, using Windows Graphics Capture. There is no desktop capture, search for replacement windows, recording, audio, upload or telemetry. Stage excludes its process from the picker and rechecks eligibility during capture. It marks the private console and reader for exclusion by Mosaic and requests Windows capture exclusion for both. This exclusion is best effort, not a guarantee against other capture tools.
- Masks are fixed to source coordinates and apply to all crops of that window **in the current layout**. They move with zoom and pan, not with text, document scrolling, tabs or notifications. Inspect changing content carefully. A source size change blacks its region until you review it via **Crop & masks**. Closed, hidden, minimized and unavailable sources go black in live output. Restore or **Reconnect** them. Frozen output intentionally retains the old image.
- Layout settings autosave to `%LOCALAPPDATA%\Rusty\Stage.WinUI\layouts.json`: names, labels, positions, crops, masks, visibility, zoom, spotlight choices and dimming. Existing layouts start without dimming. Window handles, captured titles, frames and live state are not saved. Restarting requires explicitly reconnecting each region. An unreadable file is preserved and saving is disabled; close Stage and move it aside to reset.
- Up to nine layouts, eight regions per layout, 16 masks per window per layout. Composed at 1280 × 720 SDR with letterboxing, sampled up to 10 times per second. Repeated regions share a window capture and cropped GPU readback. Sources are capped at 8192 pixels per side and 24 million pixels in aggregate. Use smaller windows if needed.
- Requires Windows 10 version 1903 or later with Windows Graphics Capture and D3D11; current Windows 11 is recommended. Windows may mark captured windows with a border. Protected, unsupported or fully off-screen windows can return blank frames. Keep the output on an active display.

## App updates

**App updates > Check for updates** compares this copy with the latest stable release on GitHub.
Turn on **Check automatically** for daily checks while the app is open and an in-app notice for each new version.
Checks are optional and off by default. They request only this app's public release address, never upload
your files or install anything. Check preferences and results are saved locally.

## Worksets and offline guide

Open **Worksets** from the sidebar or press **Ctrl+Alt+J**. Search page names,
saved worksets and the built-in guide. Press Enter to open the first matching page.
Choose **Build**, add pages in the order you use them, rearrange the steps and
save a named workset. Reopen it under **Saved** and choose a step to go there.
Press **Ctrl+Alt+J** again to pick up at the next step. A step changes the view;
it never automatically runs a command. Up to 24 worksets are stored locally in
`worksets.txt` alongside appearance settings.

## WinUI 3 and local builds

The Windows downloads use WinUI 3 and a local Rust engine. Settings and
Worksets live in `%LOCALAPPDATA%\Rusty\Stage.WinUI`, separate from the classic app.

For a framework-dependent build, use the .NET 10 SDK, Windows App Runtime 2, stable Rust
for MSVC, Visual C++ tools and the Windows SDK:

```powershell
dotnet build .\winui\RustyStage.csproj -c Release -r win-x64 -p:Platform=x64
cargo test --locked --release --manifest-path .\winui\engine\Cargo.toml
```

Open `Stage.exe` in the build output. Keep `rusty-stage-engine.exe` and
the other output files beside it. Press **Ctrl+Alt+J** for Worksets and help.

For a self-contained build, run `.\release.ps1` from the repository root.
It checks the Rust engine, publishes the WinUI project and verifies the ZIP
under `dist`. The root Cargo project also contains the classic interface.
GitHub Actions builds x64 and ARM64, checks the installers against the ZIPs,
and publishes both formats and checksums only for the PR merge at the tip of `main`.

## Build

Use stable Rust (MSVC), Visual Studio C++ Build Tools and a Windows SDK with the resource compiler. The UI is vendored here. Stage requires no other Rusty app or service.

```powershell
cargo test --locked
cargo run --locked
.\release.ps1
```

Default tests cover synthetic composition, spotlight and mask behavior, layout compatibility, script validation and playback, a D3D11 texture and a memory device context. On an interactive Windows graphics session, `cargo test --locked own_output_round_trip -- --ignored` also checks live color changes, masks and blanking by capturing only the test's own small native output window. It does not enumerate user windows or register shortcuts.

### Build the Windows installer

From the repository root in PowerShell 7.3 or later, with the .NET 10 SDK:

```powershell
.\release.ps1 -Architecture x64
.\installer\build.ps1 -Architecture x64
```

Use `arm64` in both commands for Windows on Arm. The installer script restores WiX 5.0.2
in a temporary folder and checks every installed file against the ZIP before writing
the MSI to `dist`.
