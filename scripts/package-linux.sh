#!/bin/bash
# Builds the Debian package and the AppImage on Ubuntu and tries them out.
# scripts/linux-deps.sh installs what the build needs.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
cargo +stable build --locked --release
mkdir -p target/dist
work=$(mktemp -d "$PWD/target/linux.XXXXXX")
trap 'rm -rf "$work"' EXIT
root="$work/AppDir"
dist="$PWD/target/dist"
# The name of the desktop file is the one the window gives (`app_id`).
id=foldarion
desktop="$root/usr/share/applications/$id.desktop"
install -Dm755 target/release/foldarion "$root/usr/bin/foldarion"
install -Dm644 assets/icon/icon.png "$root/usr/share/icons/hicolor/256x256/apps/$id.png"
install -Dm644 LICENSE "$root/usr/share/doc/foldarion/copyright"
install -Dm644 THIRD-PARTY-LICENSES.txt "$root/usr/share/doc/foldarion/THIRD-PARTY-LICENSES.txt"
mkdir -p "$(dirname "$desktop")"
cat > "$desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Foldarion
Comment=See what takes up your disk
Exec=foldarion
Icon=$id
Terminal=false
Categories=Utility;System;Filesystem;
Keywords=disk;usage;space;size;treemap;
StartupWMClass=$id
DESKTOP
desktop-file-validate "$desktop"

# The app ends by itself only if it cannot open a window.
starts() {
    local answer status=0
    answer=$("$@" --version)
    echo "$answer"
    [[ $answer == "Foldarion $version" ]]
    HOME="$work/home" XDG_CONFIG_HOME="$work/home" timeout 10 \
        dbus-run-session -- xvfb-run -a "$@" || status=$?
    [[ $status == 124 ]] || { echo "$* ended with $status" >&2; return 1; }
}
mkdir "$work/home"

cd "$work"
mkdir debian
printf 'Source: foldarion\n\nPackage: foldarion\nArchitecture: amd64\n' > debian/control
deps=$(dpkg-shlibdeps -O -e"$root/usr/bin/foldarion")
mkdir "$root/DEBIAN"
cat > "$root/DEBIAN/control" <<CONTROL
Package: foldarion
Version: $version
Architecture: amd64
Section: utils
Priority: optional
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Maintainer: Nick Blokhin <w512@users.noreply.github.com>
Homepage: https://github.com/w512/Foldarion
Depends: ${deps#shlibs:Depends=}, libvulkan1, xdg-desktop-portal
Recommends: mesa-vulkan-drivers
Description: Disk usage analyzer with an interactive treemap
 Foldarion scans a folder or a disk and shows the sizes of files and folders.
CONTROL
deb="$dist/Foldarion-${version}_amd64.deb"
dpkg-deb --root-owner-group --build "$root" "$deb"
dpkg-deb --info "$deb"
rm -r "$root/DEBIAN"

curl --fail --location --retry 3 -o linuxdeploy \
    https://github.com/linuxdeploy/linuxdeploy/releases/download/1-alpha-20251107-1/linuxdeploy-x86_64.AppImage
echo 'c20cd71e3a4e3b80c3483cef793cda3f4e990aca14014d23c544ca3ce1270b4d  linuxdeploy' | sha256sum -c -
chmod +x linuxdeploy
export OUTPUT="$dist/Foldarion-$version-x86_64.AppImage"
# The graphics libraries have to match the driver of the system.
exclude=()
for lib in 'wayland-*' gbm 'drm*' EGL GL 'GLX*' GLdispatch vulkan; do
    exclude+=(--exclude-library "lib$lib.so*")
done
APPIMAGE_EXTRACT_AND_RUN=1 ./linuxdeploy --appdir "$root" "${exclude[@]}" --output appimage
"$OUTPUT" --appimage-extract >/dev/null
if find squashfs-root -name 'libwayland-*' -o -name 'libvulkan*' -o -name 'libEGL*' -o -name 'libgbm*' | grep .; then
    echo "Graphics libraries are in the AppImage" >&2
    exit 1
fi
starts squashfs-root/AppRun

# From here on it changes the system.
if [[ -z ${CI:-} ]]; then echo "The package was not installed: this is not a CI runner"; exit; fi
sudo apt-get install -y "$deb"
[[ $(dpkg-query -W -f '${Version}' foldarion) == "$version" ]]
starts /usr/bin/foldarion
sudo apt-get remove -y foldarion >/dev/null
test ! -e /usr/bin/foldarion
ls -l "$dist"
