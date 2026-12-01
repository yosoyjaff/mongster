# Security Policy

## Supported versions

Mongster is in early development. Security fixes are made on the latest
release only; please update to it before reporting.

## Reporting a vulnerability

**Please do not report security vulnerabilities in public issues.**

Report them privately through GitHub:
[**Report a vulnerability**](https://github.com/yosoyjaff/mongster/security/advisories/new).

Include as much as you can:

- what the issue is and what an attacker could do with it;
- the steps or a proof of concept to reproduce it;
- the Mongster version (*Settings → About*), your operating system and the
  MongoDB server version.

Never include real credentials, connection strings with passwords, or data
from a production database.

You'll get an acknowledgement as soon as possible. Once the issue is confirmed
and fixed, a release will be published and you'll be credited in the advisory
unless you prefer otherwise.

## Scope

Areas that are especially security-sensitive:

- **Saved passwords** — Mongster keeps them in the system's secret store
  (Keychain, Credential Manager, Secret Service), or, with a master password,
  sealed in its own file with Argon2id and ChaCha20-Poly1305. A password that
  ends up in `mongster.db` in clear text, in the log, or in memory longer than
  needed is in scope.
- **Connections** — how connection strings are parsed and how TLS options
  (CA file, client certificate, invalid certificates) reach the driver.
- **Import** — Settings → Import reads legacy settings and MongoDB Compass files,
  including encrypted legacy passwords. Problems in how those files are
  read or decrypted are in scope.
- **Updates** — Mongster downloads new versions from this repository's
  GitHub Releases and verifies each archive's size and SHA-256 against the
  release manifest before installing it.
- **Network** — Mongster connects only to the MongoDB servers you configure
  and to GitHub Releases for updates. Any other network traffic is a bug.
