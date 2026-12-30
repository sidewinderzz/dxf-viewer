# DXF Viewer

A fast, free, native Windows viewer for DXF drawings (and DWG through a free converter), written in Rust, with Fusion-style measuring for checking parts. Open a file, click two things, read the distance.

![DXF Viewer icon](assets/generated/dxf-256.png)

## Download

Get the latest `DXF-Viewer-X.Y.Z-setup.exe` from [Releases](https://github.com/sidewinderzz/dxf-viewer/releases/latest) and run it. It installs per-user (no admin rights) and can register itself for `.dxf` and `.dwg` files. A portable zip is attached too: unzip it and run `DXFView.exe`.

Windows may show a SmartScreen warning because the installer isn't code-signed. Choose **More info → Run anyway**.

## Using it

### Search

The **Search** tab (Ctrl+F) finds every DXF and DWG on your computer as you type, like Everything but only for drawings, and shows a preview of each part.

- It searches all fixed drives, including **Google Drive for desktop** (its G: drive). Turn drives on or off, or add folders, under **Locations…** at the bottom right.
- Words match the file name or any folder in the path, so `trailer bracket` finds `...\Trailer\bracket 4x.dxf`.
- Views: **Details**, **Tiles**, **Medium** and **Large**, all with previews, plus a preview pane with the date, size and folder. DWG previews use the image stored inside the DWG.
- Click a drawing to select it and show it in the preview pane; double-click it (or press Enter, or use the big **Open and measure** button) to open it with the measuring tools. Arrow keys move the selection.
- Right-click a drawing (or use **More…** in the preview pane) for **Show in folder**, **Open with…**, **Copy path**, **Copy file name**, **Copy folder path** and **Copy file**. The Viewer has the same actions in its **File** menu, and Ctrl+Shift+C copies the open file's path.
- The index is saved, so results appear instantly. It refreshes in the background (about a million files in a few seconds), or click **Rescan**. Previews are cached in `%LOCALAPPDATA%\DXFViewer\thumbs`.

### Viewing and measuring

- **Open**: double-click a `.dxf` in Explorer, click a search result, drag a file onto the window, or press Ctrl+O.
- **Tabs**: every drawing opens in its own tab in the same window, even when you double-click files in Explorer while DXF Viewer is already open. Ctrl+Tab switches, Ctrl+W or a middle-click closes, and **All drawings** lists them. Start it with `--new-window` to get a separate window.
- **Navigate**: use the wheel to zoom at the cursor, drag with any mouse button to pan, and press **F** (or double-click empty space) to fit.
- **Measure**: hover to highlight. Near endpoints, midpoints and centers a snap marker appears. Click one or two items:

| Selection | Results |
|---|---|
| Line | Length, angle, ΔX/ΔY |
| Circle / arc | Diameter, radius, circumference / arc length, included angle |
| 2 points | Distance, ΔX, ΔY, angle |
| 2 parallel lines | **Perpendicular distance**, overlap, gap |
| 2 collinear lines | **Gap** between them, overall span |
| 2 non-parallel lines | **Angle**, minimum distance, intersection |
| 2 circles | **Center to center**, **edge to edge (nearest)**, farthest, inside wall gap, concentric radial gap |
| Line + circle | **Center to line**, **edge to line**, farthest edge |
| Point + circle | To edge (nearest), to center, to far edge |
| Anything + curve | Minimum distance |

  Click any value to copy it, or press Ctrl+C to copy the main one. Esc clears the selection.
- **Units**: the file's `$INSUNITS` is honoured. Display units can be mm or inches with 0–6 decimals, and unitless files can be read as mm or inches.
- **Layers**: toggle the layers in the side panel.

Supported: ASCII and binary DXF (R12 through 2018+) with lines, circles, arcs, polylines with bulges, splines, ellipses, points, text, MTEXT, attributes, solids, leaders, dimensions and nested, arrayed or mirrored block inserts. Hatch fills aren't drawn.

### Send to another program

DXF Viewer can hand a drawing to another program (a nesting, CAM or machine-control app) that watches an inbox folder. List the programs in `%LOCALAPPDATA%\DXFViewer\send-targets.json`:

```json
[{ "name": "My CAM", "inbox": "%LOCALAPPDATA%\\MyCam\\Inbox" }]
```

A **Send to My CAM** button then appears in the preview pane, the right-click menu and the viewer, as long as the folder that holds the inbox exists.

Programs can also register themselves, so their button appears with no setup: they write one target (same fields, plus `"exe"`, their own path) to `%LOCALAPPDATA%\DXFViewer\send-targets.d\<program>.json`, for example each time they start. A registered target is hidden once its `exe` no longer exists, so uninstalling the program removes the button. The hand-edited list wins if both name the same program. Each send copies the drawing into the inbox as `<unix-time>-<name>.dxf`, then writes `<unix-time>-<name>.json`:

```json
{ "format": "drawing-inbox/1", "file": "1765100000-bracket.dxf", "original_name": "bracket.dxf",
  "source_path": "C:\\Parts\\bracket.dxf", "sent_at": 1765100000, "sender": "DXF Viewer",
  "sender_version": "0.2.1", "size_bytes": 3120 }
```

Both files are written under a `.part` name and then renamed, the `.json` last, so a receiving app can treat a `.json` file as the signal that a drawing is complete.

Some programs take a folder per send instead. Add `"batch"` (and optionally `"extensions"` to limit which files the button appears for):

```json
[{ "name": "My Nester", "inbox": "%USERPROFILE%\\Documents\\MyNester\\Inbox", "extensions": ["dxf"],
   "batch": { "manifest": "send.json", "fields": { "format": "my-nester-send", "version": 1, "source": "DXF Viewer" } } }]
```

Each send is built in `<inbox>\<unix-time>-<name>.partial\`, holding the drawing and the manifest, then renamed without `.partial`. The manifest is `fields` plus `"document": "<name>"` and `"items": [{ "file": "<file name>", "name": "<name>", "qty": 1 }]`.

### DWG

DWG is Autodesk's closed format. When the free [ODA File Converter](https://www.opendesign.com/guestfiles/oda_file_converter) (or LibreDWG's `dwg2dxf`) is installed, DXF Viewer converts DWG files automatically and caches the result in `%LOCALAPPDATA%\DXFViewer\dwg-cache`.

### Making it the default for .dxf

While another program opens `.dxf` files, the top bar shows **Make default for .dxf**. Click it, choose **DXF Viewer**, then **Always**. (Windows only lets you make this choice yourself, not apps.) **Help → Windows Default Apps…** does the same for `.dwg`.

## Android app

`android/` is DXF Viewer for phones: find and open DXF, DWG and SVG files, pinch to zoom, and tap one or two things to measure them with the same measuring code as the PC viewer. DWG files open without a converter. The app has no internet permission, so drawings stay on the phone.

- **Tap** a line, hole or arc to measure it, and a second one to measure between them. **Hold** for a magnifier that snaps to endpoints, midpoints and centers. Tap a value to copy it.
- Files open from the in-app list (needs file access), from **Open a file** (which includes Google Drive), or with **Open with** and **Share** in other apps.
- SVG shapes become lines, arcs and circles that can be measured. An SVG with no real-world size says so, and you can choose how to read it.

It is a small Java shell (`android/src`) around a built-in page (`android/assets`), with the reader (`crates/dxfview-mobile`) compiled to WebAssembly. Build it with `android/build-wasm.sh`, `android/build-apk.sh` and `android/sign-apk.sh`; the *Android app* GitHub workflow does the first two and tries the result on an emulator. To work on the page in a desktop browser: `android/stage.sh /tmp/www && node android/test/serve.js /tmp/www <folder of drawings>`.

DWG reading is by [acadrust](https://github.com/hakanaktt/acadrust) (MPL-2.0, unmodified) and SVG reading by [usvg](https://github.com/linebender/resvg) (MIT/Apache-2.0).

## Updates

A few seconds after startup and then every four hours the app checks:

1. **A local update folder**, by default `%USERPROFILE%\Downloads\DXF-Viewer-Updates`, for a newer `DXF-Viewer-X.Y.Z-setup.exe`. Handy for testing your own builds.
2. **GitHub Releases** of this repository (anonymous, no account needed).

Either source can be switched off in **Help → Updates**. A found update is copied into a SHA-256 verified cache, and **Restart and update** runs the installer silently and reopens the drawing you had open. The app never sends anything except the GitHub release check.

## Building from source

You need Rust (the version is pinned in `rust-toolchain.toml`; `rustup` installs it automatically) and, for the installer, [NSIS](https://nsis.sourceforge.io/). `windres` (from MinGW or w64devkit) embeds the icon and version info; without it the build still works with a default icon.

```powershell
./scripts/build.ps1 -Fast -Run      # quick iteration: incremental build and launch, no installer
./scripts/build.ps1                 # release build + portable zip + installer at the current version
./scripts/build.ps1 -Bump           # bump the patch version first (installed copies only offer newer versions)
./scripts/build.ps1 -Bump -GitHub   # ...and publish it as a GitHub release
```

Outputs go to `dist\`, and the installer is also copied into the local update folder (skip with `-NoPublish`). `-GitHub` uses the same GitHub sign-in as `git push` (Git Credential Manager) or `GITHUB_TOKEN`, and only keeps it in memory.

`scripts/env.ps1` sets up the environment: if a `rust-tools` folder (rustup, cargo and w64devkit) sits next to the repo it's used, and build output is cached in a sibling `rust-target-dxf` folder so later builds only recompile this crate. It also remaps local paths so your user name isn't embedded in the exe.

Other useful commands:

- `cargo test` runs the parser, geometry and measurement tests.
- `DXFView.exe --check file.dxf` parses a file without opening a window and prints a summary.
- `DXFView.exe --qa-shot out.png [--qa-pick x,y] [--qa-hover x,y] [--qa-zoom f] file.dxf` renders a screenshot for visual checks.

## License

[MIT](LICENSE). Free to use, modify and share. The bundled Inter font is under the [SIL Open Font License](assets/fonts/OFL.txt).
