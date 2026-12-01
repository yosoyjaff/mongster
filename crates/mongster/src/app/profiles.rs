//! Saved MongoDB connections: the profile model, the connection-string
//! parser and the store that keeps them between launches.
use super::store::Store;
use serde::{Deserialize, Serialize};

/// Where the profiles live in the settings table.
const SETTING_KEY: &str = "mongster.connections";

/// How the client authenticates.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Auth {
    pub username: String,
    /// The password while it is in memory: typed in the form, taken from a
    /// connection string or asked for. It is never written to mongster.db
    /// (it lives in the OS secret store, see `secrets`); reading it back is
    /// only for files from before that, so they can be migrated.
    #[serde(skip_serializing)]
    pub password: String,
    pub auth_source: String,
    /// `SCRAM-SHA-1`, `SCRAM-SHA-256`, `MONGODB-X509` (the client
    /// certificate is the login), `PLAIN` (LDAP) or empty for the server's
    /// default.
    pub mechanism: String,
    /// Whether the password is kept in the OS secret store, or asked for
    /// each time the connection opens.
    pub save_password: bool,
}

/// The mechanisms the connection dialog offers: the value and its name.
pub(crate) const MECHANISMS: [(&str, &str); 5] = [
    ("", "Default"),
    ("SCRAM-SHA-256", "SCRAM-SHA-256"),
    ("SCRAM-SHA-1", "SCRAM-SHA-1"),
    ("MONGODB-X509", "X.509"),
    ("PLAIN", "LDAP"),
];

impl Auth {
    /// Whether connecting needs a password: a username is set and the
    /// mechanism is not X.509, where the certificate is the login.
    pub(crate) fn needs_password(&self) -> bool {
        !self.username.trim().is_empty() && self.mechanism != "MONGODB-X509"
    }
}

impl Default for Auth {
    fn default() -> Self {
        Self {
            username: String::new(),
            password: String::new(),
            auth_source: String::new(),
            mechanism: String::new(),
            save_password: true,
        }
    }
}

/// Never prints the password.
impl std::fmt::Debug for Auth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Auth")
            .field("username", &self.username)
            .field(
                "password",
                &if self.password.is_empty() { "" } else { "***" },
            )
            .field("auth_source", &self.auth_source)
            .field("mechanism", &self.mechanism)
            .field("save_password", &self.save_password)
            .finish()
    }
}

/// TLS settings, kept flat the way the connection dialog edits them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Tls {
    pub enabled: bool,
    pub allow_invalid_certificates: bool,
    /// The certificate authority's PEM file, when the server's certificate
    /// is not signed by one the system trusts.
    pub ca_file: String,
    /// The client's certificate and key in one PEM file, for servers that
    /// ask for it, and for X.509 logins.
    pub cert_key_file: String,
}

/// The `General` tab of the connection dialog.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct General {
    pub read_preference: String,
    pub replica_set: String,
    pub direct_connection: bool,
    pub app_name: String,
}

/// One saved connection.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ConnectionProfile {
    pub id: String,
    pub name: String,
    /// The connection string without credentials.
    pub uri: String,
    /// The accent the sidebar paints the connection's dot with.
    pub color: Option<u32>,
    pub favorite: bool,
    pub auth: Auth,
    pub tls: Tls,
    pub general: General,
    pub last_used: Option<u64>,
}

impl Default for ConnectionProfile {
    fn default() -> Self {
        Self {
            id: new_id(),
            name: String::new(),
            uri: String::new(),
            color: None,
            favorite: false,
            auth: Auth::default(),
            tls: Tls::default(),
            general: General::default(),
            last_used: None,
        }
    }
}

impl ConnectionProfile {
    /// `localhost:27017`, taken from the URI's first host.
    pub(crate) fn address(&self) -> String {
        match parse_uri(&self.uri) {
            Ok(parsed) => parsed.hosts.join(", "),
            Err(_) => self.uri.clone(),
        }
    }

    /// What the sidebar and the workspace tab call this connection.
    pub(crate) fn label(&self) -> String {
        if self.name.trim().is_empty() {
            self.address()
        } else {
            self.name.clone()
        }
    }

