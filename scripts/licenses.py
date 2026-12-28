#!/usr/bin/env python3
"""Collect the licenses of everything that is linked into the app in one file.

    python3 scripts/licenses.py          write THIRD-PARTY-LICENSES.txt
    python3 scripts/licenses.py --check  fail if that file is out of date

Run it after changing the dependencies. The texts come with the crates; for crates that leave
theirs out, scripts/licenses/ holds the files of their repositories.
"""
import json
import os
from pathlib import Path
import re
import subprocess
import sys

os.chdir(Path(__file__).resolve().parents[1])
output = Path("THIRD-PARTY-LICENSES.txt")
texts = Path("scripts/licenses")
TARGETS = ("aarch64-apple-darwin", "x86_64-apple-darwin",
           "x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu")
LICENSE_FILE = re.compile(r"licen[cs]e|copying|notice|copyright|patents", re.I)
NOT_TEXT = {".rs", ".py", ".toml", ".json", ".html", ".sh", ".svg"}
NOT_LINKED = {"tests", "test", "examples", "benches", "fuzz", "target"}

# Crates without a license file: which folder of scripts/licenses/ is theirs.
WITHOUT_TEXT = {
    "accesskit": "accesskit", "accesskit_atspi_common": "accesskit",
    "accesskit_consumer": "accesskit", "accesskit_macos": "accesskit",
    "accesskit_unix": "accesskit", "accesskit_windows": "accesskit",
    "block2": "objc2", "dispatch2": "objc2", "objc-sys": "objc2",
    "gpui-kit": "gpui-kit", "harfrust": "harfrust",
    "lyon_geom": "lyon", "lyon_path": "lyon",
    "pathfinder_geometry": "pathfinder", "pathfinder_simd": "pathfinder",
    "profiling": "profiling", "rust-i18n-support": "rust-i18n", "seahash": "seahash",
    "spirv": "rspirv", "svg_fmt": "rust_debug", "taffy": "taffy",
    "zed-xim-ctext": "xim-rs", "zed-xim-parser": "xim-rs",
    # Its repository has no license text either. It is offered under Apache-2.0, whose text
    # is the same for everyone.
    "mac": "rspirv",
}


def linked():
    """Name and version of every crate that ends up in the program on some platform."""
    found = set()
    for target in TARGETS:
        tree = subprocess.check_output(
            ["cargo", "tree", "--locked", "-e", "normal,no-proc-macro", "--target", target,
             "--prefix", "none", "--format", "{p}"], text=True)
        found |= {tuple(line.split()[:2]) for line in tree.splitlines() if line}
    return {(name, version[1:]) for name, version in found if name != "foldarion"}


def license_files(package):
    root = Path(package["manifest_path"]).parent
    files = [path for path in sorted(root.rglob("*"))
             if LICENSE_FILE.search(path.name) and path.is_file() and path.suffix not in NOT_TEXT
             and not path.name.startswith("update-copyright")
             and not NOT_LINKED & set(path.relative_to(root).parts[:-1])]
    if files:
        return files
    name = package["name"]
    folder = WITHOUT_TEXT.get(name) or ("objc2" if name.startswith("objc2") else None)
    if not folder:
        sys.exit(f"No license text for {name} ({package['license']}, {package['repository']}).\n"
                 f"Save the one of its repository in {texts} and add it to WITHOUT_TEXT.")
    return sorted((texts / folder).iterdir())


def collect():
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--locked"]))
    packages = {(p["name"], p["version"]): p for p in metadata["packages"]}
    components = [("Rust standard library", "MIT OR Apache-2.0", "https://github.com/rust-lang/rust",
                   sorted((texts / "rust").iterdir())),
                  ("Sparkle (macOS)", "MIT", "https://github.com/sparkle-project/Sparkle",
                   sorted((texts / "sparkle").iterdir()))]
    for key in sorted(linked()):
        package = packages[key]
        link = package["repository"] or f"https://crates.io/crates/{key[0]}"
        components.append((" ".join(key), package["license"] or "see the text", link,
                           license_files(package)))
    # Many crates share a text to the letter, apart from how its lines are broken.
    shared = {}
    for name, _, _, files in components:
        for file in files:
            text = file.read_bytes().decode("utf-8", "replace").replace("\r\n", "\n")
            text = "\n".join(line.rstrip() for line in text.split("\n")).strip("\n")
            if text:
                users = shared.setdefault(" ".join(text.split()), (text, []))[1]
                if name not in users:
                    users.append(name)
    line = "=" * 80
    parts = ["Foldarion is distributed under the GNU General Public License, version 3; see LICENSE.\n"
             "It contains the components listed here, under the licenses that follow the list.\n"
             "Not every component is part of the program on every platform.\n"]
    parts += [f"{name}\n    {license}\n    {link}" for name, license, link, _ in components]
    for text, users in shared.values():
        parts.append(f"\n{line}\n{', '.join(users)}\n{line}\n\n{text}")
    return "\n".join(parts) + "\n", len(components), len(shared)


def main():
    if sys.argv[1:] not in ([], ["--check"]):
        sys.exit(__doc__)
    content, components, count = collect()
    if sys.argv[1:]:
        if not output.exists() or output.read_text(encoding="utf-8") != content:
            sys.exit(f"{output} is out of date. Run python3 scripts/licenses.py")
    else:
        output.write_text(content, encoding="utf-8")
    print(f"{output}: {components} components, {count} texts")


if __name__ == "__main__":
    main()
