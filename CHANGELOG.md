# DXF Viewer changes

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
