<p align="center"><img src="docs/images/banner.svg" width="100%" alt="Rusty Cinema: Play local media, playlists and subtitles"></p>
<h1 align="center"><img src="docs/images/icon.svg" width="40" height="40" align="middle" alt=""> Rusty Cinema</h1>
<p align="center">
  <a href="https://github.com/rusty-win-tools/Cinema/actions/workflows/windows.yml"><img src="https://github.com/rusty-win-tools/Cinema/actions/workflows/windows.yml/badge.svg?branch=main" alt="Windows CI and release"></a>
  <a href="https://github.com/rusty-win-tools/Cinema/actions/workflows/security.yml"><img src="https://github.com/rusty-win-tools/Cinema/actions/workflows/security.yml/badge.svg?branch=main" alt="Repository security"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
</p>

Play local media, playlists and subtitles.

## Windows downloads

Choose the download that matches **Settings > System > About > System type**. No GitHub account is required.

| Your PC | Installer | Portable |
| --- | --- | --- |
| Intel or AMD (x64) | [Install x64](https://github.com/rusty-win-tools/Cinema/releases/latest/download/Cinema-windows-x64.msi) | [x64 ZIP](https://github.com/rusty-win-tools/Cinema/releases/latest/download/Cinema-windows-x64.zip) |
| Windows on Arm (ARM64) | [Install ARM64](https://github.com/rusty-win-tools/Cinema/releases/latest/download/Cinema-windows-arm64.msi) | [ARM64 ZIP](https://github.com/rusty-win-tools/Cinema/releases/latest/download/Cinema-windows-arm64.zip) |

- **Installer:** Close the app before updating. Run the MSI, then open **Rusty Cinema** from Start. It installs for your account only. Uninstall in **Settings > Apps** without removing your data or portable copies.
- **Portable:** Extract the **entire ZIP** into a new folder and run `Cinema.exe`. Keep `rusty-cinema-engine.exe`, the runtime, resources and subfolders together.

Both formats contain the WinUI 3 app, its local Rust engine, .NET and the Windows App SDK.
`Cinema.exe` alone is not a portable copy. To check the download in PowerShell, run
`Get-FileHash .\Cinema-windows-x64.msi -Algorithm SHA256`, replacing the filename with your MSI or ZIP.
Compare the hash with the entry in [SHA256SUMS.txt](https://github.com/rusty-win-tools/Cinema/releases/latest/download/SHA256SUMS.txt) from the same release.

## Using Cinema

Choose **Open files** (Ctrl+O) to replace the queue and play the first media file.
Use **Play queue > Add files** (Ctrl+Shift+O) to append without interrupting
playback. An empty queue starts playing when you add media. Dragging files into
Cinema appends them and plays the first supplied media item. A file already in
the queue keeps its place.

Rusty Hub and workset inputs use the same drop handler. A startup handoff takes
1–64 absolute local paths, for example:

```powershell
.\Cinema.exe --handoff 'C:\Media\Film.mp4' 'C:\Media\Film.en.srt' 'C:\Media\Encore.mp3'
```

Only one instance runs at a time. Drop files into the existing window if
Cinema is already open. The picker, drops and handoffs accept these extensions:

- **Video:** `.mp4`, `.m4v`, `.mov`, `.mkv`, `.avi`, `.wmv`, `.asf`, `.webm`, `.mpg`, `.mpeg`, `.ts`, `.m2ts`, `.mts`, `.3gp`
- **Audio:** `.mp3`, `.m4a`, `.m4b`, `.aac`, `.flac`, `.wav`, `.wma`, `.ogg`, `.oga`, `.opus`, `.aif`, `.aiff`
- **External subtitles:** `.srt`, `.vtt`

### Playback and picture-in-picture

The bottom controls stay available across pages. Drag the timeline and release
to seek. Choose a speed from 0.5× to 2×. **Stop** rewinds and clears the resume
point. **PiP** turns the same player into a resizable, always-on-top window;
move it by its title bar. Fullscreen and PiP hide controls during playback.
Move the pointer to reveal them.

- **Space** plays or pauses. **Left/Right** skip 10 seconds (change in Settings);
  **Home** seeks to the start. **Ctrl+Left/Right** select the previous/next item.
- **Up/Down** adjust volume. **M** mutes or unmutes.
- **F**, **F11** or double-clicking the playing surface toggles fullscreen.
  **P** toggles PiP. **Esc** returns to the regular window.
- **C** toggles subtitles or opens the track picker. **[** and **]** move
  subtitles earlier or later by 100 ms.

### Queue, playlists and history

Click a queue row to play it. Use its buttons to move it up, down or immediately
after the current item, or remove it. **Shuffle** keeps the current item first
and randomizes the rest. Repeat one loops the current item; repeat all wraps
the queue. With repeat off, playback stops after the last file.

**Save playlist** stores a named copy of the queue order. On **Playlists**,
click a name to replace the queue and play, or **+** to append. Expand **Show
files** to inspect a list. To revise it, edit the queue and use the playlist's
replace button. Renaming or deleting a playlist never changes the media.
Cinema supports up to 2,000 unique files per queue and 64 saved playlists.

Reopening Cinema restores the queue without autoplay. Manual playback resumes
from the saved position; automatic advances and repeats start at the beginning.
Positions save about every five seconds and on pause, switching and exit.
The first second and final 1.5 seconds are not bookmarked. **Settings** can
disable resume. **History** holds up to 200 recent paths; forget an entry or
clear history to also forget resume points.

### Subtitle tracks and corrections

Cinema checks next to the media file for matching names such as `Film.srt`,
`Film.vtt` or `Film.en.srt` when playback opens. Mixed drops pair by name,
regardless of file order. An unmatched track can accompany one media file;
with several files, give each track a matching name. Subtitle-only drops match
the queue or attach to the current item. With no media queued you can inspect
tracks first, then open the matching media before closing Cinema.

On **Subtitles**, **Add tracks** (Ctrl+L) explicitly attaches to the current
file. Choose among up to 16 tracks, reload from disk or unlink without deleting.
Unlinking stops automatic pairing for that item until **Find nearby**. Adjust
the per-track delay by up to ten minutes either way; positive is later.
**Appearance** changes text size, boldness, color, background and bottom margin.

Search cues with Ctrl+F, jump to **Current**, or click a cue to seek. **Edit &
export** pauses playback. Revise cue text and start/end times in milliseconds,
then save a **new** UTF-8 SRT copy. Export applies the delay, trims cues at zero
and omits cues wholly before zero. Closing the editor discards unsaved changes.

### Requirements and limits

- Cinema plays local files inside the app using Windows MediaPlayer's native
  audio clock and Direct3D 11 frame server. Actual decoding, seeking and speeds
  depend on Windows media features and installed codecs. Try H.264/AAC MP4
  or PCM WAV if a file fails. Video readback fits within 1920 × 1080 (rotated
  for portrait); slow displays may skip frames rather than queue stale video.
- Use ordinary drive-letter paths. URLs, network drives, protected media,
  disc menus and external playlist formats are not supported.
- Subtitles are plain text, not embedded tracks. Use UTF-8 or BOM-marked UTF-16,
  up to 8 MiB, 50,000 cues and 16 KiB of text per cue. Invalid blocks are
  skipped. Styling and WebVTT layout are not preserved; long or overlapping
  captions can be clipped. Tagged sidecar discovery checks up to 4,096 folder entries.
- `%LOCALAPPDATA%\Rusty\Cinema.WinUI\library.json` stores paths, track links,
  positions and settings in plain text (16 MiB limit), not media or cue text.
  Moved files must be opened again. An unreadable library is left untouched;
  move it aside and restart Cinema to create a fresh one.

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

To reuse inputs, drop them into the app first. **Attach last drop** adds up to
64 local paths to a draft. Saving records the paths in plain text, not the files
or unsaved changes. Review the list and use **Open inputs in this view** to send
it through the normal drop handler. Existing format and item limits still apply.
Removing a workset never removes source files.

## WinUI 3 and local builds

The Windows downloads use WinUI 3 and a local Rust engine. Settings and
Worksets live in `%LOCALAPPDATA%\Rusty\Cinema.WinUI`, separate from the classic app.

For a framework-dependent build, use the .NET 10 SDK, Windows App Runtime 2, stable Rust
for MSVC, Visual C++ tools and the Windows SDK:

```powershell
dotnet build .\winui\RustyCinema.csproj -c Release -r win-x64 -p:Platform=x64
cargo test --locked --release --manifest-path .\winui\engine\Cargo.toml
```

Open `Cinema.exe` in the build output. Keep `rusty-cinema-engine.exe` and
the other output files beside it. Press **Ctrl+Alt+J** for Worksets and help.

For a self-contained build, run `.\release.ps1` from the repository root.
It checks the Rust engine, publishes the WinUI project and verifies the ZIP
under `dist`. The root Cargo project also contains the classic interface.
GitHub Actions builds x64 and ARM64, checks the installers against the ZIPs,
and publishes both formats and checksums only for the PR merge at the tip of `main`.

## Build

Use stable Rust with the MSVC toolchain, Visual Studio C++ build tools and the Windows SDK. Run `cargo test --locked` and `cargo clippy --locked --all-targets -- -D warnings`.

For a native WinUI build, run `.\release.ps1 -Architecture x64` or `.\release.ps1 -Architecture arm64` with the corresponding Rust target and MSVC libraries installed. Run tests on the target architecture when cross-compiling.

### Build the Windows installer

From the repository root in PowerShell 7.3 or later, with the .NET 10 SDK:

```powershell
.\release.ps1 -Architecture x64
.\installer\build.ps1 -Architecture x64
```

Use `arm64` in both commands for Windows on Arm. The installer script restores WiX 5.0.2
in a temporary folder and checks every installed file against the ZIP before writing
the MSI to `dist`.
