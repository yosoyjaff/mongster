# Mongster — plan

Mongster is a native MongoDB GUI in Rust on GPUI: Compass's features and
workflows, a classic shell-style query line and table views, painted with
its own theme (colors, typography, panels, borders, spacing, iconography).

## Decisions

| Topic | Decision |
| --- | --- |
| Name and icon | **Mongster** (Mongo + monster). The icon is the one-eyed blob in white metal on a black plate (`assets/app-icon/mongster.svg`). |
| Query section and table views | **Classic**, not Compass. The query area over the results is the shell line, and the results are Tree/Table/JSON views. |
| Everything else | Compass's information architecture (connections rail, workspace tabs, Documents/Aggregations/Schema/Indexes/Validation). |
| Connections rail | As in **Robo 3T**: it lists only the connections opened in this session (connecting, connected or failed). Saved connections are on the welcome page; the rail's **+** and its empty state lead there. Disconnect takes one off the rail; Remove Connection deletes the saved one. |
| Server versions | MongoDB 4.0 and newer. The driver (`vendor/mongodb`, 3.10) is patched: its minimum is lowered from 4.4 (wire 9) to 4.0 (wire 7), and SCRAM gets back the extra no-op round trip servers before 4.4 need. Tested against 4.0.28 and 7.0.32 (`MONGSTER_TEST_URI`). |
| Look and feel | The app's own theme tokens (`theme.rs`, `settings/`), panels, borders, spacing and type. Compass's colors are not copied. |
| Table grid | The grid (`app/collection_view.rs`) virtualizes rows and uses the active theme. |
| Query and views setting | Settings → Collections chooses the query input (Classic's shell line or Compass's filter), the results views (Classic's Tree/Table/JSON or Compass's List/JSON/Table) and the collection pages (Classic: Aggregations, Schema and Validation from the collection's right-click menu; Compass: tabs over it). All default to Classic. |
| Collection tabs | A double click (or Enter) on a collection in the rail opens a new tab, numbered after the ones open (`products (2)`). The shell line decides where it runs, as in Robo 3T: a query naming another collection moves its tab to that collection; one naming another database (`getSiblingDB`) runs as a script. |
| Pager | Always the classic one: skip and limit between two arrows, 50 documents to start. |
| Driver | The official `mongodb` Rust driver (async only), behind one Tokio runtime, called from GPUI's background executor. |
| Storage | Mongster's own SQLite file (`mongster.db`, one key/value table) in its data folder: `~/.local/share/Mongster`, `~/Library/Application Support/Mongster` or `%LOCALAPPDATA%\Mongster` (`Mongster Development` in debug builds; `MONGSTER_DATA_DIR` overrides it). Keys saved under the app's old name move to `mongster.*` on start (`store.rs`, `migrate`). Passwords are never in that file: they live in the OS secret store (Keychain, Credential Manager, Secret Service) under the service `app.mongster`, account = the connection's id (`app/secrets.rs`). A connection can choose not to save it and be asked each time, which is also what happens on a system without a secret store. The first start moves old plaintext passwords there and wipes them from `mongster.db` (`secure_delete`, WAL checkpoint, `VACUUM`). |
| Master password | Optional (Settings → Security). With one set, saved passwords leave the secret store for `mongster.db`, each sealed with ChaCha20-Poly1305 under a key Argon2id derives from it (19 MiB, 2 passes, random salt); a sealed check text tells a wrong one. It is never stored; the key lives in memory while unlocked. Mongster asks for it at start, before a connection needs a saved password, and after an idle time (15 minutes by default, or never); open connections stay open when it locks. Forgotten, it can be removed with the passwords it sealed (`app/vault.rs`, `vault_view.rs`). |
| Import | Settings → Import reads legacy `robo3t.json` settings (decrypting its SimpleCrypt passwords with the `robo3t.key` beside it) and Compass's `Connections` files or an export (`app/import.rs`). Files are only read; passwords go to the secret store or the vault. Compass's own saved passwords are sealed with its keychain key and are not read: Mongster asks on the first connect. SSH connections are left out. |
| Flows | Removed (kept in git history on `feat/flows-ui`). AI-generated micro-apps take their place: JSON UI from Mongster's own components plus JS in QuickJS, made by a local AI agent. |
| Updates | As in Rama: the release workflow publishes `latest.json` (`packaging/manifest.sh`); the app fetches it from `<repository>/releases/latest/download/` a few seconds after launch, and **Update** downloads the platform's `.tar.gz`/`.zip`, checks size and SHA-256 and swaps the binary (or `Mongster.app`) in place (`src/update/`, `src/updater.rs`). A dev build or a copy in a folder it cannot write (`.deb`, `.rpm`, `.msi`, AppImage) gets **View release**. Needs the repository public. |
| Scripts | The Classic shell line runs a script when it is more than one `db…` query (`script::is_single_query`): QuickJS on a background thread, a JS shim (`db`, collections, lazy cursors, `print`, shell types) reaching the driver through one host function with Extended JSON both ways (`app/script.rs`). Output panel for prints; the last value's documents go to the views (first 50 of a cursor). Only Run/Ctrl+Enter/a picked query run a script (`run_query`); `load` never does, so paging or sorting never repeats writes. Writes run without confirmation. Per-statement results and pagination for script results are pending. |

## What exists today

```
crates/mongster/src/
├── main.rs              boots the window and the data folder
├── chrome.rs            titlebar drag area, caption buttons, resize edges
├── theme.rs, settings/  theme tokens, palettes and appearance
├── input.rs, input/     the text field and the code editor
├── popover.rs, modal.rs menus and dialogs
└── app/
    ├── shell.rs             window, connections rail, workspace tabs
    ├── welcome.rs           the welcome page
    ├── connection_dialog.rs the new/edit connection form
    ├── collection_view.rs   query line, Tree/Table/JSON results, pager
    ├── bson_view.rs         shell syntax parser and BSON rendering
    ├── document_dialog.rs   insert, edit and delete documents
    ├── object_dialog.rs     indexes and stored functions
    ├── pages.rs             Aggregations, Schema and Validation
    ├── secrets.rs, password_dialog.rs         the OS secret store, and asking for a password
    ├── vault.rs, vault_view.rs                the master password: sealing, unlock, Security page
    ├── completion.rs, find.rs, log.rs, settings.rs
    ├── profiles.rs          connection model, mongodb:// parser
    ├── store.rs             mongster.db and the data folder
    ├── state.rs             connections that outlive the window
    └── mongo.rs             the driver behind one Tokio runtime
```

Done: the welcome page, the connection form, the connections rail with
databases, collections, indexes, functions and users; connect, reconnect,
disconnect and remove a connection from its right-click menu; collection tabs
with the classic query line and Tree/Table/JSON views; documents browse, filter,
insert, edit and delete; Aggregations, Schema and Validation pages; import
(JSON, CSV) and export; query history kept between launches; indexes and
functions; TLS with a CA file and a client certificate, X.509 and LDAP
logins; split panes; settings; the log; About; releases for every
platform.

## Next

1. Micro-apps made by AI, in place of Flows.
2. Workflows: saved flows of steps over the data (queries, transforms,
   writes, exports) that run again on demand.
3. Saved aggregation pipelines.

SSH tunnels are left out for now.

## Notes

- `MONGSTER_CONNECT_URI=<uri>` connects to a server at startup.
- `MONGSTER_DATA_DIR=<dir>` keeps the data somewhere else.
- Closing the last window quits the app.
- A local MongoDB for testing: `docker run -d --name mongster-mongo -p 27017:27017
  -e MONGO_INITDB_ROOT_USERNAME=admin -e MONGO_INITDB_ROOT_PASSWORD=secret mongo:7`.
