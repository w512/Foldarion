# Releasing Foldarion for macOS

The release files are built, signed and checked on this Mac. Publishing is a separate step: the scripts do not upload anything for users.

## Once on a new Mac

1. A **Developer ID Application** certificate in the keychain: `security find-identity -v -p codesigning`.
2. Access to Apple's notary service. You need an Apple ID, a Team ID and an [app-specific password](https://support.apple.com/en-us/102654):

   ```sh
   xcrun notarytool store-credentials app.foldarion.notary
   ```

   A profile with another name can be set in `FOLDARION_NOTARY_PROFILE`.
3. Both Rust targets: `rustup target add aarch64-apple-darwin x86_64-apple-darwin`.

Keys and passwords are not kept in the repository.

## Release files

1. Update the version in `Cargo.toml` and `Cargo.lock`, and run the checks from [README.md](README.md).
2. Increment the build number if the code has changed, and build:

   ```sh
   python3 scripts/build-number.py next
   export FOLDARION_SIGN_IDENTITY="<fingerprint of the Developer ID Application certificate>"
   python3 scripts/release-macos.py
   ```

   The script submits an archive with the app to Apple, attaches the ticket, packs the app into a DMG and has the image notarized the same way. At the end it copies the app out of the image and runs it for a few seconds.
3. If the build was interrupted: `python3 scripts/release-macos.py --resume`. Do not delete the records in `target/notary-<build>/` until it is done. If Apple refuses, the reason is in `app-log.json` or `dmg-log.json` there.

The finished files are in `target/notary-<build>/assets/`:

- `Foldarion-<version>-universal.dmg` — for Apple Silicon and Intel;
- `Foldarion-<version>-universal.dmg.sha256`.

Commit `build-number` together with the version. Before publishing, check the installation on another Mac.
