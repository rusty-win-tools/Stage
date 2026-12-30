![Rusty Stage](docs/images/banner.svg)

# Rusty Stage

[Download Stage for Windows x64 or ARM64](https://github.com/rusty-win-tools/Stage/releases/latest)

Stage is a presenter console with a separate, resizable Windows output. Extract the release and run `Stage.exe`. **Share only the window named `Rusty Stage — Output`**, never the console or your entire display.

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
- Layout settings autosave to `%LOCALAPPDATA%\Stage\layouts.json`: names, labels, positions, crops, masks, visibility, zoom, spotlight choices and dimming. Existing layouts start without dimming. Window handles, captured titles, frames and live state are not saved. Restarting requires explicitly reconnecting each region. An unreadable file is preserved and saving is disabled; close Stage and move it aside to reset.
- Up to nine layouts, eight regions per layout, 16 masks per window per layout. Composed at 1280 × 720 SDR with letterboxing, sampled up to 10 times per second. Repeated regions share a window capture and cropped GPU readback. Sources are capped at 8192 pixels per side and 24 million pixels in aggregate. Use smaller windows if needed.
- Requires Windows 10 version 1903 or later with Windows Graphics Capture and D3D11; current Windows 11 is recommended. Windows may mark captured windows with a border. Protected, unsupported or fully off-screen windows can return blank frames. Keep the output on an active display.

## Build

Use stable Rust (MSVC), Visual Studio C++ Build Tools and a Windows SDK with the resource compiler. The UI is vendored here. Stage requires no other Rusty app or service.

```powershell
cargo test --locked
cargo run --locked
.\release.ps1
```

Default tests cover synthetic composition, spotlight and mask behavior, layout compatibility, script validation and playback, a D3D11 texture and a memory device context. On an interactive Windows graphics session, `cargo test --locked own_output_round_trip -- --ignored` also checks live color changes, masks and blanking by capturing only the test's own small native output window. It does not enumerate user windows or register shortcuts.
