//! The master password: saved passwords kept in mongster.db, encrypted with
//! a key that only the master password gives, instead of in the system's
//! secret store. For systems without one, and for anyone who wants the
//! passwords locked while Mongster is idle.
//!
//! The key is derived from the master password with Argon2id and a random
//! salt; each password is sealed with ChaCha20-Poly1305 under a fresh
//! nonce, which also detects a changed or corrupted entry. A known text
//! sealed the same way tells a right master password from a wrong one. The
//! master password itself is never stored; the key lives in memory only
//! while unlocked, and is wiped when Mongster locks.
use super::store::Store;
use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use chacha20poly1305::aead::rand_core::RngCore;
use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, OsRng};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

const HEADER_KEY: &str = "mongster.vault";
const ENTRIES_KEY: &str = "mongster.vault.entries";
const IDLE_KEY: &str = "mongster.vault.idle";
/// What the check entry seals.
const CHECK: &[u8] = b"mongster-vault-v1";
/// Minutes without use before Mongster locks, unless set otherwise.
pub(crate) const DEFAULT_IDLE_MINUTES: u64 = 15;
/// The shortest master password accepted.
pub(crate) const MIN_LENGTH: usize = 8;

/// A sealed value: its nonce and the ciphertext with its tag.
#[derive(Clone, Serialize, Deserialize)]
struct Sealed {
    nonce: String,
    data: String,
}

/// How the key is derived, and the check that tells a right master
/// password.
#[derive(Clone, Serialize, Deserialize)]
struct Header {
    salt: String,
    /// Argon2id's memory in KiB, passes and lanes.
    memory: u32,
    passes: u32,
    lanes: u32,
    check: Sealed,
}

struct State {
    store: Option<Arc<Mutex<Store>>>,
    key: Option<Zeroizing<[u8; 32]>>,
    /// When a saved password was last used, or Mongster was.
    last_used: Option<Instant>,
}

static STATE: Mutex<State> = Mutex::new(State {
    store: None,
    key: None,
    last_used: None,
});

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Gives the vault mongster.db. Called once at startup.
pub(crate) fn attach(store: Arc<Mutex<Store>>) {
    let mut state = state();
    state.store = Some(store);
    state.last_used = Some(Instant::now());
}

fn store() -> Result<Arc<Mutex<Store>>, String> {
    state()
        .store
        .clone()
        .ok_or_else(|| "The data file is not open.".to_owned())
}

fn read<T: for<'de> Deserialize<'de>>(key: &str) -> Option<T> {
    let store = store().ok()?;
    let store = store.lock().ok()?;
    let raw = store.setting(key).ok().flatten()?;
    if raw.is_empty() {
        return None;
    }
    serde_json::from_str(&raw).ok()
}

fn write(key: &str, value: Option<&impl Serialize>) -> Result<(), String> {
    let raw = match value {
        Some(value) => serde_json::to_string(value).map_err(|e| e.to_string())?,
        None => String::new(),
    };
    let store = store()?;
    let store = store
        .lock()
        .map_err(|_| "The data file is busy.".to_owned())?;
    store.save_setting(key, &raw)
}

fn header() -> Option<Header> {
    read(HEADER_KEY)
}

fn entries() -> BTreeMap<String, Sealed> {
    read(ENTRIES_KEY).unwrap_or_default()
}

/// Whether a master password is set.
pub(crate) fn enabled() -> bool {
    header().is_some()
}

/// Whether the vault is open: a master password is set and was typed.
pub(crate) fn unlocked() -> bool {
    state().key.is_some()
}

/// Whether a master password is set and Mongster waits for it.
pub(crate) fn locked() -> bool {
    enabled() && !unlocked()
}

/// Minutes without use before Mongster locks; 0 never locks.
pub(crate) fn idle_minutes() -> u64 {
    read(IDLE_KEY).unwrap_or(DEFAULT_IDLE_MINUTES)
}

pub(crate) fn set_idle_minutes(minutes: u64) -> Result<(), String> {
    write(IDLE_KEY, Some(&minutes))
}

/// Counts as use: the idle lock waits again from now.
pub(crate) fn touch() {
    state().last_used = Some(Instant::now());
}

