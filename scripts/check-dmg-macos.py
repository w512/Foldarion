#!/usr/bin/env python3
"""Verify the disk image, copy the app off it and see that it starts, quits and saves its settings."""
import hashlib
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import sys
import tempfile
import time

image = Path(sys.argv[1]).resolve()
checksum = Path(f"{image}.sha256").read_text().split()[0]
assert hashlib.sha256(image.read_bytes()).hexdigest() == checksum
with tempfile.TemporaryDirectory(prefix="foldarion-install-") as directory:
    tmp = Path(directory).resolve()
    mount = tmp / "volume"
    app = tmp / "Foldarion.app"
    subprocess.run(["hdiutil", "attach", "-readonly", "-nobrowse", "-quiet",
                    "-mountpoint", mount, image], check=True)
    try:
        assert (mount / "Applications").readlink() == Path("/Applications")
        subprocess.run(["ditto", mount / "Foldarion.app", app], check=True)
    finally:
        subprocess.run(["hdiutil", "detach", "-quiet", mount], check=True)
    subprocess.run(["codesign", "--verify", "--deep", "--strict", app], check=True)
    if "--release" in sys.argv[2:]:
        for artifact in (image, app):
            subprocess.run(["xcrun", "stapler", "validate", artifact], check=True)
        subprocess.run(["spctl", "-a", "-t", "execute", "-vv", app], check=True)
        if shutil.which("syspolicy_check"):
            subprocess.run(["syspolicy_check", "distribution", app], check=True)
    info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
    assert info["CFBundleIdentifier"] == "app.foldarion"
    assert image.name.startswith(f"Foldarion-{info['CFBundleShortVersionString']}-")

    executable = app / "Contents/MacOS" / info["CFBundleExecutable"]
    answer = subprocess.check_output([executable, "--version"], text=True).strip()
    assert answer == f"Foldarion {info['CFBundleShortVersionString']}", answer
    # The hardened runtime refuses a framework of another team.
    answer = subprocess.check_output([executable, "--updater-probe"], text=True).strip()
    assert answer == "updater: ok", answer

    # A home of its own keeps the settings of the user out of this.
    home = tmp / "home"
    home.mkdir()
    settings = home / "Library/Application Support/Foldarion/settings.conf"
    with subprocess.Popen([executable], cwd=tmp, env=dict(os.environ, HOME=str(home))) as process:
        try:
            time.sleep(4)
            assert process.poll() is None, "The app quit by itself"
            quit_it = ("ObjC.import('AppKit'); $.NSRunningApplication."
                       f"runningApplicationWithProcessIdentifier({process.pid}).terminate")
            subprocess.run(["osascript", "-l", "JavaScript", "-e", quit_it],
                           check=True, capture_output=True)
            assert process.wait(timeout=10) == 0
        finally:
            if process.poll() is None:
                process.kill()
    assert "theme=" in settings.read_text()
    print("DMG checksum, install link, updater, start, quit and settings passed")
