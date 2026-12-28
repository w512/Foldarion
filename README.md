# Foldarion

**Foldarion** is a native cross-platform app written in Rust that shows what takes up your disk. It scans a folder or a volume and draws the sizes of files and folders as an interactive [treemap](https://en.wikipedia.org/wiki/Treemapping): the area of each rectangle is proportional to the size of the item.

![Rust](https://img.shields.io/badge/Rust-1.88%2B-orange?logo=rust) ![Platforms](https://img.shields.io/badge/platforms-Windows%20%7C%20Linux%20%7C%20macOS-blue)

![The map of a home folder, colored by file type](screenshots/map.png)

| Mark several items and move them to the trash at once | Light theme, a color for each folder |
| --- | --- |
| ![Two marked files in the Downloads folder](screenshots/marks.png) | ![The same home folder in the light theme](screenshots/light.png) |

## Features

- Scan a folder, a whole mounted volume, or a folder dropped into the window.
- Parallel scanning in the background: the interface stays responsive and shows the number of files, the speed and the current path; a scan can be cancelled.
- A squarified treemap with labels, hover highlighting, a tooltip (full path, size, share) and a threshold for small blocks.
- A choice of map depth: 2, 3 or 4 nested levels, or all of them down to single files (the **View** menu).
- Rescanning a single folder from the context menu: the map stays usable, and the selection and marks are kept.
- Moving around the tree: breadcrumbs, going up, double-clicking a folder, and keyboard control.
- A folder tree to the left of the map: items are sorted by size, and the list and the map follow each other. It can be hidden in the **View** menu.
- Search by name, a panel with the 30 largest files, three color schemes, light, dark and system themes, binary and decimal units, and a colorblind-safe palette.
- Highlighting of one file type: a click on it in the legend of the **By file type** scheme dims everything else and lists the largest files of that type.
- A context menu for each item: reveal it in the file manager, copy its path, or move it to the trash after a confirmation.
- Deleting several items at once: mark them, check their total size, and move them to the trash in one go.
- The last folder and the view settings are kept between runs.

## Install

Download Foldarion from the [releases](https://github.com/w512/Foldarion/releases):

- **macOS 12 or later**, Apple Silicon or Intel: the `.dmg`, signed and notarized.
- **Windows 10 or 11**, x64: the `-setup.exe`. It is not signed, so Windows may show a warning.
- **Linux**, x86_64 with Vulkan and glibc 2.39: the `.deb` or the `.AppImage`.

The app is developed on macOS and has had little use on Windows and Linux so far. On macOS, **Foldarion → Check for Updates…** installs new versions.

## Build from source

You need stable Rust **1.88 or newer**.

```sh
git clone https://github.com/w512/Foldarion.git
cd Foldarion
cargo run --release
```

For development this is enough:

```sh
cargo run
```

The interface is built with [GPUI](https://gpui.rs) and drawn by the graphics card: with Metal on macOS, Direct3D on Windows and Vulkan on Linux. The first build takes several minutes. Linux needs `pkg-config` and the development packages for Wayland, X11 (`xcb`, `xkbcommon`), `fontconfig` and Vulkan; their exact names depend on the distribution. The app targets Windows 10+, Linux x86_64 and macOS 12+ (Apple Silicon and Intel).

Once it is running, click **Choose folder…**, open the **Disk…** menu to scan a mounted volume, or drop a folder into the window.

### The macOS app

```sh
scripts/package-macos.sh              # for this Mac's processor
scripts/package-macos.sh --universal  # for Apple Silicon and Intel
```

The finished app is `target/dist/Foldarion.app`; you can move it to Applications and open it with a double click. It is signed locally (ad hoc), so a copy downloaded on another Mac has to be allowed once in System Settings. [RELEASING.md](RELEASING.md) describes how releases are made.

## Controls

| Action | How |
| --- | --- |
| Select a block | click |
| Open a folder | double-click its block, or `Enter` for the selected folder |
| Open a folder or show a file from the tree | click its row; the arrow or a double click unfolds it |
| Go up one level | the button in the breadcrumbs or `Backspace` |
| Move the selection on the map | arrow keys |
| Walk the folder tree with the keyboard | click the tree or press `T`, then `↑` `↓`; `→` `←` or `Enter` unfold and fold; `T` or a click on the map gives the arrow keys back to the map |
| Open the context menu | right-click |
| Mark for deletion or unmark | `Cmd`/`Ctrl` + click on a block or on a row of the tree or list, `Space` for the selected block |
| Highlight a file type | click it in the legend of the **By file type** scheme |
| Go to the search | `Cmd`/`Ctrl` + `F` |
| Cancel a scan / clear the selection, then the file type highlight | `Esc` |
| Show the help on controls | `?` or `F1` |

## How sizes are counted

- The size of a folder is the sum of the sizes of everything in it. By default this is the length of the files; **View → Size** can switch to the space they really take on the disk (**Space on disk**). It is smaller for sparse and compressed files and for cloud files that are not downloaded, and larger for tiny ones. The tooltip shows both numbers.
- Copies of files that share space on the disk (APFS clones, reflinks) are each counted in full.
- Symbolic links are not followed and count as `0` bytes, which rules out cycles and double counting.
- Items that cannot be accessed do not stop a scan. The number of skipped items is shown in the status bar, and the total may be too low.
- Hard links may be counted several times in the current version.
- A scan of `/` skips `/proc`, `/sys`, `/dev` and `/run` on Linux, and `/dev` and `/System/Volumes/Data` on macOS, so as not to count virtual or duplicate data.
- Other volumes mounted inside the scanned folder (external and network drives, disk images) are not counted by default; the status bar shows how many there are. To count them, clear **Skip other volumes inside** in the **Disk…** menu. The volumes of one APFS container count as one disk.

## Development

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --all
cargo build --release
```

The main parts of the project:

- `src/model/` — a compact filesystem tree in an index-based arena, and size aggregation;
- `src/scan/` — the background walk with `jwalk`, the progress channel and cancellation;
- `src/layout/` — our own implementation of the squarified layout;
- `src/state.rs` — the app state without the window: scanning, the open tree, marks, search;
- `src/app.rs`, `src/app/` — the GPUI window: events, panels, tests;
- `src/ui/` — drawing of the treemap, the folder tree, colors and icons;
- `src/update.rs` — updates through [Sparkle](https://sparkle-project.org) on macOS;
- `assets/icon/`, `scripts/` — the app icon, the packages and the releases.

The release profile enables LTO and a single codegen unit and strips symbols, for a smaller and faster binary.

## License

Copyright © 2026 Nick Blokhin

Foldarion is free software: you can use, change and share it under the terms of the [GNU General Public License, version 3](LICENSE). It comes without any warranty.

GPUI and gpui-kit are distributed under Apache-2.0, and the [Lucide](https://lucide.dev) icons under ISC. [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt) has the licenses of everything the app contains; after changing the dependencies, update it with `python3 scripts/licenses.py`.