/// Locks if Mongster sat unused longer than the idle time; true if it
/// just locked.
pub(crate) fn lock_if_idle() -> bool {
    let minutes = idle_minutes();
    let mut state = state();
    if minutes == 0 || state.key.is_none() {
        return false;
    }
    if state
        .last_used
        .is_some_and(|at| at.elapsed() >= Duration::from_secs(minutes * 60))
    {
        state.key = None;
        return true;
    }
    false
}

/// Forgets the key: saved passwords are unreadable until the master
/// password is typed again.
pub(crate) fn lock() {
    state().key = None;
}

fn derive(
    password: &str,
    salt: &[u8],
    memory: u32,
    passes: u32,
    lanes: u32,
) -> Result<Zeroizing<[u8; 32]>, String> {
    let params = Params::new(memory, passes, lanes, Some(32)).map_err(|e| e.to_string())?;
    let mut key = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), salt, key.as_mut())
        .map_err(|e| e.to_string())?;
    Ok(key)
}

fn seal(key: &[u8; 32], plain: &[u8]) -> Result<Sealed, String> {
    let cipher = ChaCha20Poly1305::new(Key::from_slice(key));
    let nonce = ChaCha20Poly1305::generate_nonce(&mut OsRng);
    let data = cipher
        .encrypt(&nonce, plain)
        .map_err(|_| "Encrypting failed.".to_owned())?;
    Ok(Sealed {
        nonce: B64.encode(nonce),
        data: B64.encode(data),
    })
}

fn open(key: &[u8; 32], sealed: &Sealed) -> Result<Zeroizing<Vec<u8>>, String> {
    let nonce = B64.decode(&sealed.nonce).map_err(|e| e.to_string())?;
    let data = B64.decode(&sealed.data).map_err(|e| e.to_string())?;
    if nonce.len() != 12 {
        return Err("A saved password is damaged.".into());
    }
    ChaCha20Poly1305::new(Key::from_slice(key))
        .decrypt(Nonce::from_slice(&nonce), data.as_slice())
        .map(Zeroizing::new)
        .map_err(|_| "A saved password is damaged or was sealed with another key.".into())
}

/// The key of a master password checked against the header.
fn key_for(password: &str, header: &Header) -> Result<Zeroizing<[u8; 32]>, String> {
    let salt = B64.decode(&header.salt).map_err(|e| e.to_string())?;
    let key = derive(password, &salt, header.memory, header.passes, header.lanes)?;
    match open(&key, &header.check) {
        Ok(plain) if plain.as_slice() == CHECK => Ok(key),
        _ => Err("That is not the master password.".into()),
    }
}

/// Opens the vault with the master password.
pub(crate) fn unlock(password: &str) -> Result<(), String> {
    let header = header().ok_or("No master password is set.")?;
    let key = key_for(password, &header)?;
    let mut state = state();
    state.key = Some(key);
    state.last_used = Some(Instant::now());
    Ok(())
}

/// Sets a master password and opens the vault with it. `moved` are the
/// passwords to keep in it from now on (those the secret store held).
pub(crate) fn enable(password: &str, moved: &[(String, Zeroizing<String>)]) -> Result<(), String> {
    if enabled() {
        return Err("A master password is already set.".into());
    }
    if password.chars().count() < MIN_LENGTH {
        return Err(format!("Use at least {MIN_LENGTH} characters."));
    }
    let mut salt = [0u8; 16];
    OsRng.fill_bytes(&mut salt);
    // OWASP's Argon2id floor: 19 MiB, two passes, one lane.
    let (memory, passes, lanes) = (19 * 1024, 2, 1);
    let key = derive(password, &salt, memory, passes, lanes)?;
    let mut sealed = BTreeMap::new();
    for (id, secret) in moved {
        sealed.insert(id.clone(), seal(&key, secret.as_bytes())?);
    }
    let header = Header {
        salt: B64.encode(salt),
        memory,
        passes,
        lanes,
        check: seal(&key, CHECK)?,
    };
    write(ENTRIES_KEY, Some(&sealed))?;
    write(HEADER_KEY, Some(&header))?;
    let mut state = state();
    state.key = Some(key);
    state.last_used = Some(Instant::now());
    Ok(())
}

