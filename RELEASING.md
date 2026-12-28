# Releasing Foldarion

The macOS app is built, signed and notarized on a Mac. GitHub Actions builds the packages for Windows and Linux and creates a draft with them when a tag is pushed. Publication is a separate step.

## Prepare a build

1. Set the version in `Cargo.toml` and run `cargo check` to update `Cargo.lock`.
2. Update [CHANGELOG.md](CHANGELOG.md) and [RELEASE_NOTES.md](RELEASE_NOTES.md). The first line of the notes is `# Foldarion <version>`.
3. Run the checks in [README.md](README.md). If the dependencies have changed, run `python3 scripts/licenses.py`.
4. Run `python3 scripts/build-number.py next`. It raises `build-number` when the code differs from the previous build. Sparkle compares this integer. Commit the new number before tagging.

## Build the Windows and Linux packages

Run **Actions → Packages → Run workflow** on master before tagging. It runs the tests, builds the packages, installs them, starts the app and uninstalls it. Nothing is published. Try the files from the workflow on real systems:

- `Foldarion-<version>-x64-setup.exe`, not signed
- `Foldarion-<version>_amd64.deb`
- `Foldarion-<version>-x86_64.AppImage`

The scripts are `scripts/package-windows.ps1` and `scripts/package-linux.sh`.

## Signing setup

This part and the next one are for macOS.

Keep private keys and account credentials outside the checkout. Four things are needed.

- A Developer ID Application certificate: `security find-identity -v -p codesigning`.
- A notarytool Keychain profile, created once with `xcrun notarytool store-credentials <name>`.
- The Sparkle signing key for `SUPublicEDKey` in `scripts/package-macos.sh`. Its Keychain account is `app.foldarion`.
- Both Rust targets: `rustup target add aarch64-apple-darwin x86_64-apple-darwin`.

Back up the Sparkle key. Without it, installed copies refuse every later update. `generate_keys` is in the folder printed by `./scripts/sparkle-macos.sh`:

```sh
target/sparkle-2.11.0/bin/generate_keys --account app.foldarion -x <file outside the checkout>
```

## Create the macOS files

```sh
export FOLDARION_SIGN_IDENTITY="<Developer ID Application certificate fingerprint>"
export FOLDARION_NOTARY_PROFILE="<name>"
python3 scripts/release-macos.py
```

The script sends the app to Apple, attaches its ticket, then does the same with the disk image. It installs the app from the image into a temporary folder and starts it, signs the Sparkle feed for the final image and runs a test update from a server on this Mac.

After an interruption, use `--resume` for the same build, and keep `target/notary-<build>/` until it is done. If Apple refuses, the reason is in `app-log.json` or `dmg-log.json` there.

The three files are in `target/notary-<build>/assets/`:

- `Foldarion-<version>-universal.dmg`
- `Foldarion-<version>-universal.dmg.sha256`
- `appcast.xml`

Test this image on another Mac before publishing. Any change to the code needs a new build number, a new image and a new feed.

## Publish after approval

Push the reviewed commit to master, then tag it:

```sh
git tag -a v<version> -m "Foldarion <version>"
git push origin refs/tags/v<version>
```

The workflow builds the packages again, checks that the tag matches the version and creates a draft with the three packages and `SHA256SUMS.txt`. It never changes a published release. Attach the three macOS files to the draft, nothing else from `target/`.

Publish the release as the latest one, not as a pre-release: installed copies read the feed from [releases/latest](https://github.com/w512/Foldarion/releases/latest/download/appcast.xml). Every later release needs its own `appcast.xml`, or the update check fails.

After publishing, compare the downloaded files with the local ones and update an earlier build with **Check for Updates…**.
