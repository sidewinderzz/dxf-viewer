# DXF Viewer changes

## 0.2.8 - 2026-12-15
- Send to: programs can register themselves in send-targets.d, so their Send button appears with no setup and disappears when they are uninstalled.

## 0.2.7 - 2026-12-09
- One window, many drawings: opening a drawing while DXF Viewer is running (double-click, Open with, several files at once) opens it in a new tab of the running window and brings it to the front, instead of starting another copy. Opening a drawing that's already open switches to its tab.
- Drawing tabs under the top bar, each keeping its own zoom and measurement. Close with × or a middle-click; Ctrl+Tab / Ctrl+Shift+Tab switch, Ctrl+W closes; All drawings lists every open one. Dropping several files opens them all.
- After an update, every open drawing is reopened.

## 0.2.6 - 2026-12-08
- Radii always show: clicking a fillet or arc usually lands on its midpoint or end snap, which used to give only a point. Now a snap on an arc or circle also shows its radius (or diameter), arc length and angle, and highlights the arc.
- Radius and diameter dimensions on the drawing are labelled R and Ø, Fusion style.
- Search skips developer cache folders (Cargo/Rust caches and any folder marked with CACHEDIR.TAG), so test files from build tools no longer show up.

## 0.2.5 - 2026-12-08
- New look: near-black navy surfaces with a brighter blue accent, the Inter typeface, softer corners and hairline borders, minimal tabs with an accent underline, and outline chips. Part previews are redrawn on the darker background.

## 0.2.4 - 2026-12-08
- Search results no longer carry a DXF label on every drawing; only DWG files are marked.

## 0.2.3 - 2026-12-08
- Search: click a drawing to select it and keep it in the preview pane; double-click (or Enter) opens it with the measuring tools. Up/Down (and Left/Right in the grid views) move the selection, Esc clears it.
- Big "Open and measure" button under the preview.
- File actions everywhere: Show in folder, Open with… (another program), Copy path, Copy file name, Copy folder path, Copy file (paste it into a folder, email or chat), and Send to. In Search they're on right-click and the preview pane's More…; in the Viewer they're in the new File menu and on right-click of the file name. Ctrl+Shift+C copies the open file's path.

## 0.2.2 - 2026-12-07
- Send to: targets can take a folder per send with their own manifest format ("batch"), and can be limited to certain file types ("extensions"), so DXF Viewer can feed programs that already have an inbox.

## 0.2.1 - 2026-12-07
- New app and file icons: a clean rounded tile with the format letters and a thin dimension line.
- The top bar no longer repeats the logo and name already shown in the window title.
- The Search tab remembers the location filter too, along with the view and DXF/DWG choices.
- "Send to …": hand a drawing to another program that watches an inbox folder (configured in send-targets.json; see the README).

## 0.2.0 - 2026-12-07
- New Search tab (Ctrl+F): finds every DXF and DWG on all your drives, including Google Drive, as you type. The index is saved, so results show instantly, and it refreshes in the background (about a million files in a few seconds).
- Every view shows a preview of the part: Details, Tiles, Medium and Large, plus a preview pane with the file's details. DWG previews come from the image stored in the file.
- Click a drawing to open it with the measuring tools. Right-click for Show in folder and Copy path.
- Filter by drive or Google Drive, DXF or DWG, sort by best match, name, date, size or folder, and add your own folders under Locations.
- "Make default for .dxf" button: shows which app opens .dxf files now and opens Windows' picker so you can choose DXF Viewer with one click.

## 0.1.2 - 2026-11-21
- Now open source under the MIT license, with releases published on GitHub.
- Release builds no longer contain the build machine's folder paths.

## 0.1.1 - 2026-11-19
- Two collinear lines now report the gap between them and their overall span (instead of "parallel, 0").
- Executable renamed to DXFView.exe so it never clashes with other installed "dxfviewer.exe" programs.
- Clearer message when a file is not a DXF.

## 0.1.0 - 2026-11-19
- First release: fast native DXF viewer (ASCII and binary DXF, R12 through 2018+), written in Rust.
- Draws lines, circles, arcs, polylines with bulges, splines (NURBS), ellipses, points, text, MTEXT, attributes, solids, leaders, dimensions and nested/arrayed/mirrored block inserts. Layer colours, true colour and layer visibility toggles.
- Fusion-style Measure: snap to endpoints, midpoints and centers; pick lines, circles, arcs and curves. One item gives length/diameter/radius/angle; two items give point distances, perpendicular distance for parallel lines, angle for non-parallel lines, and center-to-center plus edge-to-edge distances for circles. Click any value to copy it.
- mm/inch display with adjustable decimals; file units read from $INSUNITS (unitless files can be read as mm or inches).
- DWG files open through the free ODA File Converter (or LibreDWG) when installed; conversions are cached.
- Auto-update: checks a local update folder (Downloads\DXF-Viewer-Updates) and GitHub Releases, then installs silently and reopens the drawing.
- Per-user installer with .dxf / .dwg file associations and the DXF file-format icon.