    /// The connection string with the password in place, ready for the driver.
    /// The connection string the driver opens, with the user name but never
    /// the password: that travels on its own, as the driver's credential.
    pub(crate) fn connection_string(&self) -> String {
        let Ok(parsed) = parse_uri(&self.uri) else {
            return self.uri.clone();
        };
        let auth = Auth {
            password: String::new(),
            ..self.auth.clone()
        };
        parsed.with_credentials(&auth, &self.tls, &self.general)
    }

    /// The connection string as it is shown: the password is masked.
    pub(crate) fn redacted(&self) -> String {
        let Ok(parsed) = parse_uri(&self.uri) else {
            return self.uri.clone();
        };
        parsed.redacted()
    }
}

/// A parsed `mongodb://` or `mongodb+srv://` connection string.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct ParsedUri {
    pub scheme: String,
    pub username: String,
    pub password: String,
    pub hosts: Vec<String>,
    pub database: String,
    pub auth_source: String,
    pub replica_set: String,
    pub read_preference: String,
    pub tls: bool,
    pub app_name: String,
    pub auth_mechanism: String,
    pub tls_ca_file: String,
    pub tls_cert_key_file: String,
    pub tls_allow_invalid_certificates: bool,
    pub direct_connection: bool,
    /// The options Mongster has no field for (`retryWrites`, `w`,
    /// `loadBalanced`, `authMechanismProperties`, …), as written: kept in
    /// the saved string and handed to the driver unchanged.
    pub extra: Vec<String>,
}

/// The connection string as `redacted` shows it: never the password.
impl std::fmt::Debug for ParsedUri {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.redacted())
    }
}

impl ParsedUri {
    /// The string with the profile's credentials and options folded back in.
    pub(crate) fn with_credentials(&self, auth: &Auth, tls: &Tls, general: &General) -> String {
        let mut out = String::new();
        out.push_str(if self.scheme == "mongodb+srv" {
            "mongodb+srv://"
        } else {
            "mongodb://"
        });
        let username = if auth.username.trim().is_empty() {
            self.username.clone()
        } else {
            auth.username.clone()
        };
        let password = if auth.password.is_empty() {
            self.password.clone()
        } else {
            auth.password.clone()
        };
        if !username.is_empty() {
            out.push_str(&encode(&username));
            if !password.is_empty() {
                out.push(':');
                out.push_str(&encode(&password));
            }
            out.push('@');
        }
        out.push_str(&self.hosts.join(","));
        if !self.database.is_empty() {
            out.push('/');
            out.push_str(&encode(&self.database));
        }
        let mut options: Vec<(String, String)> = Vec::new();
        let mechanism = if auth.mechanism.trim().is_empty() {
            self.auth_mechanism.clone()
        } else {
            auth.mechanism.trim().to_owned()
        };
        let mut auth_source = if auth.auth_source.trim().is_empty() {
            self.auth_source.clone()
        } else {
            auth.auth_source.trim().to_owned()
        };
        // X.509 and LDAP log in against $external, not a database.
        if auth_source.is_empty() && matches!(mechanism.as_str(), "MONGODB-X509" | "PLAIN") {
            auth_source = "$external".into();
        }
        if !auth_source.is_empty() {
            options.push(("authSource".into(), encode(&auth_source)));
        }
        if !mechanism.is_empty() {
            options.push(("authMechanism".into(), encode(&mechanism)));
        }
        let replica_set = if general.replica_set.trim().is_empty() {
            self.replica_set.clone()
        } else {
            general.replica_set.trim().to_owned()
        };
        if !replica_set.is_empty() {
            options.push(("replicaSet".into(), encode(&replica_set)));
        }
        let read_preference = if general.read_preference.trim().is_empty() {
            self.read_preference.clone()
        } else {
            general.read_preference.trim().to_owned()
        };
        if !read_preference.is_empty() {
            options.push(("readPreference".into(), encode(&read_preference)));
        }
        let app_name = if general.app_name.trim().is_empty() {
            self.app_name.clone()
        } else {
            general.app_name.trim().to_owned()
        };
        if !app_name.is_empty() {
            options.push(("appName".into(), encode(&app_name)));
        }
        if general.direct_connection || self.direct_connection {
            options.push(("directConnection".into(), "true".into()));
        }
        let pick = |own: &str, parsed: &str| {
            if own.trim().is_empty() {
                parsed.trim().to_owned()
            } else {
                own.trim().to_owned()
            }
        };
        let ca_file = pick(&tls.ca_file, &self.tls_ca_file);
        let cert_key_file = pick(&tls.cert_key_file, &self.tls_cert_key_file);
        // A certificate file means TLS, even if the switch was left off.
        if tls.enabled || self.tls || !ca_file.is_empty() || !cert_key_file.is_empty() {
            options.push(("tls".into(), "true".into()));
        }
        if !ca_file.is_empty() {
            options.push(("tlsCAFile".into(), encode(&ca_file)));
        }
        if !cert_key_file.is_empty() {
            options.push(("tlsCertificateKeyFile".into(), encode(&cert_key_file)));
        }
        if tls.allow_invalid_certificates || self.tls_allow_invalid_certificates {
            options.push(("tlsAllowInvalidCertificates".into(), "true".into()));
        }
        let mut parts: Vec<String> = options
            .into_iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        parts.extend(self.extra.iter().cloned());
        if !parts.is_empty() {
            out.push('?');
            out.push_str(&parts.join("&"));
        }
        out
    }

