<p align="center"><img src="assets/icon.png" width="96" alt="SwiftView"></p>

<h1 align="center">SwiftView</h1>

<p align="center"><b>A blazing-fast, borderless image &amp; video viewer for Windows</b><br>
One portable exe. Huge photos open instantly; thumbnails, video, compare and culling in one place.</p>

<p align="center"><a href="README.md">简体中文</a> · <a href="README.ja.md">日本語</a> · <b>English</b></p>

![Browser](docs/screenshots/browser.png)

| Compare | Viewer + info drawer | 4 themes |
|---|---|---|
| ![Compare](docs/screenshots/compare.png) | ![Viewer](docs/screenshots/viewer.png) | ![Themes](docs/screenshots/themes.png) |

> The interface is available in English, 日本語 and 中文. Switch any time in Settings → General → Language; the first launch follows your Windows display language.

## Highlights
- **Fast**: Rust + wgpu (DX12). Background decoding with read-ahead, tiled rendering for huge images (30,000 px / 100 MB+ stays smooth), embedded previews first for large files on slow HDDs.
- **Viewing**: hold left button for 1:1, wheel zoom, ICC color management, animated images, HEIC / AVIF (via system codecs), EXIF info drawer.
- **Browsing**: folder tree, favorites, virtualized thumbnail grid (10,000+ files, redb cache), per-folder sort memory, search.
- **Organizing**: one-key move / copy to folders 1–9, delete to Recycle Bin, everything undoable with Ctrl+Z; batch operations on multi-selection.
- **Picks & Compare**: press P to flag picks and filter to picks only; compare 2–4 images side by side with synced zoom, pan and 1:1.
- **Video**: Media Foundation hardware decoding, PotPlayer-style keys, frame stepping, hold → for 3× speed, screenshots with a timeline overlay, markers exported as Premiere CSV, lossless ffmpeg trimming, hover scrubbing on thumbnails.
- **Works like File Explorer**: thumbnail and details views, an editable address bar, back / forward / refresh; drag files out to Premiere, Photoshop, chat apps or Explorer, and drop files in from Explorer (copied into the current folder or a subfolder, Shift = move); cut / copy / paste files, new folder, rename / delete folders, Properties, Open with; Alt+← / Alt+→ jump up / down a folder level.
- **Looks**: Light / Dark (eye-care) / Studio (video-editor style) / Custom (with your own background image) themes, all recolorable; every shortcut is customizable.
- **History**: the home page lists recently opened folders and files, and videos resume where you left off. On by default; turn it off in Settings → General, which also wipes it.
- **Three languages**: English / 日本語 / 中文, switchable live in Settings → General → Language.

