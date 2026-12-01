# Building, packaging and releases

The same pipeline as Rama: a version tag builds every platform on GitHub
Actions, packages each one with `packaging/package.sh` and publishes a release.

## Profiles

- `native-dev` (`make run`, `make check`): dependencies at `opt-level = 1`, so
  an unoptimized GPUI app stays usable while rebuilds stay fast.
- `release` (`make release`, CI): `lto = "thin"`, `codegen-units = 1`,
  `strip = true`.

## Per platform

| | Architectures | What CI publishes | Next real step |
| --- | --- | --- | --- |
| Linux | x86_64, aarch64 | `.tar.gz`, `.deb`, `.rpm`, `.AppImage` | Flatpak for a sandbox |
| macOS | Apple Silicon, Intel | `.tar.gz` with `Mongster.app`, `.dmg` | Developer ID signing + notarization |
| Windows | x64, Arm64 | `.zip`, `.msi` | Code signing (SignPath) |

Everything is built by `packaging/package.sh` from the release binary:

- **`.deb` / `.rpm`**: `cargo-deb` and `cargo-generate-rpm`, configured in
  `crates/mongster/Cargo.toml` (`[package.metadata.deb]`,
  `[package.metadata.generate-rpm]`); paths there are relative to the crate.
- **`.AppImage`**: an AppDir handed to `appimagetool`.
- **`.tar.gz` (Linux)**: the binary, icons, desktop entry and
  `install.sh`, which installs for the current user.
- **`.dmg`**: `hdiutil`, with `Mongster.app` beside a link to `/Applications`.
- **`.msi`**: WiX v5 from `packaging/windows/mongster.wxs`, per machine, with
  Start menu and desktop shortcuts. Its `UpgradeCode` must never change.

The app id is `app.mongster` everywhere: the window's `app_id`, the desktop
entry's file name, `Icon=` and `StartupWMClass`, and the macOS bundle
identifier. Linux desktops match them to show the icon and group windows.

Icons live in `crates/mongster/assets/app-icon/`, generated from `mongster.svg` (and `mongster-macos.svg` with Apple's margin):
PNGs for Linux, `app.mongster.icns` for the macOS bundle, `app.mongster.ico`
embedded in the Windows executable by `build.rs` (resource ID 1, which GPUI
loads for the window and taskbar). `mongster-glyph.svg` is the blob alone in
one colour, the logo the app shows on its Welcome and About pages.

Linux builds on Ubuntu 22.04, so the packages run on glibc 2.35 or newer.
Linux build dependencies: `libfontconfig-dev`, `libfreetype-dev`,
`libxkbcommon-dev`, `libxkbcommon-x11-dev`, `libwayland-dev`, `libxcb1-dev`,
`libx11-xcb-dev`, `libvulkan-dev`. At runtime a Vulkan driver is needed.

### Behaviour per platform

- Closing the last window quits the app, on every system.
- Data: `~/.local/share/Mongster`, `~/Library/Application Support/Mongster`,
  `%LOCALAPPDATA%\Mongster` (`MONGSTER_DATA_DIR` overrides it).
- Settings → Import reads legacy connection settings from `~/.3T/robo-3t/<version>/robo3t.json`
  (`%USERPROFILE%\.3T\…` on Windows) and Compass's `Connections` folder
  (`~/.config/MongoDB Compass`, `~/Library/Application Support/MongoDB
  Compass`, `%APPDATA%\MongoDB Compass`).

### macOS

The bundle gets an ad-hoc signature (`codesign --sign -`), enough to run on
Apple Silicon, but Gatekeeper blocks it when downloaded from a browser
(right-click → Open, or `xattr -dr com.apple.quarantine Mongster.app`). The full
path is `codesign --options runtime` with a Developer ID certificate →
`notarytool submit --wait` → `stapler staple`; it needs secrets in CI.

### Windows

Signing goes through **SignPath Foundation**, as in Rama. `release.yml` signs
`mongster.exe` before packaging and the `.msi` after; the steps switch on when
the repository variable `SIGNPATH_ORGANIZATION_ID` exists. Secrets and
variables: `SIGNPATH_API_TOKEN`, `SIGNPATH_ORGANIZATION_ID`,
`SIGNPATH_PROJECT_SLUG`, `SIGNPATH_SIGNING_POLICY_SLUG`,
`SIGNPATH_MSI_ARTIFACT_CONFIGURATION_SLUG`. Without them the build is unsigned
and SmartScreen warns on first run.

## Releasing

`.github/workflows/release.yml` runs **only** when a version tag is pushed (or
by hand from the Actions tab):

```bash
# 1. bump `version` in Cargo.toml ([workspace.package]), move the
#    [Unreleased] entries of CHANGELOG.md under `## [0.2.0] - YYYY-MM-DD`,
#    and commit (on main, once everything is merged)
# 2. tag that version
git tag v0.2.0 && git push origin v0.2.0
```

The workflow checks that the tag matches `Cargo.toml` and that `CHANGELOG.md`
has a section for it (the release notes), creates a draft release, builds the
six targets, packages them, uploads everything and only then publishes.

### Third-party licences

Every package carries `LICENSE`, `NOTICE` and `THIRD_PARTY_LICENSES.txt`.
The `prepare` job generates the last one with `cargo about`, and
`package.sh` refuses to package without it. To package locally:

```bash
cargo install --locked cargo-about@0.9.2 --features cli
make licenses
cargo build --release --locked -p mongster --target x86_64-unknown-linux-gnu
VERSION=0.1.0 TARGET=x86_64-unknown-linux-gnu bash packaging/package.sh
```

If a new dependency brings a licence that isn't in
`packaging/licenses/about.toml`, `cargo about` fails: review it first.

### CI

The same tag runs `.github/workflows/ci.yml`: `cargo fmt --check`,
`clippy --all-targets -D warnings` and `cargo test` on Linux, macOS and
Windows. It doesn't block the release; if it goes red, delete the draft and
the tag, fix, and tag again.

## Updates

`src/update/` and `src/updater.rs`, as in Rama:

- **When:** a few seconds after the window opens, in the background. If it
  fails (offline, no releases) it says nothing; **Check for updates** in
  Settings → About does report it.
- **Where:** a notice at the bottom right of each window (**Update** while a
  new version is available, **Restart** once it is installed) and the same
  row in Settings → About.
- **From:** `https://github.com/yosoyjaff/mongster/releases/latest/download/latest.json`
  (`repository` in `Cargo.toml`), which the release workflow builds with
  `packaging/manifest.sh`. An anonymous download: no token in the binary and
  no API rate limit. **The repository must be public**: while private, GitHub
  answers 404 (the startup check says nothing; the manual one says "no public
  release found").
- **How it installs** (`src/update/install.rs`): downloads its platform's
  archive (`.tar.gz` or `.zip`), checks size and SHA-256 against the manifest
  **before touching anything**, unpacks it next to the installation and swaps
  it in with a rename: the binary on Linux (`~/.local/bin/mongster`, from
  `install.sh`) and Windows (the portable `mongster.exe`), the whole
  `Mongster.app` on macOS. The old copy is set aside as `*.old` and removed
  on the next start. **Restart** launches the new one and quits.
- **What it does not replace:** a development build (`make run`), and a copy
  in a folder Mongster cannot write: the `.deb`/`.rpm` in `/usr/bin`, the
  `.msi` in Program Files, an AppImage's read-only mount. Those are offered
  **View release**; their package manager or installer updates them.

What it does **not** cover: the SHA-256 proves the bytes are the release's,
not who published it (that is what the manifest's `signature` field and a
key are for).