    /// The string with the password masked, for the sidebar and the dialog.
    pub(crate) fn redacted(&self) -> String {
        let mut out = String::new();
        out.push_str(if self.scheme == "mongodb+srv" {
            "mongodb+srv://"
        } else {
            "mongodb://"
        });
        if !self.username.is_empty() {
            out.push_str(&self.username);
            if !self.password.is_empty() {
                out.push_str(":*****");
            }
            out.push('@');
        }
        out.push_str(&self.hosts.join(","));
        if !self.database.is_empty() {
            out.push('/');
            out.push_str(&self.database);
        }
        out
    }

    /// The string without any user info: what a profile keeps.
    pub(crate) fn without_credentials(&self) -> String {
        let mut out = String::new();
        out.push_str(if self.scheme == "mongodb+srv" {
            "mongodb+srv://"
        } else {
            "mongodb://"
        });
        out.push_str(&self.hosts.join(","));
        if !self.database.is_empty() || !self.extra.is_empty() {
            out.push('/');
            out.push_str(&encode(&self.database));
        }
        if !self.extra.is_empty() {
            out.push('?');
            out.push_str(&self.extra.join("&"));
        }
        out
    }
}

/// Reads a connection string into its parts.
pub(crate) fn parse_uri(uri: &str) -> Result<ParsedUri, String> {
    // A string copied from a shell line or a doc often keeps its quotes;
    // they are never part of the address.
    let trimmed = uri
        .trim()
        .trim_matches(|c| matches!(c, '\'' | '"' | '`'))
        .trim();
    let scheme = if trimmed.starts_with("mongodb+srv://") {
        "mongodb+srv"
    } else if trimmed.starts_with("mongodb://") {
        "mongodb"
    } else {
        return Err("A connection string starts with mongodb:// or mongodb+srv://".into());
    };
    let rest = &trimmed[scheme.len() + 3..];
    let (body, query) = match rest.split_once('?') {
        Some((body, query)) => (body, query),
        None => (rest, ""),
    };
    let (authority, database) = match body.split_once('/') {
        Some((authority, path)) => (authority, path.to_owned()),
        None => (body, String::new()),
    };
    // The user info ends at the last `@`; a password may hold escaped `@`.
    let (user_info, hosts) = match authority.rsplit_once('@') {
        Some((user_info, hosts)) => (user_info, hosts),
        None => ("", authority),
    };
    let (username, password) = match user_info.split_once(':') {
        Some((username, password)) => (decode(username), decode(password)),
        None => (decode(user_info), String::new()),
    };
    // A password without a user logs nobody in.
    let password = if username.is_empty() {
        String::new()
    } else {
        password
    };
    let hosts: Vec<String> = hosts
        .split(',')
        .map(|host| host.trim().to_owned())
        .filter(|host| !host.is_empty())
        .collect();
    if hosts.is_empty() {
        return Err("Add a host, for example localhost:27017".into());
    }
    if scheme == "mongodb+srv" && hosts.len() > 1 {
        return Err("An mongodb+srv:// connection string takes a single host".into());
    }
    for host in &hosts {
        validate_host(host)?;
    }
    let mut parsed = ParsedUri {
        scheme: scheme.to_owned(),
        username,
        password,
        hosts,
        database: decode(&database),
        ..Default::default()
    };
    for pair in query.split('&').filter(|pair| !pair.trim().is_empty()) {
        let (key, value) = match pair.split_once('=') {
            Some((key, value)) => (decode(key), decode(value)),
            None => (decode(pair), String::new()),
        };
        // Option names are case-insensitive in a connection string.
        match key.trim().to_ascii_lowercase().as_str() {
            "authsource" => parsed.auth_source = value,
            "replicaset" => parsed.replica_set = value,
            "readpreference" => parsed.read_preference = value,
            "appname" => parsed.app_name = value,
            "tls" | "ssl" => parsed.tls = value.eq_ignore_ascii_case("true"),
            "authmechanism" => parsed.auth_mechanism = value,
            "tlscafile" => parsed.tls_ca_file = value,
            "tlscertificatekeyfile" => parsed.tls_cert_key_file = value,
            "tlsallowinvalidcertificates" | "tlsinsecure" => {
                parsed.tls_allow_invalid_certificates = value.eq_ignore_ascii_case("true")
            }
            "directconnection" => parsed.direct_connection = value.eq_ignore_ascii_case("true"),
            _ => parsed.extra.push(pair.trim().to_owned()),
        }
    }
    Ok(parsed)
}

