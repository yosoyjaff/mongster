//! Connections brought in from other MongoDB tools: Robo 3T and MongoDB
//! Compass. Their files are only read, never written.
//!
//! - Robo 3T keeps its connections in `~/.3T/robo-3t/<version>/robo3t.json`
//!   (`%USERPROFILE%\.3T\…` on Windows). From 1.3 on, passwords are
//!   encrypted with Qt's SimpleCrypt and the 64-bit key in `robo3t.key`
//!   beside the version folders; older files keep them in clear text.
//! - Compass keeps one JSON file per connection in its app data folder's
//!   `Connections`. The password is sealed with Compass's own key in the
//!   system keychain, so it is not read: Mongster asks for it on the first
//!   connect. A file exported from Compass (Connections → Export) carries
//!   the password in its connection string when it was not encrypted.
//!
//! An imported password goes to the secret store with its profile, never
//! into `mongster.db`.
use super::profiles::{self, Auth, ConnectionProfile, General, Tls};
use serde_json::Value;
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Source {
    Robo3t,
    Compass,
}

impl Source {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Source::Robo3t => "Legacy connections",
            Source::Compass => "MongoDB Compass",
        }
    }
}

/// Number of connections detected on this computer.
#[derive(Clone, Debug)]
pub(crate) struct Found {
    pub count: usize,
}

/// What a file held.
#[derive(Default)]
pub(crate) struct Imported {
    pub profiles: Vec<ConnectionProfile>,
    /// Connections left out, each with why.
    pub skipped: Vec<String>,
}

/// The tool's connections on this computer, if it has any.
pub(crate) fn find(source: Source) -> Option<Found> {
    match source {
        Source::Robo3t => {
            let path = robo3t_config()?;
            let count = read_json(&path)
                .ok()
                .and_then(|v| v.get("connections")?.as_array().map(Vec::len))
                .unwrap_or(0);
            Some(Found { count })
        }
        Source::Compass => {
            let dir = compass_dir()?;
            let count = compass_files(&dir).len();
            (count > 0).then_some(Found { count })
        }
    }
}

/// Reads the tool's connections from where it keeps them.
pub(crate) fn import(source: Source) -> Result<Imported, String> {
    match source {
        Source::Robo3t => {
            let path = robo3t_config().ok_or("Legacy connection settings were not found.")?;
            let key = robo3t_key(&path);
            Ok(from_robo3t(&read_json(&path)?, key))
        }
        Source::Compass => {
            let dir = compass_dir().ok_or("MongoDB Compass's connections were not found.")?;
            let mut imported = Imported::default();
            for file in compass_files(&dir) {
                if let Ok(value) = read_json(&file) {
                    from_compass(&value, &mut imported);
                }
            }
            Ok(imported)
        }
    }
}

/// Reads a file the user picked: Robo 3T's `robo3t.json`, a Compass
/// connection file or a Compass export.
pub(crate) fn import_file(path: &Path) -> Result<(Source, Imported), String> {
    let value = read_json(path)?;
    let robo = value
        .get("connections")
        .and_then(Value::as_array)
        .is_some_and(|items| items.iter().any(|c| c.get("serverHost").is_some()));
    if robo {
        return Ok((Source::Robo3t, from_robo3t(&value, robo3t_key(path))));
    }
    let mut imported = Imported::default();
    from_compass(&value, &mut imported);
    if imported.profiles.is_empty() && imported.skipped.is_empty() {
        return Err("The file holds no supported connections.".into());
    }
    Ok((Source::Compass, imported))
}

/// Reads at most `max` bytes of a regular file: never a folder, a device
/// such as /dev/zero, or a pipe, which could be read forever.
fn read_capped(path: &Path, max: u64) -> Result<Zeroizing<Vec<u8>>, String> {
    use std::io::Read as _;
    let cannot = |e: std::io::Error| format!("Cannot read {}: {e}", path.display());
    let metadata = std::fs::metadata(path).map_err(cannot)?;
    if !metadata.is_file() {
        return Err(format!("{} is not a file.", path.display()));
    }
    let mut bytes = Zeroizing::new(Vec::new());
    std::fs::File::open(path)
        .map_err(cannot)?
        .take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(cannot)?;
    if bytes.len() as u64 > max {
        return Err(format!(
            "{} is too large to be a settings file.",
            path.display()
        ));
    }
    Ok(bytes)
}

fn read_json(path: &Path) -> Result<Value, String> {
    // Settings files are small; a huge one is not what was asked for.
    const MAX: u64 = 16 * 1024 * 1024;
    let bytes = read_capped(path, MAX)?;
    // Windows tools may start the file with a byte order mark.
    let text = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    let text =
        std::str::from_utf8(text).map_err(|_| format!("{} is not a text file.", path.display()))?;
    serde_json::from_str(text).map_err(|e| format!("{} is not valid JSON: {e}", path.display()))
}

/// A connection's name as the rail can show it: one line, no control
/// characters, a sensible length.
fn clean_name(name: &str) -> String {
    let one_line: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let words: Vec<&str> = one_line.split_whitespace().collect();
    words.join(" ").chars().take(200).collect()
}

fn home() -> Option<PathBuf> {
    #[cfg(windows)]
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
    #[cfg(not(windows))]
    let home = std::env::var_os("HOME");
    home.filter(|h| !h.is_empty()).map(PathBuf::from)
}

// --- Robo 3T -----------------------------------------------------------

