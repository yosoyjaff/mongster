# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.3] - 2026-12-02

### Changed

- Settings → About shows the project's repository, which opens in the
  browser on click, instead of the data folder.

### Fixed

- A database's collections are listed by name, as in Robo 3T, whatever
  their case (sorted by Mongster, not the server); they came in the order
  the server returned them.
- Typing in the rail goes to the closest collection when none starts with
  all the letters typed: `usr` reaches `user` instead of staying put.
- A double click on a collection that is open already opens it in a new
  tab, as Robo 3T does; it used to bring the open tab forward. Enter on a
  collection in the rail does the same.
- A query typed for another collection (`db.getCollection('other')…`,
  `db.other…`) runs on that collection, and its tab takes the new name, as
  in Robo 3T; it kept querying the collection the tab was opened on.
- A query on another database (`db.getSiblingDB('other').users.find()`)
  runs as a script, on that database; it ran on the tab's collection.

## [0.1.2] - 2026-12-01

### Added

- Password fields (the connection dialog, the password asked on connect and
  the master password) have an eye button that shows or hides what is typed.
  Copy and cut stay off in them either way.
- Edit Connection fills in the connection's saved password, as Robo 3T
  does, so the eye button can show it. It is read from the system's keychain
  (or the master password's vault, when unlocked); with the vault locked the
  field stays empty and the saved password is kept.
- The connections rail can be made wider or narrower by dragging its right
  edge, between 180 and 480 px; the width is kept between launches.
- A tab's tooltip shows its full name, and for a collection where it lives:
  `shop.orders — Local development`. A collection's row in the rail shows
  its full name too, which a long one cuts.
- Typing in the rail's tree jumps to a collection, as in Robo 3T: a letter
  goes to the next collection on screen starting with it (the same letter
  again goes to the one after), letters typed quickly narrow it down, the
  arrows move between collections, Enter opens the one marked and Escape
  lets it go.

### Changed

- The rail's tree is more compact: each level is indented 8 px instead of
  16, with a narrower caret column, so collections sit about 30 px closer to
  the left edge.
- A click on a collection in the rail selects it and a double click opens
  it, as in Robo 3T. Open in New Tab, in its right-click menu, opens another
  tab of it.
- A connection that is not open shows one control at the end of its row,
  the CONNECT badge, instead of the badge and a … button: the badge's arrow
  opens the connection's whole menu, now with Connect in New Window.

### Fixed

- Mongster connects to MongoDB 4.0 and 4.2 servers again. The driver refused
  anything older than 4.4 ("reports wire version 7, but this version of the
  MongoDB Rust driver requires at least 9"), and its password login skipped
  the extra step those servers need. Operations a server is too old for,
  such as an update with a pipeline on 4.0, report the server's own error.

## [0.1.1] - 2026-12-01

### Fixed

- Saved connections can be edited and removed from the welcome page: a
  right-click on a card, or its … button, opens the connection's menu
  (Connect, Edit Connection…, Remove Connection…), the same one as in the
  rail. With the rail listing only open connections, the welcome page was
  the only place a closed one showed, and it could only be opened.

## [0.1.0] - 2026-11-30

### Removed

- Unused chat editor commands, file mentions and their bundled icon mappings.

### Added

- Settings → Collections → Default view: the view a collection opens on,
  Tree, Table or JSON, or Custom, which opens on the one picked last. F2, F3
  and F4 switch the results to Tree, Table and JSON.
- Settings → Collections → Display dates in: UTC, or this computer's time
  zone (`ISODate("2024-01-01T07:30:00.000-03:00")`), in the Tree, Table and
  shell JSON views.
- Scripts in the Classic shell line support variables,
  `if`, loops, `print`/`printjson`, other collections (`db.orders`,
  `db.getCollection('…')`) and databases (`db.getSiblingDB`), and writes
  (`insertOne/Many`, `updateOne/Many`, `replaceOne`, `deleteOne/Many`,
  `runCommand`). What the script prints shows in an Output panel over the
  results; its last value, when it is a cursor, documents or a document,
  shows in the Tree, Table and JSON views (a cursor's first 50). A script
  runs on Run or Ctrl+Enter only, never again on paging or sorting; Stop
  ends one that runs too long. A one-line query keeps running as before.
  A script cannot take the app down: runaway recursion, nesting, strings
  or memory stop with an error; Stop frees the window at once; output is
  cut at 1 MB and the views take a script's first 1000 documents; numbers
  are stored as int32 when possible and as double otherwise. Counts come
  back as plain numbers. A script that leaves no documents shows only its
  output.
- Updates: a few seconds after launch Mongster checks GitHub Releases and,
  when a new version is out, offers it in a notice at the bottom right.
  **Update** downloads it, checks its size and SHA-256 and installs it in
  place; **Restart** opens the new version. Settings → About shows the same
  state and has **Check for updates**. Copies installed with a `.deb`, `.rpm`,
  `.msi` or AppImage are pointed at the release page instead.
- Connections in the rail show Compass's **CONNECT** button on hover, with
  an arrow for **Connect** or **In New Window**, and a `…` button that opens
  the connection's menu (the one a right click opens, with Edit Connection).
- Opening a server shows a "Connecting to …" notice at the bottom left, as
  Compass does, with **Cancel** (stops the attempt and closes its page) and
  a close button that only hides it; the rail row no longer says
  "Connecting…".
- The connection dialog follows Compass's layout: the connection's name as
  its title and a close button; URI (read-only on a saved connection until
  **Edit Connection String** is on); Name and Color side by side, with a
  "no colour" choice; a Favorite checkbox; Advanced Connection Options in
  General, Authentication and TLS/SSL tabs, with the login as
  Username/Password, X.509 or LDAP tiles; notes
  over the footer (TLS off on a remote server, form errors, the Test result);
  and Cancel, Test, Save and **Save & Connect**.
- Favorite connections are pinned to the top of the rail.
- Saved queries, as in Compass: the clock in the query bar opens **Queries
  in <db>.<collection>** with **Recents** and **Favorites**. Picking one puts
  it back and runs it; the star keeps a recent query in Favorites under a
  name; either can be removed. The Classic style gets the clock too, before
  Reset, and keeps its shell lines; Compass's keeps its filter, Project and
  Sort. Both lists are per collection and survive restarts.
  Each query in Recents and Favorites has **Run** and **Edit** on hover:
  Edit puts it in the query box without running it.
- Clicking into the query box lists your favorite queries under it, with
  how long ago each was saved and a preview of the one under the pointer;
  picking one runs it. In both styles, while the box still holds the query
  it starts with. Settings → Collections → **Favorite queries** turns it off.
- Compass's filter, Project, Sort and Collation start as `{}` with the
  caret inside when you click into them empty.
- Smarter completions: taking a field adds the colon and a value of the
  field's type with the caret inside (`name: ""`, `createdAt: ISODate("")`,
  `_id: ObjectId("")`, `address: {}`); taking an operator adds what it takes
  (`$in: []`, `$or: [{}]`, `$exists: true`, `$regex: ""`), and a comparison
  inside a date field takes `ISODate("")`. A whole name typed is finished by
  Tab too; a colon already there is not doubled.
- Completions in the query box open only once you type; text the app puts
  there (the `{}`, a picked query) no longer opens them over the favorites.
- **My Queries** in the rail, under New connection: every favorite query of
  every collection, with its name, collection, query and age. Clicking one
  opens its collection and runs it, on the connected server that holds its
  database (or the one you pick when several do); each can be copied or
  removed. A favorite saved in one query style runs in the other too.
  Its bar, as in Compass: search, database and collection selects, and Sort
  by Name, Database, Collection or Last modified, ascending or descending.
- The favorites under the query box show each query's name; the preview
  beside them shows the query.
- A server that cannot be opened says so in a notice at the bottom left,
  as Compass does: its name, the error, **Review** (opens Edit Connection)
  and a close button. Its rail row shows a red warning on the server glyph
  instead of the "Could not connect · Retry" line under it.
- A collection can be open in several tabs at once, each with its own
  query and page: a double click on its row in the rail, **Open in New
  Tab** in its right-click menu, or **Duplicate Tab** in its tab's menu. Extra tabs are numbered,
  products (2).
- A tab's right-click menu can close the other tabs, the tabs to its left
  or right, or all of them.
- Settings → Import brings in legacy connection settings (passwords included) and MongoDB Compass (its saved
  connections, or a file exported from it), on Linux, macOS and Windows.
  Their files are only read; passwords go to the system's keychain or the
  master password's vault. Connections over an SSH tunnel are left out.
- Mongster, a native MongoDB GUI: connections rail, workspace tabs, collection
  pages with a shell-style query line and Table/Tree/JSON views, documents,
  indexes, stored functions, users, settings, the log and an About page.
- A connection's right-click menu: Connect/Reconnect, Disconnect, Edit and
  Remove.
- The app keeps its own data in its own folder.
- Releases for Linux (`.tar.gz`, `.deb`, `.rpm`, `.AppImage`), macOS (`.dmg`,
  `.tar.gz`) and Windows (`.msi`, `.zip`), each for x86_64 and Arm, built by
  GitHub Actions from a version tag; an app icon and an app id.

- Aggregations, Schema and Validation pages. Settings → Collections →
  Collection pages chooses how they open: from the collection's right-click
  menu (Classic, the default) or as tabs over it (Compass).
- Import from JSON (an array or one document per line, Extended JSON) and
  CSV, after confirming how many documents go in.
- TLS with a CA file and a client certificate; X.509 and LDAP logins.
- Test in the connection dialog: connects with what the form says, without
  saving it, and reports the databases found or why it failed.
- The query history is kept between launches.

### Changed

- The connections rail lists only the connections opened in this session,
  as Robo 3T does: connecting, connected or failed. The saved ones stay on
  the welcome page, which the rail's + button opens. Disconnect takes a
  connection off the rail, a failed one included.
- Workspace themes no longer carry a colour of their own (Compass's green,
  Moss's, Ember's orange…): they set the surfaces and the text, and the
  accent always comes from Settings → Accent. Default is the theme's text
  colour, white on dark and near black on light.
- Mongster has its own workspace theme, the one a new install starts with:
  neutral black bars and rail, a darker content area and light grey text.
- The button that hides the connections rail shows which way it goes: an
  arrow toward the panel while it is open, away from it once hidden.
- The query line (and Compass's filter) is a small text box: Enter starts
  a new line and the box grows up to 8 lines; Ctrl+Enter (⌘+Enter on
  macOS) runs the query.
- The app is **Mongster**: the binary (`mongster`), the app id
  (`app.mongster`), the installers and the data folder (`Mongster`, with
  `mongster.db`). `MONGSTER_DATA_DIR` and `MONGSTER_CONNECT_URI` set the
  data folder and a server to connect to at startup.
- The collection styles in Settings → Collections are **Classic** and
  **Compass**.
- A new icon: the one-eyed blob in white metal on a black plate; the blob
  alone is the logo on Welcome and in Settings → About.
- No more system tray: closing the last window quits, on every system.
- The connections tree is easier to read: taller rows, larger text and
  icons, the icons in one muted tone, and the open collection marked with
  the accent colour.
- On Linux, a double click on the title bar maximizes the window, or
  restores it, as macOS already did; the space beside the rail's buttons
  moves the window too.

### Security

- Updated bundled SQLite and URL parsing to address
  [RUSTSEC-2026-0459](https://rustsec.org/advisories/RUSTSEC-2026-0459.html)
  and [RUSTSEC-2026-0592](https://rustsec.org/advisories/RUSTSEC-2026-0592.html).

- Passwords are no longer saved in Mongster's files: they go to the system's
  secret store (Keychain on macOS, Credential Manager on Windows, GNOME
  Keyring or KWallet on Linux). The first start moves the saved ones there
  and wipes them from `mongster.db`. Change the passwords that were saved
  before: copies may remain in backups.
- A connection can choose not to save its password; it is then asked for
  when the connection opens, as it is on a system without a secret store.
- The Password field is masked, no longer copied or cut, and no longer
  shown when a connection is edited.
- The password reaches the driver as its credential, never inside a
  connection string.
- An optional master password (Settings → Security). With one set, saved
  passwords are kept in Mongster's file, sealed with it (Argon2id and
  ChaCha20-Poly1305), instead of in the system's keychain, so they can be
  saved on systems without one. Mongster asks for it when it starts and
  after it sits idle (15 minutes by default); it can be changed, removed,
  or, if forgotten, removed with the passwords it sealed.

### Fixed

- A one-line write in the Classic shell line, such as
  `db.getCollection('orders').deleteOne({ _id: ObjectId('…') })`, runs as a
  script instead of failing as an unsupported query.
- Import (Settings → Import) no longer drops or breaks connections:
  options Mongster has no field for (`retryWrites`, `w`, `loadBalanced`,
  `authMechanismProperties`, …) are kept; option names are read in any
  case (`authsource`); legacy IPv6 hosts, hosts saved with their port,
  and ports saved as text import right; a file with a byte order mark
  reads; a Compass connection without a connection string is listed as
  skipped instead of vanishing; names lose line breaks and control
  characters. Picking a device such as /dev/zero is refused instead of
  hanging.
- A database, replica set, read preference or app name holding `?`, `&`
  or `/` can no longer add options to the connection string; a host with
  user info, a path or quotes in it, and a port of 0 or above 65535, are
  refused.
- Completions in the query line open under the word being typed, not at
  the field's left edge.
- Saving a new connection to a server and user already in the rail
  replaced that connection; now it is added beside it.
- A connection string pasted with its quotes (`'mongodb://…'`) kept the
  last quote in the authentication database, and logging in failed.
- Options pasted in a connection string (`tls`, `replicaSet`,
  `readPreference`, `appName`, `directConnection`) are kept instead of
  dropped; Direct connection now reaches the server.
- A connection's authentication mechanism is kept when it is edited.
- A connection that failed connects again when it is clicked.
- Closing a tab before the open one keeps the open one on screen.
- A slow answer to an older connection attempt no longer replaces a newer one.
- Unreachable servers report after 10 seconds instead of 30, and a profile's
  own `appName` is kept.
- A failed connection reads as one sentence (refused, timed out,
  authentication, host name, TLS) instead of the driver's topology dump; the
  full error goes to the log, and the rail offers Retry.
- Collections without a filter count from their metadata instead of scanning
  every document; views still count.
- A connection string with `%` followed by a non-ASCII character no longer
  crashes the app, and `%+5` is not read as an escape.
- Saved connections that no longer parse are kept aside instead of being
  overwritten on the next save; one broken profile no longer hides the rest.

[Unreleased]: https://github.com/yosoyjaff/mongster/compare/v0.1.3...HEAD
[0.1.3]: https://github.com/yosoyjaff/mongster/compare/v0.1.2...v0.1.3
[0.1.2]: https://github.com/yosoyjaff/mongster/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/yosoyjaff/mongster/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/yosoyjaff/mongster/releases/tag/v0.1.0