/// A host is `name` or `name:port`.
fn validate_host(host: &str) -> Result<(), String> {
    if host.is_empty() {
        return Err("Add a host, for example localhost:27017".into());
    }
    if host.contains(['/', '?', '@', '#', ' ', '\\']) {
        return Err(format!("`{host}` is not a valid host"));
    }
    // An IPv6 address goes in brackets: [::1] or [::1]:27017.
    let (name, port) = if let Some(rest) = host.strip_prefix('[') {
        let Some((address, after)) = rest.split_once(']') else {
            return Err(format!("`{host}` is missing its closing bracket"));
        };
        if address.is_empty() {
            return Err(format!("`{host}` is missing a host name"));
        }
        match after.strip_prefix(':') {
            Some(port) => (address, Some(port)),
            None if after.is_empty() => (address, None),
            None => return Err(format!("`{host}` is not a valid host")),
        }
    } else {
        match host.split_once(':') {
            Some((name, port)) => (name, Some(port)),
            None => (host, None),
        }
    };
    if name.is_empty() {
        return Err(format!("`{host}` is missing a host name"));
    }
    // A name, or in brackets an IPv6 address (with its zone after `%`).
    let allowed = |c: char| {
        c.is_alphanumeric()
            || matches!(c, '.' | '-' | '_')
            || (host.starts_with('[') && matches!(c, ':' | '%'))
    };
    if !name.chars().all(allowed) {
        return Err(format!("`{host}` is not a valid host"));
    }
    if let Some(port) = port
        && !port.parse::<u16>().is_ok_and(|port| port > 0)
    {
        return Err(format!("`{port}` is not a valid port"));
    }
    Ok(())
}

