#!/usr/bin/env python3
"""Build a Developer ID distribution, have Apple notarize the app and the disk image, and sign the update feed.

Nothing is published. The records in target/notary-<build> let --resume continue an interrupted run.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import plistlib
import re
import shutil
import subprocess
import time

os.chdir(Path(__file__).resolve().parents[1])
# The scripts called from here must agree on where things are built.
os.environ.pop("CARGO_TARGET_DIR", None)
dist = Path("target/dist")
app = dist / "Foldarion.app"
build = Path("build-number").read_text().strip()
version = re.search(r'^version = "([^"]+)"', Path("Cargo.toml").read_text(), re.M)[1]
image = dist / f"Foldarion-{version}-universal.dmg"
state = Path(f"target/notary-{int(build)}")
profile = os.environ.get("FOLDARION_NOTARY_PROFILE", "app.foldarion.notary")
ARCHS = ("arm64", "x86_64")


def run(*cmd):
    subprocess.run(cmd, check=True)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def signature(path, *options):
    return subprocess.check_output(["codesign", "-dv", "--verbose=4", *options, path],
                                   stderr=subprocess.STDOUT, text=True)


def signing_team(path):
    run("codesign", "--verify", "--deep", "--strict", path)
    info = signature(path)
    if "Authority=Developer ID Application:" not in info or "Timestamp=" not in info:
        raise SystemExit(f"Expected timestamped Developer ID signature on {path}")
    if path == app and "(runtime)" not in info:
        raise SystemExit("Hardened runtime is required")
    return re.search(r"^TeamIdentifier=(.+)$", info, re.M)[1]


def cdhash(path, *options):
    return re.search(r"^CDHash=(.+)$", signature(path, *options), re.M)[1]


def notarize(kind, archive, target):
    receipt = state / f"{kind}.json"
    log = state / f"{kind}-log.json"
    auth = ["-p", profile]
    if not receipt.exists():
        output = subprocess.check_output(["xcrun", "notarytool", "submit", archive,
                                          *auth, "--no-wait", "-f", "json"])
        receipt.write_bytes(output)
    job = json.loads(receipt.read_bytes())["id"]
    print(f"{kind} submission {job}", flush=True)
    if not log.exists():
        status = json.loads(subprocess.check_output(
            ["xcrun", "notarytool", "wait", job, *auth, "--timeout", "30m", "-f", "json"]))
        print(kind, status["status"], flush=True)
        run("xcrun", "notarytool", "log", job, *auth, log)
    data = json.loads(log.read_bytes())
    if data["jobId"] != job or data["status"] != "Accepted":
        raise SystemExit(f"Not accepted. Inspect {log}")
    # Match the exact binaries even on resume after another build or stapling.
    tickets = {(entry["path"], entry.get("arch")): entry["cdhash"]
               for entry in data["ticketContents"]}
    signed = {(f"{archive.name}/Foldarion.app", arch): cdhash(app, "--arch", arch)
              for arch in ARCHS}
    if kind == "dmg":
        signed[archive.name, None] = cdhash(target)
    for (path, arch), code in signed.items():
        if tickets.get((path, arch)) != code:
            raise SystemExit(f"Signed code mismatch for {path} ({arch})")
    if kind == "app" and data["sha256"] != digest(archive):
        raise SystemExit("Archive changed after submission")
    if kind == "dmg" and data["sha256"] != digest(archive):
        # Stapling modifies the disk image. Accept only the recorded final bytes.
        previous = state / "stapled.sha256"
        if not previous.exists() or previous.read_text() != digest(archive):
            raise SystemExit("Disk image changed after submission")
    elif subprocess.run(["xcrun", "stapler", "validate", target],
                        capture_output=True).returncode != 0:
        for attempt in range(5):
            if subprocess.run(["xcrun", "stapler", "staple", target]).returncode == 0:
                break
            time.sleep(5 * (attempt + 1))
    run("xcrun", "stapler", "validate", target)
    if kind == "dmg":
        (state / "stapled.sha256").write_text(digest(archive))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--resume", action="store_true", help="continue this build after interruption")
    args = parser.parse_args()
    if not os.environ.get("FOLDARION_SIGN_IDENTITY"):
        parser.error("Set FOLDARION_SIGN_IDENTITY to a Developer ID Application certificate fingerprint")
    if state.exists() and not args.resume:
        parser.error(f"{state} already exists. Use --resume or increment the build number")
    if not (state / "app.json").exists():
        run("python3", "scripts/licenses.py", "--check")
    state.mkdir(parents=True, exist_ok=True)
    archive = state / "Foldarion.zip"
    if not (state / "app.json").exists():
        run("./scripts/package-macos.sh", "--universal")
        archive.unlink(missing_ok=True)
        run("ditto", "-c", "-k", "--keepParent", app, archive)
    info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
    if (info["CFBundleIdentifier"], info["CFBundleVersion"], info["CFBundleShortVersionString"]) != (
            "app.foldarion", build, version):
        raise SystemExit("Unexpected application or version. Do not mix release builds")
    team = signing_team(app)
    framework = app / "Contents/Frameworks/Sparkle.framework"
    helpers = framework / "Versions/Current"
    for part in (framework, helpers / "Autoupdate", helpers / "Updater.app",
                 *helpers.glob("XPCServices/*.xpc")):
        if signing_team(part) != team:
            raise SystemExit(f"{part} is signed by another team")
    notarize("app", archive, app)
    run("spctl", "-a", "-t", "execute", "-vv", app)
    if not (state / "dmg.json").exists():
        run("./scripts/dmg-macos.sh")
    if signing_team(image) != team:
        raise SystemExit("Mismatched signing team")
    notarize("dmg", image, image)
    run("spctl", "-a", "-t", "open", "--context", "context:primary-signature", "-vv", image)
    run("hdiutil", "verify", "-quiet", image)
    checksum = Path(f"{image}.sha256")
    checksum.write_text(f"{digest(image)}  {image.name}\n")
    run("python3", "scripts/check-dmg-macos.py", image, "--release")
    # The feed signs the final bytes, with the ticket attached.
    run("python3", "scripts/appcast-macos.py", image)
    run("python3", "scripts/check-sparkle-macos.py", dist / "appcast.xml")
    output = state / "assets"
    output.mkdir(exist_ok=True)
    for artifact in (image, checksum, dist / "appcast.xml"):
        shutil.copy2(artifact, output)
    print(f"Verified files in {output}. Nothing published.")


if __name__ == "__main__":
    main()
