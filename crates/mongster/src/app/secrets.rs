//! Saved passwords, kept in the operating system's secret store instead of
//! mongster.db: the Keychain on macOS, Credential Manager on Windows and the
//! Secret Service (GNOME Keyring, KWallet) on Linux. Each password is an
//! entry of the service `app.mongster` whose account is the connection's id.
//!
//! The store encrypts them with the user's login, so they are unreadable on
//! a stolen disk or in a backup of the data folder. Where no store runs (a
//! bare window manager, a headless session), nothing is saved: the password
//! is asked for when the connection opens.
use keyring_core::{Entry, Error};
use std::sync::OnceLock;
use std::sync::{Arc, Mutex};
use zeroize::Zeroizing;

/// Debug builds keep their passwords apart, as they keep their data folder.
const SERVICE: &str = if cfg!(debug_assertions) {
    "app.mongster.dev"
} else {
    "app.mongster"
};

/// Whether a secret store could be opened, decided once.
static AVAILABLE: OnceLock<Result<(), String>> = OnceLock::new();

/// Opens the platform's secret store. Called once, off the UI thread is not
/// required: opening only connects to the store, it reads nothing.
pub(crate) fn init() -> Result<(), String> {
    AVAILABLE
        .get_or_init(|| {
            platform_store()
                .map(keyring_core::set_default_store)
                .map_err(|error| error.to_string())
        })
        .clone()
}

#[cfg(target_os = "macos")]
fn platform_store() -> keyring_core::Result<std::sync::Arc<keyring_core::CredentialStore>> {
    Ok(apple_native_keyring_store::keychain::Store::new()?)
}

#[cfg(target_os = "windows")]
fn platform_store() -> keyring_core::Result<std::sync::Arc<keyring_core::CredentialStore>> {
    Ok(windows_native_keyring_store::Store::new()?)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn platform_store() -> keyring_core::Result<std::sync::Arc<keyring_core::CredentialStore>> {
    Ok(zbus_secret_service_keyring_store::Store::new()?)
}

/// Whether passwords can be saved: in the master password's vault, or in
/// the system's secret store.
pub(crate) fn available() -> bool {
    super::vault::enabled() || init().is_ok()
}

/// Whether the system's secret store can be used.
pub(crate) fn system_store() -> bool {
    init().is_ok()
}

fn entry(id: &str) -> Result<Entry, String> {
    init()?;
    Entry::new(SERVICE, id).map_err(|error| error.to_string())
}

/// Saves a connection's password, replacing the one it had: in the vault
/// when a master password is set, else in the system's store.
pub(crate) fn save(id: &str, password: &str) -> Result<(), String> {
    if super::vault::enabled() {
        return super::vault::save(id, password);
    }
    entry(id)?
        .set_password(password)
        .map_err(|error| error.to_string())
}

/// A connection's saved password, if it has one.
pub(crate) fn load(id: &str) -> Result<Option<Zeroizing<String>>, String> {
    if super::vault::enabled() {
        return super::vault::load(id);
    }
    system_load(id)
}

/// A password from the system's store only, as the vault takes them over.
pub(crate) fn system_load(id: &str) -> Result<Option<Zeroizing<String>>, String> {
    match entry(id)?.get_password() {
        Ok(password) => Ok(Some(Zeroizing::new(password))),
        Err(Error::NoEntry) => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

/// Forgets a connection's saved password; one that was never saved is fine.
/// Saved in the system's store before the master password was set, it is
/// gone from there too.
pub(crate) fn delete(id: &str) -> Result<(), String> {
    if super::vault::enabled() {
        return super::vault::delete(id);
    }
    system_delete(id)
}

/// Forgets a password in the system's store only.
pub(crate) fn system_delete(id: &str) -> Result<(), String> {
    match entry(id)?.delete_credential() {
        Ok(()) | Err(Error::NoEntry) => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

/// Sets the master password, moving the passwords the system's store
/// holds for `ids` into the vault and out of the store.
pub(crate) fn enable_master(password: &str, ids: &[String]) -> Result<(), String> {
    let moved: Vec<(String, Zeroizing<String>)> = if system_store() {
        ids.iter()
            .filter_map(|id| Some((id.clone(), system_load(id).ok().flatten()?)))
            .collect()
    } else {
        Vec::new()
    };
    super::vault::enable(password, &moved)?;
    for (id, _) in &moved {
        let _ = system_delete(id);
    }
    Ok(())
}

/// Removes the master password; the saved passwords go back to the
/// system's store, or are forgotten where there is none. Returns how many
/// were forgotten.
pub(crate) fn disable_master(password: &str) -> Result<usize, String> {
    let plain = super::vault::disable(password)?;
    let mut lost = 0;
    for (id, secret) in &plain {
        let kept = system_store()
            && entry(id)
                .and_then(|e| e.set_password(secret).map_err(|e| e.to_string()))
                .is_ok();
        if !kept {
            lost += 1;
        }
    }
    Ok(lost)
}

/// Gives the vault mongster.db.
pub(crate) fn attach(store: Arc<Mutex<super::store::Store>>) {
    super::vault::attach(store);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tests run without a real secret store (CI has none): the mock
    /// store stands in for it.
    fn mock() {
        let _ = AVAILABLE.get_or_init(|| {
            keyring_core::set_default_store(keyring_core::mock::Store::new().unwrap());
            Ok(())
        });
    }

    #[test]
    fn passwords_round_trip_and_delete() {
        mock();
        assert!(load("test-profile").unwrap().is_none());
        save("test-profile", "s3cret").unwrap();
        assert_eq!(load("test-profile").unwrap().unwrap().as_str(), "s3cret");
        save("test-profile", "other").unwrap();
        assert_eq!(load("test-profile").unwrap().unwrap().as_str(), "other");
        delete("test-profile").unwrap();
        assert!(load("test-profile").unwrap().is_none());
        // Deleting twice is not an error.
        delete("test-profile").unwrap();
    }
}