/// The newest version's settings file: Robo 3T's folders, then the older
/// Robomongo ones.
fn robo3t_config() -> Option<PathBuf> {
    let home = home()?;
    let roots = [
        (home.join(".3T").join("robo-3t"), "robo3t.json"),
        (home.join(".3T").join("robomongo"), "robomongo.json"),
        (home.join(".config").join("robomongo"), "robomongo.json"),
    ];
    for (root, file) in roots {
        let Ok(entries) = std::fs::read_dir(&root) else {
            continue;
        };
        let newest = entries
            .flatten()
            .map(|entry| entry.path().join(file))
            .filter(|path| path.is_file())
            .max_by_key(|path| version(path));
        if newest.is_some() {
            return newest;
        }
    }
    None
}

/// `1.4.4/robo3t.json` → `[1, 4, 4]`.
fn version(config: &Path) -> Vec<u32> {
    config
        .parent()
        .and_then(Path::file_name)
        .map(|name| {
            name.to_string_lossy()
                .split('.')
                .map(|part| part.parse().unwrap_or(0))
                .collect()
        })
        .unwrap_or_default()
}

/// The key beside the version folders: `robo3t.key` for
/// `<root>/<version>/robo3t.json`.
fn robo3t_key(config: &Path) -> Option<u64> {
    let root = config.parent()?.parent()?;
    ["robo3t.key", "robomongo.key"].iter().find_map(|name| {
        // A key is a number: anything longer is not one.
        let bytes = read_capped(&root.join(name), 64).ok()?;
        let text = std::str::from_utf8(&bytes).ok()?.trim();
        text.parse::<u64>()
            .ok()
            .or_else(|| text.parse::<i64>().ok().map(|k| k as u64))
    })
}

