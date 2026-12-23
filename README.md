# Foldarion

**Foldarion** is a native cross-platform app written in Rust that shows what takes up your disk. It scans a folder or a volume and draws the sizes of files and folders as an interactive [treemap](https://en.wikipedia.org/wiki/Treemapping): the area of each rectangle is proportional to the size of the item.

![Rust](https://img.shields.io/badge/Rust-1.88%2B-orange?logo=rust) ![Platforms](https://img.shields.io/badge/platforms-Windows%20%7C%20Linux%20%7C%20macOS-blue)

## Features

- Scan a folder, a whole mounted volume, or a folder dropped into the window.
- Parallel scanning in the background: the interface stays responsive and shows the number of files, the speed and the current path; a scan can be cancelled.
- A squarified treemap with labels, hover highlighting, a tooltip (full path, size, share) and a threshold for small blocks.
- Moving around the tree: breadcrumbs, going up, double-clicking a folder, and keyboard control.
- Search by name, a panel with the 30 largest files, three color schemes, light, dark and system themes, binary and decimal units, and a colorblind-safe palette.
- A context menu for each item: reveal it in the file manager, copy its path, or move it to the trash after a confirmation.
- The last folder and the view settings are kept between runs.

## Quick start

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

On Linux, building the GUI may need the system development packages that provide GTK and `pkg-config`; their exact names depend on the distribution. The app targets Windows 10+, Linux x86_64 and macOS (Apple Silicon and Intel).

Once it is running, click **Choose folder…**, open the **Disk…** menu to scan a mounted volume, or drop a folder into the window.

## Controls

| Action | How |
| --- | --- |
| Select a block | click |
| Open a folder | double-click its block, or `Enter` for the selected folder |
| Go up one level | the button in the breadcrumbs or `Backspace` |
| Move the selection | arrow keys |
| Open the context menu | right-click |
| Cancel a scan / clear the selection | `Esc` |

## How sizes are counted

- The size of a folder is the sum of the logical sizes (`metadata.len()`) of everything in it, not the number of blocks taken in the filesystem.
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
- `src/ui/` — drawing of the treemap, the breadcrumbs and the embedded set of Tabler icons;
- `src/app.rs` — the app state and the UI.

The release profile enables LTO and a single codegen unit and strips symbols, for a smaller and faster binary.

## License

The source code has no license yet. The embedded Tabler Icons font is distributed under the MIT license; its text is in [`assets/tabler-icons-LICENSE`](assets/tabler-icons-LICENSE).
