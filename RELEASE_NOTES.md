# Foldarion 1.0.1

This version fixes scans that seemed to hang, sometimes for minutes.

## What's new

- **No waiting for iCloud.** Folders whose content is only in the cloud, such as many books in Apple Books, are no longer opened. Earlier the system downloaded them during a scan, which took long and used up disk space. The status bar shows how many such folders there are.
- **Folders with very many files.** Their files are measured by several threads, and the counter keeps moving meanwhile.

See the [changelog](https://github.com/w512/Foldarion/blob/v1.0.1/CHANGELOG.md) for all changes.

## Install

- **macOS 12 or later**, Apple Silicon or Intel: open `Foldarion-1.0.1-universal.dmg` and drag Foldarion to Applications. The app and the image are signed and notarized.
- **Windows 10 or 11**, x64: run `Foldarion-1.0.1-x64-setup.exe`. It installs for the current user, without administrator rights. The installer is not signed, so Windows may show a warning.
- **Linux**, x86_64 with Vulkan and glibc 2.39 (Ubuntu 24.04, Debian 13 or later): install `Foldarion-1.0.1_amd64.deb`, or make `Foldarion-1.0.1-x86_64.AppImage` executable and run it.

The app is developed on macOS. The packages for Windows and Linux are built and started automatically, but have had little use so far. Please [report](https://github.com/w512/Foldarion/issues) what does not work.

`SHA256SUMS.txt` has the checksums of the Windows and Linux files.