fn decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 3 <= bytes.len()
            && bytes[index + 1].is_ascii_hexdigit()
            && bytes[index + 2].is_ascii_hexdigit()
        {
            let hex = |b: u8| (b as char).to_digit(16).unwrap_or(0) as u8;
            out.push(hex(bytes[index + 1]) << 4 | hex(bytes[index + 2]));
            index += 3;
            continue;
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// A fresh profile id.
pub(crate) fn new_id() -> String {
    format!(
        "{:x}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or_default()
    )
}

/// Reads the saved profiles from the store.
///
/// Two profiles pointing at the same server are one profile: the list keeps
/// the first of them.
pub(crate) fn load(store: &Store) -> Vec<ConnectionProfile> {
    let Some(raw) = store.setting(SETTING_KEY).ok().flatten() else {
        return Vec::new();
    };
    // Each profile reads on its own, so one that no longer parses does not
    // take the others with it. The saved text is kept aside first: the next
    // save would otherwise overwrite what could not be read.
    let items = match serde_json::from_str::<Vec<serde_json::Value>>(&raw) {
        Ok(items) => items,
        Err(_) => {
            back_up(store, &raw);
            return Vec::new();
        }
    };
    let mut broken = false;
    let mut seen: Vec<(String, String)> = Vec::new();
    let mut profiles = Vec::new();
    for item in items {
        let Ok(profile) = serde_json::from_value::<ConnectionProfile>(item) else {
            broken = true;
            continue;
        };
        let login = (profile.uri.clone(), profile.auth.username.clone());
        if seen.contains(&login) {
            continue;
        }
        seen.push(login);
        profiles.push(profile);
    }
    if broken {
        back_up(store, &raw);
    }
    profiles
}

fn back_up(store: &Store, raw: &str) {
    let key = format!("{SETTING_KEY}.unreadable");
    if store.setting(&key).ok().flatten().is_none() {
        let _ = store.save_setting(&key, &scrub_passwords(raw));
    }
}

/// Saved profiles' text with every password taken out, for the copies the
/// app keeps: the unreadable backup and the files of older versions.
pub(crate) fn scrub_passwords(raw: &str) -> String {
    fn strip(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Object(map) => {
                map.remove("password");
                map.values_mut().for_each(strip);
            }
            serde_json::Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    match serde_json::from_str::<serde_json::Value>(raw) {
        Ok(mut value) => {
            strip(&mut value);
            value.to_string()
        }
        // Text that does not even parse cannot be stripped field by field;
        // keeping it would keep its passwords, so it is not kept.
        Err(_) => String::new(),
    }
}

/// Moves passwords found in the saved profiles (files from before the
/// secret store) into the OS secret store, and rewrites the profiles
/// without them. A password the store cannot take stays in memory for this
/// session only. Returns how many were moved and how many could not be.
pub(crate) fn move_passwords_to_keyring(
    store: &Store,
    profiles: &[ConnectionProfile],
) -> (usize, usize) {
    let with_password: Vec<&ConnectionProfile> = profiles
        .iter()
        .filter(|profile| !profile.auth.password.is_empty())
        .collect();
    let unreadable = format!("{SETTING_KEY}.unreadable");
    let backup = store.setting(&unreadable).ok().flatten();
    let backup_has_password = backup
        .as_deref()
        .is_some_and(|raw| raw.contains("\"password\""));
    if with_password.is_empty() && !backup_has_password {
        return (0, 0);
    }
    let mut moved = 0;
    for profile in &with_password {
        if super::secrets::save(&profile.id, &profile.auth.password).is_ok() {
            moved += 1;
        }
    }
    // Rewritten without passwords (they are never serialised), then the old
    // text is wiped from the file's free pages and its write-ahead log.
    let _ = save(store, profiles);
    if let Some(raw) = backup {
        let _ = store.save_setting(&unreadable, &scrub_passwords(&raw));
    }
    store.scrub();
    (moved, with_password.len() - moved)
}

/// Writes the profiles back to the store.
pub(crate) fn save(store: &Store, profiles: &[ConnectionProfile]) -> Result<(), String> {
    let raw = serde_json::to_string(profiles).map_err(|e| e.to_string())?;
    store.save_setting(SETTING_KEY, &raw)
}

#[cfg(test)]
mod tests {
    #[test]
    fn tls_files_mechanism_and_pasted_options_reach_the_driver() {
        let parsed = super::parse_uri(
            "mongodb://h:27017/?authMechanism=MONGODB-X509&tlsCAFile=%2Fetc%2Fca.pem&directConnection=true",
        )
        .unwrap();
        assert_eq!(parsed.auth_mechanism, "MONGODB-X509");
        assert_eq!(parsed.tls_ca_file, "/etc/ca.pem");
        assert!(parsed.direct_connection);
        let tls = super::Tls {
            cert_key_file: "/home/me/client key.pem".into(),
            ..Default::default()
        };
        let uri =
            parsed.with_credentials(&super::Auth::default(), &tls, &super::General::default());
        assert!(uri.contains("authSource=%24external"), "{uri}");
        assert!(uri.contains("authMechanism=MONGODB-X509"));
        assert!(uri.contains("tls=true"));
        assert!(uri.contains("tlsCAFile=%2Fetc%2Fca.pem"));
        assert!(uri.contains("tlsCertificateKeyFile=%2Fhome%2Fme%2Fclient%20key.pem"));
        assert!(uri.contains("directConnection=true"));
        let x509 = super::Auth {
            username: "CN=me".into(),
            mechanism: "MONGODB-X509".into(),
            ..Default::default()
        };
        assert!(!x509.needs_password());
    }

    use super::*;

    #[test]
    fn unreadable_profiles_are_kept_aside_and_the_rest_load() {
        let store = Store::memory();
        let good = ConnectionProfile {
            id: "a".into(),
            name: String::new(),
            uri: "mongodb://localhost".into(),
            color: None,
            favorite: false,
            auth: Auth::default(),
            tls: Tls::default(),
            general: General::default(),
            last_used: None,
        };
        let raw = format!("[{}, {{\"id\": 5}}]", serde_json::to_string(&good).unwrap());
        store.save_setting(SETTING_KEY, &raw).unwrap();
        assert_eq!(load(&store), vec![good]);
        let key = format!("{SETTING_KEY}.unreadable");
        let kept = |store: &Store| -> serde_json::Value {
            serde_json::from_str(&store.setting(&key).unwrap().unwrap()).unwrap()
        };
        let expected: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(kept(&store), expected);

        store.save_setting(SETTING_KEY, "not json").unwrap();
        assert!(load(&store).is_empty());
        // The first unreadable copy is the one kept.
        assert_eq!(kept(&store), expected);
    }

    #[test]
    fn passwords_are_never_written_and_are_scrubbed_from_copies() {
        let auth = Auth {
            username: "ana".into(),
            password: "s3cret".into(),
            ..Default::default()
        };
        let json = serde_json::to_string(&auth).unwrap();
        // `save_password` is kept; the password itself never is.
        assert!(!json.contains("s3cret") && !json.contains("\"password\""));
        // Files from before still parse, password included, to migrate it.
        let old: Auth = serde_json::from_str(r#"{"username":"ana","password":"old"}"#).unwrap();
        assert_eq!(old.password, "old");
        assert!(old.save_password);
        // Copies lose every password, however deep.
        let raw = r#"[{"id":"a","auth":{"username":"ana","password":"x"}},{"password":"y"}]"#;
        let scrubbed = scrub_passwords(raw);
        assert!(!scrubbed.contains("password") && scrubbed.contains("ana"));
        assert_eq!(scrub_passwords("not json"), "");
        // Debug output masks it.
        assert!(!format!("{auth:?}").contains("s3cret"));
    }

    #[test]
    fn decode_handles_escapes_at_the_end_and_malformed_ones() {
        assert_eq!(decode("p%40ss%40"), "p@ss@");
        assert_eq!(decode("100%"), "100%");
        assert_eq!(decode("%4"), "%4");
        assert_eq!(decode("%+5x"), "%+5x");
        assert_eq!(decode("%é%41"), "%éA");
    }

    #[test]
    fn pasted_quotes_are_dropped() {
        let parsed =
            parse_uri("'mongodb://admin:secret@localhost:27017/?authSource=admin'").unwrap();
        assert_eq!(parsed.auth_source, "admin");
        let parsed = parse_uri("mongodb://localhost:27017/?authSource=admin\"").unwrap();
        assert_eq!(parsed.auth_source, "admin");
    }

    #[test]
    fn credentials_round_trip_through_the_connection_string() {
        let password = "p@ss:w/rd%é";
        assert_eq!(decode(&encode(password)), password);
        let parsed = parse_uri("mongodb://localhost:27017/app").unwrap();
        let auth = Auth {
            username: "ana".into(),
            password: password.into(),
            ..Default::default()
        };
        let uri = parsed.with_credentials(&auth, &Tls::default(), &General::default());
        let back = parse_uri(&uri).unwrap();
        assert_eq!(back.username, "ana");
        assert_eq!(back.password, password);
        assert_eq!(back.hosts, vec!["localhost:27017".to_owned()]);
    }
}
