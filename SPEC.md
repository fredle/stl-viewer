# 3D Viewer - STL, 3MF & OBJ

Open STL, 3MF, OBJ and GLB models in a second, now that 3D Viewer has gone from Windows.

## Problem

Microsoft removed 3D Viewer from the Store on 1 July 2026 and its suggested replacement cannot open STL, the main 3D-printing format. People who download or export models for printing have nothing to double-click them with. New Store entrants are gaining ratings (41 in six weeks, 57 in six months); the top complaints are models opening sideways, nag notifications and no thumbnails.

## Features (1.0)

- Open STL (binary and ASCII), OBJ (with MTL colours), 3MF (zip and XML, with units and colours), PLY, GLB and glTF 2.0 (meshes, base colours and textures), OFF and FBX (binary and ASCII, read-only through ufbx: meshes, transforms and base colours, no animation) by drag and drop, file picker, command-line path, or as the Open-with handler; parsers in pure Rust; a 100 MB binary STL should open in a couple of seconds, loading off the UI thread with a progress bar
- Render with OpenGL through an egui_glow paint callback (the stack is eframe on glow; do not add wgpu): smooth and flat shading, a neutral studio light, ground grid, orbit, pan and zoom with mouse and touchpad, double-click to set the pivot, fit to view, and view presets (front, back, left, right, top, bottom, isometric)
- Guess the up axis (Z-up for STL and 3MF, Y-up for OBJ and GLB) so models do not open on their side, with one-click buttons to rotate 90 degrees about each axis
- Display modes: solid, wireframe, solid with edges, and see-through; pick the model colour and a light or dark backdrop
- Print-minded info panel: bounding box in mm and inches, triangle and vertex counts, volume and surface area, and a check for holes and flipped faces (open edges highlighted)
- Repair (0.2.0), free: one click removes duplicate and flat triangles, turns flipped faces and fills holes, shows before and after counts, says when a mesh could not be fully repaired, and saves STL or 3MF to a new file, never over the original
- Measure: click two points to get the distance; cross-section slider along X, Y or Z
- Save a PNG snapshot (with a transparent background option) and convert between STL, OBJ, PLY and 3MF
- Next and previous file in the same folder with the arrow keys, and a recent files list
- Free: all viewing, info, measuring and snapshots, and 3 format conversions a day. A one-off unlock removes the conversion limit
- Licence module modelled on C:/devel/code/mp3-converter/src/license.rs (read that file): an Ed25519-signed key checked offline, with its own key prefix STL1. Leave BUY_URL empty in 1.0, so the limits are off and no Buy or licence UI shows until a licence server exists; embed a well-formed placeholder public key marked to be replaced
- No ads, no account, nothing uploaded; no network use beyond the update check and the feedback box; download under 15 MB

## Non-goals

- No File Explorer thumbnails or preview pane in 1.0 (needs a separate shell-extension DLL; planned as the first update, so keep mesh loading and snapshot rendering in modules a DLL could reuse)
- No STEP, IGES or USDZ in 1.0; FBX was added in 0.1.3 (read-only)
- No editing or slicing; repair is the one-click fix only (no resizing, cutting or splitting non-manifold edges)
- No animation playback
- No wgpu or Vulkan dependency

## Evidence of demand

- https://www.windowscentral.com/microsoft/windows/microsoft-deprecates-3d-viewer-app
