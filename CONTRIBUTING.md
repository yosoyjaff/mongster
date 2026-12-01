# Contributing to Mongster

Thanks for taking the time to contribute! This guide covers how to report
problems, propose changes, and get a pull request merged.

By participating you agree to follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## Ways to contribute

- **Report a bug** — [open a bug report](https://github.com/yosoyjaff/mongster/issues/new?template=bug_report.yml)
  with the steps to reproduce it, what you expected, your OS, the Mongster
  version (*Settings → About*) and the MongoDB server version.
- **Suggest a feature** — [open a feature request](https://github.com/yosoyjaff/mongster/issues/new?template=feature_request.yml)
  describing the problem it solves, not only the solution.
- **Improve the docs**, the copy in the app, or the design.
- **Write code** — pick an open issue, or open one first for anything larger
  than a small fix so we can agree on the approach before you spend time on it.

Security problems are the exception: report them privately as described in
[SECURITY.md](SECURITY.md).

## Development setup

1. Install a stable [Rust toolchain](https://rustup.rs). On Linux, also install
   the system libraries listed in the [README](README.md#building-from-source).
2. Clone and run:

   ```bash
   git clone https://github.com/yosoyjaff/mongster.git
   cd mongster
   make run
   ```

   The first build compiles GPUI and takes a few minutes. `JOBS` (default 4)
   caps parallel rustc jobs, since each GPUI crate can take more than 1 GB of
   RAM: `make run JOBS=2` on a machine with little memory.
3. A local MongoDB to try it against:

   ```bash
   docker run -d --name mongster-mongo -p 27017:27017 \
     -e MONGO_INITDB_ROOT_USERNAME=admin -e MONGO_INITDB_ROOT_PASSWORD=secret mongo:7
   MONGSTER_CONNECT_URI='mongodb://admin:secret@localhost:27017/?authSource=admin' make run
   ```

   Debug builds keep their data in a separate `Mongster Development` folder,
   so they never touch an installed Mongster's connections.

## Before you open a pull request

Run the same checks a reviewer will:

```bash
make fmt
make clippy   # warnings are errors; --all-targets also compiles the tests
make test
```

- For anything visual, run the app and try the change. Screenshots or a short
  recording in the PR description help reviewers a lot.
- Add or update tests for behaviour you change. Logic that doesn't need a
  window (the shell-syntax parser, connection strings, importers, the vault)
  should be unit-tested.
- Add user-facing changes to `CHANGELOG.md` under `[Unreleased]`
  ([Keep a Changelog](https://keepachangelog.com)).

## Project structure

Mongster is a single crate, `crates/mongster`, with one binary.

| Path | What lives there |
| --- | --- |
| `src/main.rs` | Arguments, the data folder, the window. |
| `src/app/shell.rs` | The window: connections rail, tabs, split panes. |
| `src/app/collection_view.rs` | The query line, Tree/Table/JSON views and the pager. |
| `src/app/bson_view.rs` | The shell-syntax parser and BSON rendering. |
| `src/app/mongo.rs` | The official MongoDB driver behind one Tokio runtime. |
| `src/app/store.rs` | `mongster.db`, a SQLite key/value table for settings. |
| `src/app/secrets.rs`, `src/app/vault.rs` | Passwords: the OS keyring, or the master-password vault. |
| `src/app/import.rs` | Settings → Import legacy and Compass connections. |
| `src/app/profiles.rs` | The connection model and the `mongodb://` parser. |
| `src/input.rs`, `src/input/` | The text field and the code editor. |
| `src/theme.rs`, `src/settings/` | Theme tokens, palettes, appearance. |
| `src/popover.rs`, `src/modal.rs`, `src/chrome.rs` | Menus, dialogs, window chrome. |
| `src/update/`, `src/updater.rs` | Updates: the release manifest, the check and the install; the notice and the row in Settings → About. |
| `src/assets.rs` | The icon registry. |
| `vendor/gpui-pre*` | Patched GPUI, through `[patch.crates-io]`. |
| `packaging/` | Installers for every platform. |

More background is in [`docs/mongster/plan.md`](docs/mongster/plan.md) and
[`docs/PACKAGING.md`](docs/PACKAGING.md).

## Conventions

- **Everything is named Mongster:** element ids `mongster-…`, setting keys
  `mongster.*`, key contexts `Mongster…`.
- **Passwords never go into `mongster.db` in clear text.** They go through
  `secrets::save` (keyring or vault); keep decrypted buffers in `Zeroizing`.
  Importers only read the other tool's files.
- **Use theme tokens, not colour literals.**
- **Icons must be registered in `src/assets.rs`;** GPUI loads them by that
  name. Remove the entry and the file together.
- **`assets/native-editor.js` and `native-format.js` are prebuilt bundles:**
  change the Rust side, not the minified JS.
- **Changes to vendored GPUI** carry a `Mongster:` comment and are listed in
  [`NOTICE`](NOTICE), as Apache-2.0 requires.
- Keep blocking work (the driver, disk) off the main thread.
- Comments describe what the code does in the app's own terms.

## Commits and pull requests

- Keep each pull request focused on one change; split unrelated work.
- Write a short summary line that says what changed for the user
  (`Query line: Enter starts a new line, Ctrl/Cmd+Enter runs`), and explain
  the *why* in the body when it isn't obvious.
- Link the issue the PR addresses (`Fixes #123`).
- Make sure the checks above pass and the PR template is filled in.

## Releases

Maintainers publish a release by bumping `version` under
`[workspace.package]` in `Cargo.toml`, moving the `[Unreleased]` entries of
`CHANGELOG.md` under a `## [x.y.z] - YYYY-MM-DD` heading, and pushing a
matching tag from `main`:

```bash
git tag v0.17.0 && git push origin v0.17.0
```

The release workflow builds and packages every platform. See
[`docs/PACKAGING.md`](docs/PACKAGING.md) for details.

## License

By contributing, you agree that your contributions will be licensed under the
project's [MIT License](LICENSE).
