# Snowhush (fork of mbezruchko/Snowhush)

- `origin` is this fork, andermiah/Snowhush. `upstream` is mbezruchko/Snowhush. gh can pick the upstream repo on its own, so pass `--repo andermiah/Snowhush` to every gh command.
- My changes stay in this fork. Open no pull request or issue on mbezruchko/Snowhush.
- On Linux, run what CI runs on Ubuntu: `cargo fmt --check --manifest-path <dir>/Cargo.toml` for core, windows and linux; `cargo test --locked --manifest-path core/Cargo.toml`, which also checks that every locale has every key of en.strings; and `cargo build --locked --release --manifest-path linux/Cargo.toml`.
- build.sh and release.sh need macOS (xcrun, codesign), and windows/build.sh is written for macOS. Do not run them here.
- core/ is the simulation that the Windows and Linux apps share. A change there affects both.
- release.sh signs and publishes a release on GitHub. Run it, or push a tag, only when I ask.
