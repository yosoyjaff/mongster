<div align="center">

<img src="crates/mongster/assets/app-icon/256x256.png" alt="Mongster" width="128" height="128">

# Mongster

**A fast, native MongoDB GUI for Windows, macOS and Linux.**

Built in Rust on [GPUI](https://www.gpui.rs), a GPU-accelerated UI framework.

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Latest release](https://img.shields.io/github/v/release/yosoyjaff/mongster?include_prereleases&sort=semver)](https://github.com/yosoyjaff/mongster/releases)
[![Platforms](https://img.shields.io/badge/platforms-Windows%20%7C%20macOS%20%7C%20Linux-lightgrey)](#install)
[![Rust](https://img.shields.io/badge/built%20with-Rust-dea584?logo=rust)](https://www.rust-lang.org)
[![PRs welcome](https://img.shields.io/badge/PRs-welcome-brightgreen.svg)](CONTRIBUTING.md)

[Install](#install) · [Features](#features) · [Building from source](#building-from-source) · [Roadmap](#roadmap) · [Contributing](#contributing) · [Support the project](#support-the-project)

<img src="docs/assets/screenshot.png" alt="Mongster showing a collection's documents in the Tree view, with the connections rail on the left" width="900">

</div>

Mongster pairs Compass's workflows (a connections rail, workspace tabs,
collection pages) with a classic shell-style query line and Tree, Table and
JSON views in one native binary.

## Features

- **Connections**: `mongodb://` and `mongodb+srv://` strings or a form; TLS
  with a CA file and a client certificate; SCRAM, X.509 and LDAP logins.
  The rail lists databases, collections, indexes, stored functions and users.
- **Collections**: a shell-style query line (or Compass's filter
  bar), Tree/Table/JSON results with a skip/limit pager, query history kept
  between launches, right-click "filter by field".
- **Documents**: insert, edit and delete in a code editor with completion and
  syntax colours; import from JSON (array, one document per line, Extended
  JSON) and CSV; export.
- **Pages**: Aggregations, Schema and Validation; create, edit and drop
  indexes and stored functions.
- **Import** (Settings → Import): legacy connection settings and
  saved or exported MongoDB Compass connections. Compass profiles with
  encrypted passwords prompt for them on the first connect.
- **Split panes**, light/dark themes with accent presets, a log, and About.
- **Updates**: a notice when a new version is out; one click downloads it,
  checks its SHA-256 and installs it. Settings → About checks on demand.

## Security

- Saved passwords never go into Mongster's files: they live in the system's
  secret store (Keychain, Credential Manager, GNOME Keyring/KWallet).
- An optional **master password** (Settings → Security) seals them inside
  Mongster's own file instead (Argon2id + ChaCha20-Poly1305), for systems
  without a keychain. It locks after 15 minutes idle by default.
- A connection can choose not to save its password and ask every time.

## Install

Download the package for your system from the GitHub releases:

| System | Packages | Architectures |
| --- | --- | --- |
| Linux | `.deb`, `.rpm`, `.AppImage`, `.tar.gz` | x86_64, aarch64 |
| macOS | `.dmg`, `.tar.gz` | Apple Silicon, Intel |
| Windows | `.msi`, `.zip` | x64, Arm64 |

macOS builds are ad-hoc signed: the first time, right-click → Open, or run
`xattr -dr com.apple.quarantine /Applications/Mongster.app`.
Linux packages need glibc 2.35+ and a Vulkan driver.

## Configuration

| Variable | Effect |
| --- | --- |
| `MONGSTER_DATA_DIR` | Keeps the data somewhere else. |
| `MONGSTER_CONNECT_URI` | Connects to that server at startup. |

Data lives in `mongster.db` inside
`~/.local/share/Mongster`, `~/Library/Application Support/Mongster` or
`%LOCALAPPDATA%\Mongster` (`Mongster Development` for debug builds).

## Building from source

Needs stable Rust (`rust-toolchain.toml`). On Linux, install the X11/Wayland,
xkbcommon, fontconfig, freetype and Vulkan headers (on Debian/Ubuntu:
`libfontconfig-dev libfreetype-dev libxkbcommon-dev libxkbcommon-x11-dev
libwayland-dev libxcb1-dev libx11-xcb-dev libvulkan-dev`).

```sh
make run        # build and launch (JOBS=4 parallel rustc by default)
make check      # type-check the workspace
make test       # unit tests
make clippy     # lints, warnings as errors
make release    # optimized binary in target/release/mongster
make package VERSION=0.1.0   # this machine's installers into dist/
make install-dev             # Linux: desktop entry + icon for the dev build
```

A local MongoDB to try it against:

```sh
docker run -d --name mongster-mongo -p 27017:27017 \
  -e MONGO_INITDB_ROOT_USERNAME=admin -e MONGO_INITDB_ROOT_PASSWORD=secret mongo:7
MONGSTER_CONNECT_URI='mongodb://admin:secret@localhost:27017/?authSource=admin' make run
```

## Releases

Pushing a `vX.Y.Z` tag builds, packages and publishes every platform from
GitHub Actions. See [docs/PACKAGING.md](docs/PACKAGING.md).

## Repository layout

```
crates/mongster/       the app (single crate, binary `mongster`)
  src/app/             MongoDB UI: shell, rail, collection views, import, store
  src/input*, theme.rs, popover.rs, modal.rs, chrome.rs   shared UI kit
  assets/              icons, editor bundles, app icons
vendor/gpui-pre*       patched GPUI ([patch.crates-io] in Cargo.toml)
packaging/             installers per platform, license bundling
docs/                  plan and decisions, packaging
```

[docs/mongster/plan.md](docs/mongster/plan.md) records the design decisions
and what exists; [CHANGELOG.md](CHANGELOG.md) what changed.

## Roadmap

1. **Signed releases:** macOS builds signed with a Developer ID and notarized,
   so the first launch no longer needs a workaround. Apple's developer program
   costs US$99 a year, so this will happen **once
   [sponsorships](https://github.com/sponsors/yosoyjaff) cover it**.
2. **AI-made micro-apps:** small tools over your data, built by a local AI
   agent and run inside Mongster.
3. **Workflows:** chain steps over your data (queries, transforms, writes
   and exports) into a flow you can save and run again.
4. **Saved aggregation pipelines**, kept per collection and reusable.
5. **SSH tunnels**, for servers reachable only through a bastion host.

Have an idea? [Open a feature request](https://github.com/yosoyjaff/mongster/issues/new?template=feature_request.yml).

## Contributing

Contributions of every size are welcome — bug reports, ideas, documentation,
design feedback and code.

- **Found a bug or have an idea?** [Open an issue](https://github.com/yosoyjaff/mongster/issues/new/choose).
- **Want to write code?** Read [CONTRIBUTING.md](CONTRIBUTING.md) for the
  setup, the project's structure and conventions, and the checks a pull
  request must pass.
- **Looking for a place to start?** Issues labelled
  [`good first issue`](https://github.com/yosoyjaff/mongster/labels/good%20first%20issue)
  are a good entry point.

Everyone taking part is expected to follow the [Code of Conduct](CODE_OF_CONDUCT.md).
To report a security issue, see [SECURITY.md](SECURITY.md) — please don't open a
public issue for it.

## Support the project

Mongster is free and open source, built in spare time. If it's useful to you,
you can help it keep going:

- ⭐ **Star the repository** — it helps others find it.
- 💖 **[Sponsor on GitHub](https://github.com/sponsors/yosoyjaff)** — recurring
  or one-time support goes straight into development time.
- 🗣️ **Tell people about it**, and share feedback on what would make it better.

## Acknowledgements

- [GPUI](https://www.gpui.rs) by the [Zed](https://zed.dev) team.
- The official [MongoDB Rust driver](https://github.com/mongodb/mongo-rust-driver).
- Icons from [Hugeicons](https://hugeicons.com) (MIT).

## Code signing policy

Windows releases are signed through [SignPath Foundation](https://signpath.org)'s
free code signing for open-source projects, once the project is accepted;
until then they are unsigned. Signed builds come only from this repository's
[release workflow](.github/workflows/release.yml), from a version tag, under
the policy below.

- **Committers and reviewers:** [members of this repository](https://github.com/yosoyjaff/mongster/graphs/contributors)
- **Approvers:** [@yosoyjaff](https://github.com/yosoyjaff)

**Privacy:** Mongster sends no telemetry. It connects to the network only to
reach the MongoDB servers you configure and to check GitHub Releases for
updates.

## License

Mongster is released under the [MIT License](LICENSE). Third-party notices are
in [NOTICE](NOTICE). Mongster is not affiliated with MongoDB, Inc. or the
makers of MongoDB Compass.
