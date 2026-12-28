# Foldarion 0.1.0

Foldarion shows what takes up your disk. It scans a folder or a whole disk and draws the sizes of files and folders as an interactive treemap. This is the first public version.

## Highlights

- **Treemap.** Double-click a folder to open it. Choose how many levels are shown, down to single files.
- **Largest files, search and file types.** Find what is worth deleting without walking through folders.
- **Cleaning up.** Mark several items, check their total size and move them to the trash after a confirmation.
- **File size or space on disk.** Switch between them without a new scan.

See the [changelog](https://github.com/w512/Foldarion/blob/v0.1.0/CHANGELOG.md) for all changes.

## Install

- **macOS 12 or later**, Apple Silicon or Intel: open `Foldarion-0.1.0-universal.dmg` and drag Foldarion to Applications. The app and the image are signed and notarized.
- **Windows 10 or 11**, x64: run `Foldarion-0.1.0-x64-setup.exe`. It installs for the current user, without administrator rights. The installer is not signed, so Windows may show a warning.
- **Linux**, x86_64 with Vulkan and glibc 2.39 (Ubuntu 24.04, Debian 13 or later): install `Foldarion-0.1.0_amd64.deb`, or make `Foldarion-0.1.0-x86_64.AppImage` executable and run it.

The app is developed on macOS. The packages for Windows and Linux are built and started automatically, but have had little use so far. Please [report](https://github.com/w512/Foldarion/issues) what does not work.

`SHA256SUMS.txt` has the checksums of the Windows and Linux files.
