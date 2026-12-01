# CLAUDE.md

Mongster: a native MongoDB GUI in Rust on GPUI. One crate,
`crates/mongster`, one binary, `mongster`. App id `app.mongster`.

## Commands

```sh
make check    # cargo check --workspace --all-targets (profile native-dev)
make clippy   # warnings are errors
make fmt
make run      # build + launch; MONGSTER_CONNECT_URI=<uri> connects at start
make test / make release / make package VERSION=x.y.z
```

`JOBS` (default 4) caps parallel rustc: each GPUI crate can take >1 GB RAM.

**Verification**: run `make check` (and `make clippy` when touching lints).
Do not run `make test`, `make run` or release builds: the user runs those.

## Layout

```
crates/mongster/src/
  main.rs            args, data folder, window boot
  app/               the MongoDB app (`crate::app`)
    shell.rs         window, connections rail, tabs, split panes (largest file)
    collection_view.rs  query line, Tree/Table/JSON, pager
    bson_view.rs     shell-syntax parser and BSON rendering
    mongo.rs         official mongodb driver behind one Tokio runtime
    store.rs         mongster.db (rusqlite key/value table `native_settings`),
                     plus the one-time migration of keys saved under the old name
    import.rs        Settings → Import: legacy (SimpleCrypt) and Compass files
    secrets.rs, vault.rs   OS keyring; optional master password
    profiles.rs      connection model, mongodb:// parser
  input.rs, input/   text field and code editor
  theme.rs, settings/   theme tokens, palettes, appearance
  popover.rs, modal.rs, chrome.rs   menus, dialogs, window chrome
  editor_analysis.rs runs assets/native-editor.js / native-format.js in QuickJS
  update/, updater.rs   auto-update (manifest, check, install) and its UI:
                     notice at the bottom right, row in Settings → About
  assets.rs          icon registry (name → include_bytes!)
vendor/gpui-pre*     patched GPUI via [patch.crates-io]; changes listed in NOTICE
vendor/mongodb       the MongoDB driver 3.10, patched to accept MongoDB 4.0+ (NOTICE)
packaging/, .github/workflows/release.yml   installers; tag vX.Y.Z releases
docs/mongster/plan.md   decisions and current state; keep it updated
```

## Conventions and gotchas

- Everything is named Mongster: element ids `mongster-…`, setting keys
  `mongster.*`, key contexts `Mongster…`. `Store::migrate` and the importer
  recognize legacy settings keys and file names.
- Collection styles are `Style::Classic` (the default: shell query line,
  Tree/Table/JSON, pages from the right-click menu) and `Style::Compass`.
- Env vars: `MONGSTER_DATA_DIR`, `MONGSTER_CONNECT_URI`. Debug builds use the
  `Mongster Development` data folder.
- Importers only read the other tool's files. Imported passwords go through
  `AppShell::save_profile` → `secrets::save` (keyring or vault), never into
  `mongster.db`; keep decrypted buffers in `Zeroizing`.
- Passwords never go into `mongster.db` in clear text: OS keyring, or sealed
  by the master password (Argon2id + ChaCha20-Poly1305).
- Icons: an asset must be registered in `src/assets.rs`; GPUI loads it by
  that name. Remove the entry and the file together.
- `native-editor.js` and `native-format.js` are prebuilt bundles; edit the
  Rust side, not the minified JS. Their globals are `mongster*`.
- Vendored GPUI changes carry a `Mongster:` comment and must be listed in
  `NOTICE` (Apache-2.0 requires it).
- UI defaults follow the Classic style (query line, views, pager); everything
  else follows Compass's information architecture.
- Comments describe what code does in the app's own terms.
- Never `git clean` during refactors: it deletes new untracked files.
- `CHANGELOG.md` follows Keep a Changelog; add user-facing changes under
  `[Unreleased]`.

## Git

Work on a topic branch (`feat/…`, `fix/…`, `deps/…`), never commit to `main`.
Bump the version (`[workspace.package]` in `Cargo.toml`) and tag `vX.Y.Z`
from `main` only after everything is merged; the tag triggers the release.