## Download & setup
1. Download `SwiftView.exe` from [Releases](../../releases) and run it from any folder (Windows 10 / 11, x64). No installer.
2. To open images with it by double-click: Settings → General → System → register, then pick SwiftView as default in the Windows Settings page that opens.
3. Clip export needs [ffmpeg](https://ffmpeg.org/download.html): put it next to the exe, on PATH, or in an `FFmpeg` folder on any drive and it will be found automatically.

## Usage

### Three screens
- **Browser** (start without arguments / open a folder / press Enter or Esc while viewing / double-click a fitted image).
- **Viewer**: double-click a thumbnail, or select it and press Enter.
- **Compare**: select 2–4 images in the browser and press C.

#### Browser keys
| Action | Keys |
|---|---|
| Move selection | Arrows / PgUp PgDn / Home End |
| Open | Enter / double-click |
| Up / down a folder level | Alt+← or Alt+↑ or Backspace / Alt+→ or Alt+↓ (enters the selected folder; with none selected, goes back down the way you came up) |
| Back / forward | Mouse side buttons / top-bar buttons |
| Type a path | Ctrl+L / F4 / click the empty part of the address bar |
| Refresh / new folder | F5 / Ctrl+Shift+N |
| Cut / copy / paste files | Ctrl+X / Ctrl+C / Ctrl+V (works with Explorer; an image on the clipboard is pasted as a PNG) |
| Copy path / Properties | Ctrl+Shift+C / Alt+Enter |
| Thumbnails / details view | Ctrl+Shift+2 / Ctrl+Shift+6 (click a column header to sort) |
| Drop files from Explorer | Empty area = copy here, on a folder = copy into it; hold Shift = move; on the address bar = open |
| Drag onto a subfolder inside the window | Move (hold Ctrl = copy), undo with Ctrl+Z |
| Search | Ctrl+F (Esc clears) |
| Thumbnail size | Ctrl+wheel / slider in the top bar |
| Delete, sort into folders, rename, copy, undo | Same as the viewer (applies to the whole multi-selection; Ctrl+Z undoes the whole batch) |
| Multi-select | Ctrl+click / Shift+click / Shift+arrows / Ctrl+A, Esc to clear |
| Pick / unpick | P (also in viewer and compare) |
| Compare 2–4 selected | C |
| Copy the image itself | Right-click → Copy image (Ctrl+C in the viewer) |
| Drag to other apps | Drag a thumbnail out (Premiere, Photoshop, browser upload boxes, chat apps, Explorer); hold Shift while starting the drag to move |
| Filter | Top bar: All / Images / Videos / Picks; next/previous in the viewer follows the filter |

#### Compare
All cells are synced: same pixel scale and same relative center, so images of different resolutions line up on the same spot.
Wheel to zoom, drag to pan, hold to see 1:1, 0 / R to reset; 1–4 or ←→ to select a cell; P to pick; Delete / X to Recycle Bin; Backspace removes from compare only; Enter views alone (Esc returns to compare); Esc / C exits.

#### Viewer keys
| Action | Keys / mouse |
|---|---|
| Previous / next | ← → / A D / PgUp PgDn (hold to repeat) |
| First / last | Home / End |
| Hold to zoom 1:1 | Hold the left button on the image, move to explore, release to snap back |
| Zoom | Wheel (around the pointer) / = - |
| Fit to window | 0 / R / double-click (when zoomed) |
| 1:1 | Alt+1 |
| Pan | Drag when zoomed |
| Move / resize window | Drag empty area or Alt+drag / drag edges |
| Window size | Opening an image sizes the window to it, always fully on screen (Settings → General → Display to turn off) |
| Back to browser | Enter / Esc / double-click when fitted |
| Rotate 90° (view only, file untouched, resets on the next image) | Ctrl+R clockwise / Ctrl+L counterclockwise |
| Shortcut list for the current screen | F1 |
| Quit from the browser / home page | Esc twice (the first press shows a hint, so it never closes by accident) |
| Context menu | Copy image or path, show in Explorer, rename, move / copy to, delete |
| Copy image | Ctrl+C |
| Rename | F2 (undo with Ctrl+Z) |
| Settings | Ctrl+, |
| Fullscreen (cursor and HUD hide after 2 s) | F / F11 |
| HUD / debug info | Tab / F12 |
| Info drawer | I (or move the mouse to the right edge when maximized) |
| Delete to Recycle Bin (no prompt) | Delete / X |
| Move to folder 1–9 | 1–9 (asks for a folder the first time) |
| Copy to folder 1–9 | Shift+1–9 |
| Reassign folder 1–9 | Ctrl+1–9 |
| Undo delete / move / copy / rename | Ctrl+Z |
| Color management on / off | Ctrl+Shift+C |

#### Video (mp4 / mov / mkv / webm / avi / wmv / m4v / mts / m2ts / 3gp)
| Action | Keys / mouse |
|---|---|
| Play / pause | Space / click the video |
| Seek ∓5 s | ← → (Ctrl = 30 s, Shift = 1 s) |
| Volume ±5% / mute | ↑ ↓ / wheel, M |
| Speed up / down / reset | C / X / Z |
| Frame forward / back | F or . / , |
| Hold → for temporary 3× (tap = +5 s) | → |
| Speed presets 0.5 / 1 / 1.5 / 2 / 3× | Shift+. / Shift+, |
| Zoom / 1:1 / fit | Ctrl+wheel or = - / Alt+1 / 0 |
| In / out / clear | Shift+I / Shift+O / Ctrl+Shift+X |
| Export clip (lossless ffmpeg, into `_clips`) | Ctrl+Shift+E |
| Loop | L |
| Fullscreen | Double-click / F11 |
| Screenshot with timeline / clean screenshot | S / Shift+S or Ctrl+E |
| Add marker / remove nearby | B / Shift+B |
| Previous / next marker | [ / ] |
| Export markers as CSV (Premiere columns) | Ctrl+Shift+B |
| Preview a time | Hover the progress bar; hover a video thumbnail and move left / right |
| Codec, fps, bitrate, HDR, audio | I (info drawer) |

All shortcuts can be changed in Settings → Shortcuts. Press F1 anywhere for a cheat sheet.

## Known limitations
- Windows 10 / 11 (x64) only.
- Playable video codecs depend on the codecs installed in Windows; HEVC / AV1 need the extensions from the Microsoft Store.
- Lossless trimming (`-c copy`) cuts at keyframes, so a clip may start up to 1–2 s before the in point.
- Compare-mode keys are fixed for now and can't be changed in Settings.

## Build
```
cargo build --release            # on Windows (MSVC or GNU toolchain)
# cross-compile from Linux: rustup target add x86_64-pc-windows-gnu && apt install gcc-mingw-w64-x86-64
cargo build --release --target x86_64-pc-windows-gnu
```
Architecture notes (Chinese): [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Configuration & data
- Everything is in the Settings panel (Ctrl+, or the gear icon); the file is `%APPDATA%\SwiftView\config.toml`. Put a `SwiftView.toml` next to the exe for portable mode.
- Thumbnail cache: `%LOCALAPPDATA%\SwiftView\thumbs.redb` (location and size limit configurable).
- History: `history.json` in the config folder (deleted when history is turned off).
- Markers and picks: `marks.json` in the config folder; folder sort memory: `folder-sort.json`. All can be cleared in Settings → 缓存 (Cache).
- Log: `SwiftView.log` next to the exe (or in `%TEMP%`), overwritten on each start.

## License
[MIT](LICENSE)
