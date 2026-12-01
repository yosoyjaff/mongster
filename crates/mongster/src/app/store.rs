//! Mongster's own SQLite file: one key/value table holding the connection
//! profiles and the settings, each as JSON under its key.
use rusqlite::{Connection, OptionalExtension, params};
use std::path::{Path, PathBuf};

pub(crate) struct Store {
    conn: Connection,
}

impl Store {
    pub(crate) fn open(path: &Path) -> Result<Self, String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        }
        let conn = Connection::open(path).map_err(|e| e.to_string())?;
        // The file holds the saved passwords: only its owner reads it.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
        Self::init(conn)
    }

    #[cfg(test)]
    pub(crate) fn memory() -> Self {
        Self::init(Connection::open_in_memory().unwrap()).unwrap()
    }

    fn init(conn: Connection) -> Result<Self, String> {
        // A second Mongster writing at the same moment waits instead of failing.
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(|e| e.to_string())?;
        // secure_delete: what a write replaces is overwritten on disk, not
        // left in free pages, so a password removed from the file is gone.
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA secure_delete=ON;
             CREATE TABLE IF NOT EXISTS native_settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);",
        )
        .map_err(|e| e.to_string())?;
        let store = Self { conn };
        store.migrate()?;
        Ok(store)
    }

    /// Wipes what earlier writes left behind: the write-ahead log is folded
    /// back and truncated, and the file is rebuilt without free pages.
    pub(crate) fn scrub(&self) {
        let _ = self
            .conn
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM;");
    }

    pub(crate) fn setting(&self, key: &str) -> Result<Option<String>, String> {
        self.conn
            .query_row(
                "SELECT value FROM native_settings WHERE key=?1",
                [key],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())
    }

    pub(crate) fn save_setting(&self, key: &str, value: &str) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO native_settings(key,value) VALUES(?1,?2)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                params![key, value],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Keys saved before the app was named Mongster move to `mongster.*`
    /// (a key already there wins), and the collection style saved under its
    /// old name becomes `Classic`. Runs on every start; once nothing is left
    /// under the old prefix it does nothing.
    fn migrate(&self) -> Result<(), String> {
        const OLD: &str = "robo3t.";
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT OR IGNORE INTO native_settings(key,value)
             SELECT 'mongster.' || substr(key, ?2), value FROM native_settings
             WHERE substr(key, 1, ?3) = ?1 AND key != ?1 || 'legacy-imported'",
            params![OLD, OLD.len() as i64 + 1, OLD.len() as i64],
        )
        .map_err(|e| e.to_string())?;
        let moved = tx
            .execute(
                "DELETE FROM native_settings WHERE substr(key, 1, ?2) = ?1",
                params![OLD, OLD.len() as i64],
            )
            .map_err(|e| e.to_string())?;
        if moved > 0 {
            tx.execute(
                "UPDATE native_settings SET value = replace(value, '\"Robo3t\"', '\"Classic\"')
                 WHERE key = 'mongster.settings'",
                [],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())
    }
}

/// Where Mongster keeps its data. `MONGSTER_DATA_DIR` overrides it; debug
/// builds use a separate folder so development never touches the installed
/// app's.
pub(crate) fn data_dir() -> PathBuf {
    if let Some(path) = std::env::var_os("MONGSTER_DATA_DIR") {
        return path.into();
    }
    platform_data_base().join(folder("Mongster"))
}

/// A data folder's name, with " Development" in debug builds.
fn folder(app: &str) -> String {
    if cfg!(debug_assertions) {
        format!("{app} Development")
    } else {
        app.to_owned()
    }
}

fn platform_data_base() -> PathBuf {
    let home = || PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    #[cfg(target_os = "macos")]
    let base = home().join("Library/Application Support");
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(home);
    #[cfg(not(any(target_os = "macos", windows)))]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join(".local/share"));
    base
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_overwrite() {
        let store = Store::memory();
        assert_eq!(store.setting("mongster.x").unwrap(), None);
        store.save_setting("mongster.x", "1").unwrap();
        store.save_setting("mongster.x", "2").unwrap();
        assert_eq!(store.setting("mongster.x").unwrap().as_deref(), Some("2"));
    }

    #[test]
    fn old_keys_move_to_mongster_without_replacing_existing_ones() {
        let dir = std::env::temp_dir().join(format!("mongster-migrate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("mongster.db");
        let _ = std::fs::remove_file(&path);
        let old = Connection::open(&path).unwrap();
        old.execute_batch(
            "CREATE TABLE native_settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);
             INSERT INTO native_settings VALUES('robo3t.connections','[old]'),
               ('robo3t.settings','{\"query\":\"Robo3t\"}'),('robo3t.legacy-imported','1'),
               ('mongster.connections','[new]'),('mongster.flows','[]');",
        )
        .unwrap();
        drop(old);
        let store = Store::open(&path).unwrap();
        assert_eq!(
            store.setting("mongster.connections").unwrap().as_deref(),
            Some("[new]")
        );
        assert_eq!(
            store.setting("mongster.settings").unwrap().as_deref(),
            Some(r#"{"query":"Classic"}"#)
        );
        assert_eq!(store.setting("mongster.legacy-imported").unwrap(), None);
        let left: i64 = store
            .conn
            .query_row(
                "SELECT count(*) FROM native_settings WHERE key LIKE 'robo3t.%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(left, 0);
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
