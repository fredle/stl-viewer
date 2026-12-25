# 3D Viewer - STL, 3MF & OBJ

Open STL, 3MF, OBJ, GLB and FBX models in a second, now that Microsoft's 3D
Viewer has left the Store.

Microsoft removed its 3D Viewer app in July 2026, and the suggested
replacement does not open STL, the main 3D-printing format. This is a small,
fast viewer for the files people download or export for printing: open one,
turn it round, check its size and whether it will print, take a picture of
it, or save it in another format.

## What it does

- Opens STL (binary and ASCII), 3MF (with units, base materials and colour
  groups, components and build transforms), OBJ (with MTL colours and
  textures), PLY (ASCII and binary, vertex and face colours), glTF 2.0
  (`.gltf` and `.glb`: meshes, node transforms, base colours, vertex colours
  and base-colour textures) and OFF. All readers are plain Rust in
  `src/formats/`.
- Open a file with **Open model** (Ctrl+O), by dropping it on the window,
  from **Recent**, or by passing its path on the command line, which is how
  Explorer's **Open with** starts the app.
  (Registering the file types with Windows is left to the installer package.)
  The Left and Right arrow keys step through the other models in the same
  folder.
- Loading runs on a worker thread with a progress bar. A generated binary
  STL of 2 million triangles (100 MB) was ready to draw in about 0.6 s on
  the development PC, with the print check done by 0.9 s (file already in
  the disk cache).
- Draws with OpenGL inside an egui paint callback (`src/viewport.rs`):
  vertex and index buffers are built off the UI thread and uploaded once.
  Solid, solid with edges, wireframe and see-through (X-ray) modes; smooth
  shading that keeps sharp edges sharp (crease angle 35 degrees) or flat
  shading; a studio light fixed to the camera; a ground grid.
- Orbit (drag), pan (right or middle drag, or Shift+drag), zoom (wheel or
  touchpad pinch), double-click to make a point the centre of rotation,
  fit to view (F), and Front, Back, Left, Right, Top, Bottom and 3D presets.
- Guesses which way is up: Z for STL, 3MF, PLY and OFF, Y for OBJ and glTF.
  Quarter-turn buttons for X, Y and Z fix the rest.
- Six model colours or the file's own colours, and a light or dark backdrop.
- The info column shows the bounding box (mm or inches), volume, surface
  area, triangle count, and a print check: open edges (holes), flipped
  faces, faces pointing inwards, non-manifold edges and the number of
  separate parts. Problem edges are drawn on the model in red (holes) and
  amber (flipped faces).
- **Repair** (free): one click removes duplicate and flat triangles, turns
  flipped faces and fills holes, shows the counts before and after, and saves
  STL or 3MF to a new file. It says so when something is left, such as a
  non-manifold edge. Your original file is never written to.
- **Measure**: click two points for the distance and its X, Y and Z parts.
- **Cut**: a cross-section along X, Y or Z; the cut face is drawn solid.
- **Save image** writes a PNG of the current view at 1920 px wide,
  optionally with a transparent background. It is drawn by a small software
  renderer (`src/snapshot.rs`) using the same camera, lighting and modes.
- **Convert** saves a copy as binary STL, 3MF (with colours), OBJ (with an
  MTL for colours) or binary PLY, in millimetres and turned the way it is
  shown.

Mesh loading (`formats`, `mesh`), the camera and scene (`camera`, `scene`,
`math`) and snapshot rendering (`snapshot`) have no egui dependency, so a
File Explorer thumbnail handler can reuse them later.

## Free and paid

Viewing, the info column, measuring, cutting and pictures are free.
Conversions are limited to three a day without a licence, but only once a
paid tier exists: `license::BUY_URL` is empty in 1.0, so there is no limit
and no Buy or licence UI. The licence module checks an Ed25519-signed key
(`STL1.<email>.<signature>`) offline; its public key is a placeholder to be
replaced before `BUY_URL` is set.

## Install

- Microsoft Store: search for "3D Viewer - STL, 3MF & OBJ".
- GitHub Releases: download and run the Setup from
  https://github.com/fredle/stl-viewer/releases. It installs for the current
  user without admin rights and keeps itself up to date.

## Where data lives

`%LOCALAPPDATA%\StlViewer\settings.json`: display preferences, the recent
files list, the automatic-update choice and, once a paid tier exists, the
licence key and the day's conversion count. Nothing else is written except
the pictures and converted files you save.

## Privacy

No telemetry, no account, no ads, and models are never uploaded. The app
makes two kinds of network request: the update check (Velopack, against
GitHub Releases, about once a day, can be switched off with **Automatically
update**), and the "What would make this better?" box, which sends only the
note you type, when you press Send.

## Building

    cargo build --release
    cargo test --release
    cargo run --release -- --shots target/shots [--theme dark]

`cargo test --release -- --ignored large_stl --nocapture` times opening a
generated 2-million-triangle STL; `-- --ignored demo_snapshots` writes
software-rendered PNGs of the demonstration models to `target/snapshots`.