/// Changes the master password, sealing every saved password again.
pub(crate) fn change(old: &str, new: &str) -> Result<(), String> {
    let header = header().ok_or("No master password is set.")?;
    let key = key_for(old, &header)?;
    if new.chars().count() < MIN_LENGTH {
        return Err(format!("Use at least {MIN_LENGTH} characters."));
    }
    let plain: Vec<(String, Zeroizing<String>)> = entries()
        .iter()
        .map(|(id, sealed)| {
            let bytes = open(&key, sealed)?;
            Ok((
                id.clone(),
                Zeroizing::new(String::from_utf8_lossy(&bytes).into_owned()),
            ))
        })
        .collect::<Result<_, String>>()?;
    // Cleared first so `enable` starts afresh; written back at once.
    write(HEADER_KEY, None::<&Header>)?;
    enable(new, &plain)
}

/// Removes the master password; returns the saved passwords so they can go
/// back to the secret store. The vault is emptied.
pub(crate) fn disable(password: &str) -> Result<Vec<(String, Zeroizing<String>)>, String> {
    let header = header().ok_or("No master password is set.")?;
    let key = key_for(password, &header)?;
    let plain = entries()
        .iter()
        .filter_map(|(id, sealed)| {
            let bytes = open(&key, sealed).ok()?;
            Some((
                id.clone(),
                Zeroizing::new(String::from_utf8_lossy(&bytes).into_owned()),
            ))
        })
        .collect();
    write(ENTRIES_KEY, None::<&BTreeMap<String, Sealed>>)?;
    write(HEADER_KEY, None::<&Header>)?;
    if let Ok(store) = store()
        && let Ok(store) = store.lock()
    {
        // The sealed entries leave no readable trace in the file.
        store.scrub();
    }
    lock();
    Ok(plain)
}

/// Removes the master password without it, for one that was forgotten:
/// the passwords sealed with it are lost.
pub(crate) fn reset() -> Result<(), String> {
    write(ENTRIES_KEY, None::<&BTreeMap<String, Sealed>>)?;
    write(HEADER_KEY, None::<&Header>)?;
    if let Ok(store) = store()
        && let Ok(store) = store.lock()
    {
        store.scrub();
    }
    lock();
    Ok(())
}

fn key() -> Result<Zeroizing<[u8; 32]>, String> {
    let mut state = state();
    state.last_used = Some(Instant::now());
    state.key.clone().ok_or_else(|| {
        "Mongster is locked: type the master password to use saved passwords.".into()
    })
}

pub(crate) fn save(id: &str, password: &str) -> Result<(), String> {
    let key = key()?;
    let mut all = entries();
    all.insert(id.to_owned(), seal(&key, password.as_bytes())?);
    write(ENTRIES_KEY, Some(&all))
}

pub(crate) fn load(id: &str) -> Result<Option<Zeroizing<String>>, String> {
    let all = entries();
    let Some(sealed) = all.get(id) else {
        return Ok(None);
    };
    let key = key()?;
    let bytes = open(&key, sealed)?;
    Ok(Some(Zeroizing::new(
        String::from_utf8_lossy(&bytes).into_owned(),
    )))
}

pub(crate) fn delete(id: &str) -> Result<(), String> {
    let mut all = entries();
    if all.remove(id).is_some() {
        write(ENTRIES_KEY, Some(&all))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seals_open_only_with_the_master_password() {
        attach(Arc::new(Mutex::new(Store::memory())));
        let moved = vec![("a".to_owned(), Zeroizing::new("first".to_owned()))];
        assert!(enable("short", &moved).is_err());
        enable("correct horse", &moved).unwrap();
        assert!(enabled() && unlocked());
        assert_eq!(load("a").unwrap().unwrap().as_str(), "first");
        save("b", "second").unwrap();
        // Nothing readable in the file.
        let raw = store()
            .unwrap()
            .lock()
            .unwrap()
            .setting(ENTRIES_KEY)
            .unwrap()
            .unwrap();
        assert!(!raw.contains("second") && !raw.contains("first"));
        lock();
        assert!(locked());
        assert!(load("b").is_err());
        assert!(unlock("wrong password").is_err());
        unlock("correct horse").unwrap();
        assert_eq!(load("b").unwrap().unwrap().as_str(), "second");
        change("correct horse", "battery staple").unwrap();
        lock();
        assert!(unlock("correct horse").is_err());
        unlock("battery staple").unwrap();
        assert_eq!(load("a").unwrap().unwrap().as_str(), "first");
        delete("a").unwrap();
        assert!(load("a").unwrap().is_none());
        let back = disable("battery staple").unwrap();
        assert_eq!(back.len(), 1);
        assert!(!enabled() && !unlocked());
    }
}