fn from_robo3t(config: &Value, key: Option<u64>) -> Imported {
    let mut imported = Imported::default();
    let Some(connections) = config.get("connections").and_then(Value::as_array) else {
        return imported;
    };
    for connection in connections {
        let text = |field: &str| {
            connection
                .get(field)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_owned()
        };
        let name = clean_name(&text("connectionName"));
        let shown = match (name.is_empty(), clean_name(&text("serverHost"))) {
            (false, _) => name.clone(),
            (true, host) if !host.is_empty() => host,
            _ => "A connection".to_owned(),
        };
        let ssh = connection.get("ssh");
        if ssh
            .and_then(|s| s.get("enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            imported.skipped.push(format!(
                "{shown}: uses an SSH tunnel, which Mongster does not support yet"
            ));
            continue;
        }
        let replica = connection.get("replicaSet");
        let members: Vec<String> = replica
            .and_then(|r| r.get("members"))
            .and_then(Value::as_array)
            .map(|m| {
                m.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|h| !h.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let is_replica = connection
            .get("isReplicaSet")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let hosts = if is_replica && !members.is_empty() {
            members.join(",")
        } else {
            let host = text("serverHost");
            if host.is_empty() {
                imported.skipped.push(format!("{shown}: has no server"));
                continue;
            }
            // The port may be saved as a number or as text; none is 27017.
            let port = match connection.get("serverPort") {
                None | Some(Value::Null) => Some(27017),
                Some(Value::Number(n)) => n.as_u64().and_then(|p| u16::try_from(p).ok()),
                Some(Value::String(p)) if p.trim().is_empty() => Some(27017),
                Some(Value::String(p)) => p.trim().parse::<u16>().ok(),
                Some(_) => None,
            };
            let Some(port) = port.filter(|port| *port > 0) else {
                imported
                    .skipped
                    .push(format!("{shown}: its port is not a valid number"));
                continue;
            };
            robo3t_host(&host, port)
        };
        // A host holding what a connection string reads as user info, a
        // path, options or a second host would change what it connects to.
        if hosts
            .split(',')
            .any(|host| host.contains(['@', '/', '?', '#', '\\', ' ']))
            || (!is_replica || members.is_empty()) && text("serverHost").contains(',')
        {
            imported
                .skipped
                .push(format!("{shown}: its server address cannot be read"));
            continue;
        }
        let set_name = replica
            .and_then(|r| r.get("setName"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let mut uri = format!("mongodb://{hosts}/{}", encode(&text("defaultDatabase")));
        if is_replica && !set_name.is_empty() {
            uri.push_str("?replicaSet=");
            uri.push_str(&encode(set_name));
        }
        let Ok(parsed) = profiles::parse_uri(&uri) else {
            imported
                .skipped
                .push(format!("{shown}: its server address cannot be read"));
            continue;
        };
        let credential = connection
            .get("credentials")
            .and_then(Value::as_array)
            .and_then(|all| {
                all.iter()
                    .find(|c| c.get("enabled").and_then(Value::as_bool).unwrap_or(true))
            });
        let mut auth = Auth::default();
        if let Some(credential) = credential {
            let field = |name: &str| {
                credential
                    .get(name)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            auth.username = field("userName");
            auth.auth_source = field("databaseName");
            auth.mechanism = mechanism(&field("mechanism"));
            let encrypted = field("userPasswordEncrypted");
            auth.password = if !encrypted.is_empty() {
                key.and_then(|key| decrypt(&encrypted, key))
                    .map(|p| p.to_string())
                    .unwrap_or_default()
            } else {
                field("userPassword")
            };
        }
        let ssl = connection.get("ssl");
        let flag = |name: &str| {
            ssl.and_then(|s| s.get(name))
                .and_then(Value::as_bool)
                .unwrap_or(false)
        };
        let file = |name: &str| {
            ssl.and_then(|s| s.get(name))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let tls = Tls {
            enabled: flag("sslEnabled"),
            allow_invalid_certificates: flag("allowInvalidCertificates"),
            ca_file: file("caFile"),
            cert_key_file: if flag("usePemFile") || !file("pemKeyFile").is_empty() {
                file("pemKeyFile")
            } else {
                String::new()
            },
        };
        imported.profiles.push(ConnectionProfile {
            name,
            uri: parsed.without_credentials(),
            auth,
            tls,
            general: General {
                replica_set: parsed.replica_set.clone(),
                ..General::default()
            },
            ..ConnectionProfile::default()
        });
    }
    imported
}

/// Robo 3T's server and port as a connection string's host: an IPv6
/// address in brackets, and a host typed with its port kept as typed.
fn robo3t_host(host: &str, port: u16) -> String {
    let host = host.trim();
    if host.starts_with('[') {
        if host.contains("]:") {
            host.to_owned()
        } else {
            format!("{host}:{port}")
        }
    } else if host.matches(':').count() > 1 {
        format!("[{host}]:{port}")
    } else if host.contains(':') {
        host.to_owned()
    } else {
        format!("{host}:{port}")
    }
}

/// Robo 3T's mechanism names, kept when Mongster offers them.
fn mechanism(name: &str) -> String {
    let upper = name.trim().to_ascii_uppercase();
    if profiles::MECHANISMS
        .iter()
        .any(|(value, _)| *value == upper)
    {
        upper
    } else {
        String::new()
    }
}

/// Percent-encodes what a connection string's option value cannot hold.
fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Qt's SimpleCrypt, as Robo 3T uses it: base64 of a version byte (3), a
/// flags byte, then a random byte, an optional integrity part and the text,
/// each byte XORed with the key's byte and the previous cipher byte. A
/// compressed text (flag 1) is not read; Robo 3T's passwords are too short
/// for SimpleCrypt to compress them.
fn decrypt(cipher: &str, key: u64) -> Option<Zeroizing<String>> {
    use base64::Engine as _;
    const COMPRESSED: u8 = 0x01;
    const CHECKSUM: u8 = 0x02;
    const HASH: u8 = 0x04;
    let data = Zeroizing::new(
        base64::engine::general_purpose::STANDARD
            .decode(cipher.trim())
            .ok()?,
    );
    if data.len() < 3 || data[0] != 3 {
        return None;
    }
    let flags = data[1];
    if flags & (COMPRESSED | HASH) != 0 {
        return None;
    }
    let parts = key.to_le_bytes();
    let mut plain = Zeroizing::new(Vec::with_capacity(data.len() - 2));
    let mut last = 0u8;
    for (i, &byte) in data[2..].iter().enumerate() {
        plain.push(byte ^ last ^ parts[i % 8]);
        last = byte;
    }
    let mut text = &plain[1..];
    if flags & CHECKSUM != 0 {
        if text.len() < 2 {
            return None;
        }
        let stored = u16::from_be_bytes([text[0], text[1]]);
        text = &text[2..];
        if checksum(text) != stored {
            return None;
        }
    }
    String::from_utf8(text.to_vec()).ok().map(Zeroizing::new)
}

/// Qt's `qChecksum`: CRC-16/X-25.
fn checksum(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xffff;
    for &byte in data {
        crc ^= u16::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0x8408
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

// --- MongoDB Compass ---------------------------------------------------

/// Compass's `Connections` folder, for each of its editions.
fn compass_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    let base = home()?.join("Library/Application Support");
    #[cfg(windows)]
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join("AppData").join("Roaming")))?;
    #[cfg(not(any(target_os = "macos", windows)))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| home().map(|h| h.join(".config")))?;
    [
        "MongoDB Compass",
        "MongoDB Compass Readonly",
        "MongoDB Compass Isolated Edition",
    ]
    .iter()
    .map(|edition| base.join(edition).join("Connections"))
    .find(|dir| !compass_files(dir).is_empty())
}

fn compass_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && path.extension().is_some_and(|x| x == "json"))
        .collect()
}

/// Every connection in a Compass file: one saved connection
/// (`connectionInfo`), or an export's `connections`.
fn from_compass(value: &Value, imported: &mut Imported) {
    if let Some(info) = value.get("connectionInfo") {
        compass_connection(info, imported);
    } else if let Some(items) = value.get("connections").and_then(Value::as_array) {
        for item in items {
            compass_connection(item.get("connectionInfo").unwrap_or(item), imported);
        }
    } else if value.get("connectionOptions").is_some() {
        compass_connection(value, imported);
    }
}

fn compass_connection(info: &Value, imported: &mut Imported) {
    let options = info.get("connectionOptions");
    let name = clean_name(
        info.get("favorite")
            .and_then(|f| f.get("name"))
            .and_then(Value::as_str)
            .unwrap_or_default(),
    );
    let Some(uri) = options
        .and_then(|o| o.get("connectionString"))
        .and_then(Value::as_str)
    else {
        let shown = if name.is_empty() {
            "A connection"
        } else {
            &name
        };
        imported
            .skipped
            .push(format!("{shown}: has no connection string"));
        return;
    };
    let uri = Zeroizing::new(uri.trim().to_owned());
    let Ok(parsed) = profiles::parse_uri(&uri) else {
        let shown = if name.is_empty() {
            "A connection"
        } else {
            &name
        };
        imported
            .skipped
            .push(format!("{shown}: its connection string cannot be read"));
        return;
    };
    let shown = if name.is_empty() {
        parsed.hosts.join(",")
    } else {
        name.clone()
    };
    // A tunnel is set when it names a host; Compass may keep an empty one.
    let tunnel = options
        .and_then(|o| o.get("sshTunnel"))
        .and_then(|t| t.get("host"))
        .and_then(Value::as_str)
        .is_some_and(|host| !host.trim().is_empty());
    if tunnel {
        imported.skipped.push(format!(
            "{shown}: uses an SSH tunnel, which Mongster does not support yet"
        ));
        return;
    }
    imported.profiles.push(ConnectionProfile {
        name,
        uri: parsed.without_credentials(),
        auth: Auth {
            username: parsed.username.clone(),
            password: parsed.password.clone(),
            auth_source: parsed.auth_source.clone(),
            mechanism: mechanism(&parsed.auth_mechanism),
            save_password: true,
        },
        tls: Tls {
            enabled: parsed.tls,
            allow_invalid_certificates: parsed.tls_allow_invalid_certificates,
            ca_file: parsed.tls_ca_file.clone(),
            cert_key_file: parsed.tls_cert_key_file.clone(),
        },
        general: General {
            read_preference: parsed.read_preference.clone(),
            replica_set: parsed.replica_set.clone(),
            direct_connection: parsed.direct_connection,
            app_name: parsed.app_name.clone(),
        },
        ..ConnectionProfile::default()
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SimpleCrypt's encryption with a fixed random byte, to test against.
    fn encrypt(text: &str, key: u64) -> String {
        use base64::Engine as _;
        let mut body = vec![0x5a];
        body.extend_from_slice(&checksum(text.as_bytes()).to_be_bytes());
        body.extend_from_slice(text.as_bytes());
        let parts = key.to_le_bytes();
        let mut last = 0u8;
        for (i, byte) in body.iter_mut().enumerate() {
            *byte ^= parts[i % 8] ^ last;
            last = *byte;
        }
        let mut out = vec![3, 0x02];
        out.extend(body);
        base64::engine::general_purpose::STANDARD.encode(out)
    }

    #[test]
    fn checksum_is_crc16_x25() {
        assert_eq!(checksum(b"123456789"), 0x906e);
    }

    #[test]
    fn robo3t_passwords_decrypt_and_a_wrong_key_fails() {
        let key = 1234567890123456789;
        let cipher = encrypt("s3cret", key);
        assert_eq!(
            decrypt(&cipher, key).as_deref().map(String::as_str),
            Some("s3cret")
        );
        assert!(decrypt(&cipher, key + 1).is_none());
    }

    #[test]
    fn robo3t_connections_become_profiles() {
        let key = 42;
        let config = serde_json::json!({ "connections": [
            { "connectionName": "Local", "serverHost": "localhost", "serverPort": 27018,
              "credentials": [{ "enabled": true, "userName": "admin", "databaseName": "admin",
                                "mechanism": "SCRAM-SHA-256",
                                "userPasswordEncrypted": encrypt("pw", key) }],
              "ssl": { "sslEnabled": true, "caFile": "/ca.pem", "usePemFile": false,
                       "pemKeyFile": "" },
              "ssh": { "enabled": false } },
            { "connectionName": "Tunnel", "serverHost": "db", "serverPort": 27017,
              "ssh": { "enabled": true } },
            { "connectionName": "Set", "isReplicaSet": true, "serverHost": "a",
              "replicaSet": { "setName": "rs0", "members": ["a:1", "b:2"] } }
        ]});
        let imported = from_robo3t(&config, Some(key));
        assert_eq!(imported.profiles.len(), 2);
        assert_eq!(imported.skipped.len(), 1);
        let local = &imported.profiles[0];
        assert_eq!(local.name, "Local");
        assert_eq!(local.address(), "localhost:27018");
        assert_eq!(local.auth.username, "admin");
        assert_eq!(local.auth.password, "pw");
        assert_eq!(local.auth.mechanism, "SCRAM-SHA-256");
        assert!(local.tls.enabled);
        assert_eq!(local.tls.ca_file, "/ca.pem");
        let set = &imported.profiles[1];
        assert_eq!(set.address(), "a:1, b:2");
        assert_eq!(set.general.replica_set, "rs0");
        assert!(set.auth.password.is_empty());
    }

    #[test]
    fn compass_files_and_exports_become_profiles() {
        let saved = serde_json::json!({
            "_id": "x", "version": 1, "connectionSecrets": "sealed",
            "connectionInfo": { "favorite": { "name": "Dev" },
                "connectionOptions": { "connectionString":
                    "mongodb://me@localhost:27017/?authSource=admin&directConnection=true" } }
        });
        let export = serde_json::json!({
            "type": "Compass Connections", "connections": [
                { "favorite": { "name": "Prod" },
                  "connectionOptions": { "connectionString": "mongodb://u:p%40ss@h:1/?tls=true" } },
                { "connectionOptions": { "connectionString": "mongodb://t:2",
                    "sshTunnel": { "host": "jump" } } }
            ]
        });
        let mut imported = Imported::default();
        from_compass(&saved, &mut imported);
        from_compass(&export, &mut imported);
        assert_eq!(imported.profiles.len(), 2);
        assert_eq!(imported.skipped.len(), 1);
        let dev = &imported.profiles[0];
        assert_eq!(dev.name, "Dev");
        assert_eq!(dev.auth.username, "me");
        assert!(dev.auth.password.is_empty());
        assert_eq!(dev.auth.auth_source, "admin");
        assert!(dev.general.direct_connection);
        assert!(!dev.uri.contains("me@"));
        let prod = &imported.profiles[1];
        assert_eq!(prod.auth.password, "p@ss");
        assert!(prod.tls.enabled);
        assert_eq!(
            imported
                .profiles
                .iter()
                .filter(|p| !p.auth.password.is_empty())
                .count(),
            1
        );
    }

    // --- Trying to break it ------------------------------------------------

    use serde_json::json;

    /// Every imported profile must stay usable: its saved string parses,
    /// holds no credentials, and with its credentials folded back in parses
    /// to the same hosts, user, password, database and options.
    fn assert_usable(profile: &ConnectionProfile) {
        let parsed = profiles::parse_uri(&profile.uri)
            .unwrap_or_else(|e| panic!("{:?} does not parse: {e}", profile.uri));
        assert!(parsed.username.is_empty() && parsed.password.is_empty());
        let full = parsed.with_credentials(&profile.auth, &profile.tls, &profile.general);
        let again =
            profiles::parse_uri(&full).unwrap_or_else(|e| panic!("{full:?} does not parse: {e}"));
        assert_eq!(again.hosts, parsed.hosts, "{full}");
        assert_eq!(again.database, parsed.database, "{full}");
        assert_eq!(again.extra, parsed.extra, "{full}");
        if !profile.auth.username.is_empty() {
            assert_eq!(again.username, profile.auth.username, "{full}");
        }
        if !profile.auth.password.is_empty() {
            assert_eq!(again.password, profile.auth.password, "{full}");
        }
        assert_eq!(again.replica_set, profile.general.replica_set, "{full}");
        assert!(!profile.name.contains(|c: char| c.is_control()));
        assert!(profile.name.chars().count() <= 200);
    }

    fn robo(connections: Value, key: Option<u64>) -> Imported {
        let imported = from_robo3t(&json!({ "connections": connections }), key);
        imported.profiles.iter().for_each(assert_usable);
        imported
    }

    fn compass(value: Value) -> Imported {
        let mut imported = Imported::default();
        from_compass(&value, &mut imported);
        imported.profiles.iter().for_each(assert_usable);
        imported
    }

    fn file(dir: &tempfile::TempDir, name: &str, bytes: &[u8]) -> PathBuf {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    /// A small deterministic generator, so a failure repeats.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
            &items[(self.next() % items.len() as u64) as usize]
        }
    }

    #[test]
    fn unreadable_files_are_errors_not_hangs_or_panics() {
        let dir = tempfile::tempdir().unwrap();
        assert!(import_file(&dir.path().join("missing.json")).is_err());
        assert!(import_file(dir.path()).is_err(), "a folder");
        assert!(import_file(&file(&dir, "empty.json", b"")).is_err());
        assert!(import_file(&file(&dir, "binary.json", &[0xff, 0xfe, 0x00, 0x7b])).is_err());
        assert!(import_file(&file(&dir, "text.json", b"hello")).is_err());
        assert!(
            import_file(&file(
                &dir,
                "cut.json",
                br#"{"connections": [{"serverHost""#
            ))
            .is_err()
        );
        assert!(import_file(&file(&dir, "null.json", b"null")).is_err());
        assert!(import_file(&file(&dir, "number.json", b"42")).is_err());
        assert!(import_file(&file(&dir, "array.json", b"[]")).is_err());
        assert!(import_file(&file(&dir, "object.json", b"{}")).is_err());
        assert!(import_file(&file(&dir, "none.json", br#"{"connections": []}"#)).is_err());
        // Nesting deeper than the parser allows is refused, not a stack overflow.
        let deep = "[".repeat(100_000);
        assert!(import_file(&file(&dir, "deep.json", deep.as_bytes())).is_err());
        // Larger than a settings file can be.
        let big = dir.path().join("big.json");
        std::fs::File::create(&big)
            .unwrap()
            .set_len(16 * 1024 * 1024 + 1)
            .unwrap();
        assert!(matches!(import_file(&big), Err(e) if e.contains("too large")));
    }

    #[cfg(unix)]
    #[test]
    fn a_device_is_refused_instead_of_read_forever() {
        assert!(import_file(Path::new("/dev/zero")).is_err());
        assert!(import_file(Path::new("/dev/urandom")).is_err());
        assert!(import_file(Path::new("/dev/null")).is_err());
    }

    #[test]
    fn a_byte_order_mark_is_fine() {
        let dir = tempfile::tempdir().unwrap();
        let mut bytes = b"\xEF\xBB\xBF".to_vec();
        bytes.extend_from_slice(br#"{"connections":[{"connectionName":"A","serverHost":"h"}]}"#);
        let (source, imported) = import_file(&file(&dir, "bom.json", &bytes)).unwrap();
        assert_eq!(source, Source::Robo3t);
        assert_eq!(imported.profiles.len(), 1);
    }

    #[test]
    fn a_robo3t_key_file_that_is_not_a_key_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let version = dir.path().join("1.4.4");
        std::fs::create_dir(&version).unwrap();
        let config = version.join("robo3t.json");
        std::fs::write(&config, "{}").unwrap();
        assert_eq!(robo3t_key(&config), None);
        std::fs::write(dir.path().join("robo3t.key"), "not a number").unwrap();
        assert_eq!(robo3t_key(&config), None);
        std::fs::write(dir.path().join("robo3t.key"), "9".repeat(100_000)).unwrap();
        assert_eq!(robo3t_key(&config), None);
        std::fs::write(dir.path().join("robo3t.key"), " -42\n").unwrap();
        assert_eq!(robo3t_key(&config), Some(-42i64 as u64));
        std::fs::write(dir.path().join("robo3t.key"), "18446744073709551615").unwrap();
        assert_eq!(robo3t_key(&config), Some(u64::MAX));
    }

    #[test]
    fn robo3t_entries_of_every_wrong_shape() {
        // Not a list, or a list of things that are not connections.
        assert!(
            from_robo3t(&json!({ "connections": {} }), None)
                .profiles
                .is_empty()
        );
        assert!(
            from_robo3t(&json!({ "connections": "x" }), None)
                .profiles
                .is_empty()
        );
        assert!(from_robo3t(&json!([]), None).profiles.is_empty());
        let imported = robo(json!([null, 1, "x", [], true, {}]), None);
        assert!(imported.profiles.is_empty());
        assert_eq!(imported.skipped.len(), 6);
        assert!(
            imported
                .skipped
                .iter()
                .all(|s| s == "A connection: has no server")
        );
        // Every field of the wrong type.
        let imported = robo(
            json!([{ "connectionName": 5, "serverHost": "h", "serverPort": "x",
                     "credentials": "x", "ssl": 3, "ssh": "on", "replicaSet": 9,
                     "isReplicaSet": "yes", "defaultDatabase": [] }]),
            None,
        );
        assert_eq!(imported.skipped, ["h: its port is not a valid number"]);
        let imported = robo(
            json!([{ "serverHost": "h", "credentials": {}, "ssl": [], "ssh": null,
                     "replicaSet": { "members": "a:1" }, "isReplicaSet": true }]),
            None,
        );
        assert_eq!(imported.profiles.len(), 1);
        assert_eq!(imported.profiles[0].address(), "h:27017");
    }

    #[test]
    fn robo3t_ports_in_every_form() {
        let port = |value: Value| {
            let imported = robo(json!([{ "serverHost": "h", "serverPort": value }]), None);
            imported.profiles.first().map(|p| p.address())
        };
        assert_eq!(port(json!(27018)).as_deref(), Some("h:27018"));
        assert_eq!(port(json!("27018")).as_deref(), Some("h:27018"));
        assert_eq!(port(json!(" 27018 ")).as_deref(), Some("h:27018"));
        assert_eq!(port(json!("")).as_deref(), Some("h:27017"));
        assert_eq!(port(Value::Null).as_deref(), Some("h:27017"));
        assert_eq!(port(json!(65535)).as_deref(), Some("h:65535"));
        for bad in [
            json!(0),
            json!(65536),
            json!(-1),
            json!(1.5),
            json!("abc"),
            json!(true),
            json!(u64::MAX),
            json!("99999999999999999999"),
        ] {
            assert_eq!(port(bad.clone()), None, "{bad}");
        }
    }

    #[test]
    fn robo3t_hosts_in_every_form() {
        let host = |value: &str| {
            let imported = robo(json!([{ "serverHost": value, "serverPort": 27018 }]), None);
            imported.profiles.first().map(|p| p.address())
        };
        assert_eq!(
            host("db.example.com").as_deref(),
            Some("db.example.com:27018")
        );
        assert_eq!(host("  spaced  ").as_deref(), Some("spaced:27018"));
        assert_eq!(
            host("h:27019").as_deref(),
            Some("h:27019"),
            "its own port kept"
        );
        assert_eq!(host("::1").as_deref(), Some("[::1]:27018"));
        assert_eq!(host("fe80::1:2").as_deref(), Some("[fe80::1:2]:27018"));
        assert_eq!(host("[::1]").as_deref(), Some("[::1]:27018"));
        assert_eq!(host("[::1]:27020").as_deref(), Some("[::1]:27020"));
        assert_eq!(host("bücher.de").as_deref(), Some("bücher.de:27018"));
        // What a connection string would read as user info, a path, options
        // or another host never gets in.
        for bad in [
            "evil@x",
            "u:p@x",
            "a/b",
            "a?tls=false",
            "a#b",
            "a,b",
            "a b",
            "a\\b",
            "h:abc",
            "h:0",
            "h:70000",
            "[::1",
            "[]",
            ":27017",
        ] {
            assert_eq!(host(bad), None, "{bad}");
        }
    }

    #[test]
    fn robo3t_names_are_one_short_line() {
        let imported = robo(
            json!([
                { "connectionName": "a\nb\tc\u{0}d", "serverHost": "h" },
                { "connectionName": "x".repeat(10_000), "serverHost": "h" },
                { "connectionName": "   ", "serverHost": "h" },
                { "connectionName": "名前 🚀", "serverHost": "h" },
            ]),
            None,
        );
        let names: Vec<&str> = imported.profiles.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names[0], "a b c d");
        assert_eq!(names[1].chars().count(), 200);
        assert_eq!(names[2], "");
        assert_eq!(names[3], "名前 🚀");
    }

    #[test]
    fn robo3t_databases_and_set_names_cannot_inject_options() {
        let imported = robo(
            json!([{ "serverHost": "h", "defaultDatabase": "a?tls=true&x=/y#z",
                     "isReplicaSet": true,
                     "replicaSet": { "setName": "rs 0&tls=true", "members": ["a:1", "b:2"] } }]),
            None,
        );
        let profile = &imported.profiles[0];
        let parsed = profiles::parse_uri(&profile.uri).unwrap();
        assert_eq!(parsed.database, "a?tls=true&x=/y#z");
        assert!(!parsed.tls);
        assert_eq!(profile.general.replica_set, "rs 0&tls=true");
        let full = parsed.with_credentials(&profile.auth, &profile.tls, &profile.general);
        assert!(!profiles::parse_uri(&full).unwrap().tls, "{full}");
    }

    #[test]
    fn robo3t_replica_sets_with_odd_members() {
        let imported = robo(
            json!([
                { "connectionName": "Empty", "isReplicaSet": true, "serverHost": "h",
                  "replicaSet": { "members": [] } },
                { "connectionName": "Mixed", "isReplicaSet": true,
                  "replicaSet": { "members": ["a:1", 5, null, "  ", "b:2"] } },
                { "connectionName": "Bad", "isReplicaSet": true,
                  "replicaSet": { "members": ["a:1", "evil@b:2"] } },
                { "connectionName": "None", "isReplicaSet": true, "replicaSet": {} },
            ]),
            None,
        );
        let names: Vec<&str> = imported.profiles.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Empty", "Mixed"]);
        assert_eq!(imported.profiles[1].address(), "a:1, b:2");
        assert_eq!(imported.skipped.len(), 2);
    }

    #[test]
    fn robo3t_credentials_in_every_form() {
        let key = 7;
        let credential = |c: Value| {
            let imported = robo(json!([{ "serverHost": "h", "credentials": c }]), Some(key));
            imported.profiles[0].auth.clone()
        };
        assert_eq!(credential(json!([])).username, "");
        assert_eq!(
            credential(json!([{ "enabled": false, "userName": "off" }])).username,
            ""
        );
        let auth = credential(json!([
            { "enabled": false, "userName": "off" },
            { "userName": "on", "userPassword": "p@ss:/?#[]%é 🚀", "mechanism": "scram-sha-1" }
        ]));
        assert_eq!(auth.username, "on");
        assert_eq!(auth.password, "p@ss:/?#[]%é 🚀");
        assert_eq!(auth.mechanism, "SCRAM-SHA-1");
        assert_eq!(
            credential(json!([{ "userName": "u", "mechanism": "GSSAPI" }])).mechanism,
            ""
        );
        // An encrypted password: right key, wrong key, garbage, no key.
        let right = credential(json!([{ "userName": "u",
            "userPasswordEncrypted": encrypt("s3cr3t ünïcode", key) }]));
        assert_eq!(right.password, "s3cr3t ünïcode");
        let wrong = robo(
            json!([{ "serverHost": "h", "credentials": [{ "userName": "u",
                "userPasswordEncrypted": encrypt("x", !key) }] }]),
            Some(key),
        );
        assert_eq!(wrong.profiles[0].auth.password, "");
        for garbage in ["", "!!!", "AAAA", "====", "\u{0}", "ÿÿÿÿ"] {
            assert_eq!(
                credential(json!([{ "userName": "u", "userPasswordEncrypted": garbage }])).password,
                ""
            );
        }
        let none = robo(
            json!([{ "serverHost": "h", "credentials": [{ "userName": "u",
                "userPasswordEncrypted": encrypt("x", key) }] }]),
            None,
        );
        assert_eq!(none.profiles[0].auth.password, "");
    }

    #[test]
    fn decrypt_never_panics_on_any_bytes() {
        use base64::Engine as _;
        let engine = base64::engine::general_purpose::STANDARD;
        for bytes in [
            &[][..],
            &[3],
            &[3, 0],
            &[3, 2],
            &[3, 2, 1],
            &[3, 2, 1, 2],
            &[2, 0, 1, 2],
            &[3, 1, 1, 2, 3],
            &[3, 4, 1, 2, 3],
            &[3, 0xff, 1, 2, 3],
        ] {
            assert!(decrypt(&engine.encode(bytes), 1).is_none() || bytes.len() >= 3);
        }
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for _ in 0..20_000 {
            let len = (rng.next() % 40) as usize;
            let mut bytes: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
            if !bytes.is_empty() && rng.next().is_multiple_of(2) {
                bytes[0] = 3;
            }
            let _ = decrypt(&engine.encode(&bytes), rng.next());
        }
    }

    #[test]
    fn compass_entries_of_every_wrong_shape() {
        for value in [
            json!(null),
            json!(1),
            json!("x"),
            json!([]),
            json!({}),
            json!({ "connections": {} }),
            json!({ "connectionInfo": null }),
        ] {
            let imported = compass(value);
            assert!(imported.profiles.is_empty());
        }
        let imported = compass(json!({ "connections": [
            null, 1, {}, { "connectionOptions": null },
            { "connectionOptions": { "connectionString": 5 } },
            { "connectionOptions": { "connectionString": "" } },
            { "connectionOptions": { "connectionString": "http://x" } },
            { "connectionOptions": { "connectionString": "mongodb://" } },
            { "connectionOptions": { "connectionString": "mongodb+srv://a,b" } },
            { "connectionOptions": { "connectionString": "mongodb://h:99999" } },
            { "connectionOptions": { "connectionString": "mongodb://::1" } },
            { "favorite": { "name": 3 }, "connectionOptions": { "connectionString": "mongodb://ok" } },
        ]}));
        assert_eq!(imported.profiles.len(), 1);
        assert_eq!(imported.skipped.len(), 11);
        assert!(
            imported
                .skipped
                .iter()
                .all(|s| s.starts_with("A connection: "))
        );
    }

    #[test]
    fn compass_strings_keep_what_mongster_has_no_field_for() {
        let imported = compass(json!({ "connectionOptions": { "connectionString":
            "  \"mongodb+srv://u%40x:p%40ss%3A%2F@cluster0.example.net/app?retryWrites=true&w=majority&AUTHSOURCE=admin&loadBalanced=true&authMechanismProperties=AWS_SESSION_TOKEN:abc%2Bdef&appName=My%20App%26x\"\n" } }));
        let profile = &imported.profiles[0];
        assert_eq!(profile.auth.username, "u@x");
        assert_eq!(profile.auth.password, "p@ss:/");
        assert_eq!(profile.auth.auth_source, "admin");
        assert_eq!(profile.general.app_name, "My App&x");
        let parsed = profiles::parse_uri(&profile.uri).unwrap();
        assert_eq!(parsed.database, "app");
        assert_eq!(
            parsed.extra,
            [
                "retryWrites=true",
                "w=majority",
                "loadBalanced=true",
                "authMechanismProperties=AWS_SESSION_TOKEN:abc%2Bdef"
            ]
        );
        let full = parsed.with_credentials(&profile.auth, &profile.tls, &profile.general);
        assert!(full.contains("loadBalanced=true"), "{full}");
        assert!(
            full.contains("authMechanismProperties=AWS_SESSION_TOKEN:abc%2Bdef"),
            "{full}"
        );
        let again = profiles::parse_uri(&full).unwrap();
        assert_eq!(again.app_name, "My App&x");
        assert_eq!(again.auth_source, "admin");
    }

    #[test]
    fn compass_tunnels_count_only_with_a_host() {
        let with = |tunnel: Value| {
            compass(json!({ "connectionOptions": {
                "connectionString": "mongodb://h", "sshTunnel": tunnel } }))
        };
        assert_eq!(with(json!({ "host": "" })).profiles.len(), 1);
        assert_eq!(with(json!({ "host": "   " })).profiles.len(), 1);
        assert_eq!(with(json!({ "host": 5 })).profiles.len(), 1);
        assert_eq!(with(json!(null)).profiles.len(), 1);
        assert_eq!(with(json!({ "host": "jump" })).skipped.len(), 1);
    }

    #[test]
    fn parse_uri_never_panics_and_what_it_reads_round_trips() {
        let pieces = [
            "mongodb://",
            "mongodb+srv://",
            "@",
            ":",
            "/",
            "?",
            "&",
            "=",
            ",",
            "%",
            "%4",
            "%41",
            "%ZZ",
            "[",
            "]",
            "::1",
            "h",
            "27017",
            "0",
            "é",
            "🚀",
            "名",
            " ",
            "\"",
            "'",
            "`",
            "#",
            "tls=true",
            "authSource=",
            "\\",
            "\n",
            "\u{0}",
        ];
        let mut rng = Rng(0x2545_f491_4f6c_dd1d);
        for _ in 0..50_000 {
            let count = (rng.next() % 12) as usize;
            let mut text = String::from(*rng.pick(&["mongodb://", "mongodb+srv://", ""]));
            for _ in 0..count {
                text.push_str(rng.pick(&pieces));
            }
            let Ok(parsed) = profiles::parse_uri(&text) else {
                continue;
            };
            let saved = parsed.without_credentials();
            let again =
                profiles::parse_uri(&saved).unwrap_or_else(|e| panic!("{text:?} → {saved:?}: {e}"));
            assert_eq!(again.hosts, parsed.hosts, "{text:?}");
            assert_eq!(again.database, parsed.database, "{text:?}");
            let full =
                parsed.with_credentials(&Auth::default(), &Tls::default(), &General::default());
            let full =
                profiles::parse_uri(&full).unwrap_or_else(|e| panic!("{text:?} → {full:?}: {e}"));
            assert_eq!(full.username, parsed.username, "{text:?}");
            assert_eq!(full.password, parsed.password, "{text:?}");
        }
    }

    #[test]
    fn random_json_files_never_panic() {
        let dir = tempfile::tempdir().unwrap();
        let values = [
            json!(null),
            json!(true),
            json!(0),
            json!(-1),
            json!(1e308),
            json!("x"),
            json!(""),
            json!([]),
            json!({}),
            json!("mongodb://h"),
            json!(["a:1"]),
            json!({ "enabled": true }),
            json!({ "host": "j" }),
            json!("::1"),
            json!(65536),
            json!("27017"),
            json!("evil@x"),
        ];
        let keys = [
            "connections",
            "connectionName",
            "serverHost",
            "serverPort",
            "credentials",
            "ssl",
            "ssh",
            "replicaSet",
            "isReplicaSet",
            "members",
            "setName",
            "userName",
            "userPassword",
            "userPasswordEncrypted",
            "mechanism",
            "connectionInfo",
            "connectionOptions",
            "connectionString",
            "favorite",
            "name",
            "sshTunnel",
            "defaultDatabase",
            "databaseName",
        ];
        let mut rng = Rng(0xdead_beef_cafe_f00d);
        fn build(rng: &mut Rng, keys: &[&str], values: &[Value], depth: usize) -> Value {
            match rng.next() % if depth > 4 { 2 } else { 4 } {
                0 | 1 => rng.pick(values).clone(),
                2 => Value::Array(
                    (0..rng.next() % 4)
                        .map(|_| build(rng, keys, values, depth + 1))
                        .collect(),
                ),
                _ => Value::Object(
                    (0..rng.next() % 5)
                        .map(|_| {
                            (
                                rng.pick(keys).to_string(),
                                build(rng, keys, values, depth + 1),
                            )
                        })
                        .collect(),
                ),
            }
        }
        for round in 0..3_000 {
            let value = build(&mut rng, &keys, &values, 0);
            let path = file(&dir, &format!("{round}.json"), value.to_string().as_bytes());
            if let Ok((_, imported)) = import_file(&path) {
                imported.profiles.iter().for_each(assert_usable);
            }
            from_robo3t(&value, Some(rng.next()))
                .profiles
                .iter()
                .for_each(assert_usable);
            let _ = compass(value);
        }
    }
}
