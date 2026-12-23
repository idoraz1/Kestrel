# Contributing to Kestrel

Thank you for helping! Bug reports, ideas, translations and code are all welcome.

## Bugs and ideas

Use the [bug report](https://github.com/idoraz1/Kestrel/issues/new?template=bug_report.yml) and [feature request](https://github.com/idoraz1/Kestrel/issues/new?template=feature_request.yml) forms. **Settings → Help → Report a bug** fills in your versions.

Issues are public. Never post phone numbers, names, messages, QR codes, your agent token, or files from `%APPDATA%\Kestrel`. Security problems go to [a private report](SECURITY.md).

Kestrel won't get features for bulk or cold messaging, for hiding from WhatsApp's checks, or for reading other people's private data.

## Code

1. For anything bigger than a small fix, open an issue first, so nobody works for nothing.
2. Install [Rust](https://rustup.rs) (stable), the Visual Studio C++ Build Tools and [CMake](https://cmake.org/download/). If CMake isn't on your `PATH`, set the `CMAKE` environment variable to `cmake.exe` (the Build Tools bring one along).
3. `cargo run -- --data-dir C:\some\empty\folder` starts a development copy with its own data. Set `KESTREL_OFFLINE=1` to keep it off WhatsApp.
4. `cargo test` must pass. GitHub runs it for every pull request.

Things to know:

- **Your own account is at risk while you develop.** Test on a number you can afford to lose, or offline.
- Every text people see goes through `tr("…")` and needs a Hebrew line in `src/ui/i18n.rs`. Write Hebrew that doesn't assume a gender. Check both directions.
- Colours come from the palette functions at the top of `src/ui.rs`. Keep it simple, and add no accent colours.
- An agent tool (`src/tools.rs`) must go through the agent mode and the send limit, and appear in the activity log.
- Tests and screenshots use made-up people and numbers.
- The logo is drawn by `tools/make_icon.py`. Change it there and run it; the app, the installer and the README use the files it writes.
- `vendor/epaint` is egui's epaint 0.38.1 with one change, marked `KESTREL`. When egui is updated, copy the new version there and make that change again.

By sending a change you agree that it's published under the [GNU GPL v3](LICENSE), like the rest of Kestrel.

## Making a release

1. Set the version in `Cargo.toml`, run `cargo check` (it updates `Cargo.lock`), and move the lines under `[Unreleased]` in `CHANGELOG.md` to a new `## [x.y.z] - date` part.
2. Commit, then `git tag vx.y.z` and push the commit and the tag.
3. GitHub tests and builds it, tries the installer, and publishes the release. Installed copies offer the update within about six hours.
