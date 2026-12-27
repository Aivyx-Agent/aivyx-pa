//! Chapter Keyring — the master passphrase in the OS credential store.
//!
//! Removes the plaintext-secret-at-rest weakness for **interactive / desktop**
//! use: instead of `AIVYX_PA_PASSPHRASE` in the environment or `[storage]
//! passphrase` in the TOML (both plaintext), the operator stores the master
//! passphrase once in the OS keyring (Secret Service on Linux, Keychain on
//! macOS, Credential Manager on Windows), and the daemon reads it from there at
//! startup.
//!
//! ## Scope + honesty
//!
//! This helps the case where a Secret Service / Keychain is actually reachable —
//! a desktop session or an interactive `aivyx-pa` run. The **headless systemd user
//! service under linger** (Chapter Anchor's "runs for days" install) has no
//! login session / Secret Service, so it keeps using the `0600 daemon.env`
//! file; the keyring is an *additional* source, not a replacement there. Every
//! operation is best-effort: an unavailable/locked keyring surfaces a clear
//! error and the caller falls back to the existing env / TOML / prompt sources.

use std::sync::Arc;

use keyring_core::{CredentialStore, Entry};
use secrecy::{ExposeSecret, SecretString};

/// Keyring service name (the application) and account (which secret).
const SERVICE: &str = "aivyx-pa";
const ACCOUNT_BASE: &str = "master-passphrase";

#[derive(Debug, thiserror::Error)]
pub enum KeyringError {
    /// The OS keyring could not be reached (no Secret Service running, locked
    /// keychain, no session bus, …). Callers treat this as "no keyring here"
    /// and fall back to other passphrase sources.
    #[error("OS keyring unavailable: {0}")]
    Unavailable(String),
}

/// The keyring of this system, with its own connection. Opened for each
/// operation: a kept connection would fail for good once the keyring program
/// restarts or the bus drops it.
fn system_store() -> keyring_core::Result<Arc<CredentialStore>> {
    #[cfg(target_os = "macos")]
    return Ok(apple_native_keyring_store::keychain::Store::new()?);
    #[cfg(windows)]
    return Ok(windows_native_keyring_store::Store::new()?);
    #[cfg(all(unix, not(target_os = "macos")))]
    return Ok(zbus_secret_service_keyring_store::Store::new()?);
}

/// Unit tests get an in-memory store; `tests/saved_passphrase.rs` uses a real one.
#[cfg(test)]
fn open_store() -> keyring_core::Result<Arc<CredentialStore>> {
    let _ = system_store; // not called by the unit tests
    Ok(keyring_core::mock::Store::new()?)
}
#[cfg(not(test))]
use system_store as open_store;

fn entry_for(paths: &aivyx_instance::InstancePaths) -> Result<Entry, KeyringError> {
    let account = paths.keyring_account(ACCOUNT_BASE);
    open_store()
        .and_then(|store| Entry::new_in_store(&store, SERVICE, &account))
        .map_err(|e| KeyringError::Unavailable(e.to_string()))
}

fn entry() -> Result<Entry, KeyringError> {
    let paths = aivyx_instance::InstancePaths::current()
        .map_err(|e| KeyringError::Unavailable(format!("failed to resolve instance: {}", e)))?;
    entry_for(&paths)
}

/// Store (or overwrite) the master passphrase in the OS keyring for a given instance.
pub fn store_for(paths: &aivyx_instance::InstancePaths, passphrase: &SecretString) -> Result<(), KeyringError> {
    entry_for(paths)?
        .set_password(passphrase.expose_secret())
        .map_err(|e| KeyringError::Unavailable(e.to_string()))
}

/// Store (or overwrite) the master passphrase in the OS keyring.
pub fn store(passphrase: &SecretString) -> Result<(), KeyringError> {
    entry()?
        .set_password(passphrase.expose_secret())
        .map_err(|e| KeyringError::Unavailable(e.to_string()))
}

/// Retrieve the stored passphrase for a given instance, or `None` if nothing is stored.
/// `Err` only on a genuine keyring failure (unavailable / locked), which lets the daemon
/// distinguish "no keyring / not set" (fall back) from a surprising fault.
pub fn retrieve_for(paths: &aivyx_instance::InstancePaths) -> Result<Option<SecretString>, KeyringError> {
    match entry_for(paths)?.get_password() {
        Ok(p) => Ok(Some(SecretString::from(p))),
        Err(keyring_core::Error::NoEntry) => Ok(None),
        Err(e) => Err(KeyringError::Unavailable(e.to_string())),
    }
}

/// Retrieve the stored passphrase, or `None` if nothing is stored. `Err` only
/// on a genuine keyring failure (unavailable / locked), which lets the daemon
/// distinguish "no keyring / not set" (fall back) from a surprising fault.
pub fn retrieve() -> Result<Option<SecretString>, KeyringError> {
    match entry()?.get_password() {
        Ok(p) => Ok(Some(SecretString::from(p))),
        Err(keyring_core::Error::NoEntry) => Ok(None),
        Err(e) => Err(KeyringError::Unavailable(e.to_string())),
    }
}

/// Remove the stored passphrase for a given instance. `Ok` even if there was nothing to remove.
pub fn clear_for(paths: &aivyx_instance::InstancePaths) -> Result<(), KeyringError> {
    match entry_for(paths)?.delete_credential() {
        Ok(()) => Ok(()),
        Err(keyring_core::Error::NoEntry) => Ok(()),
        Err(e) => Err(KeyringError::Unavailable(e.to_string())),
    }
}

/// Remove the stored passphrase. `Ok` even if there was nothing to remove.
pub fn clear() -> Result<(), KeyringError> {
    match entry()?.delete_credential() {
        Ok(()) => Ok(()),
        Err(keyring_core::Error::NoEntry) => Ok(()),
        Err(e) => Err(KeyringError::Unavailable(e.to_string())),
    }
}

/// Best-effort: is a passphrase currently stored for a given instance?
pub fn is_stored_for(paths: &aivyx_instance::InstancePaths) -> Result<bool, KeyringError> {
    Ok(retrieve_for(paths)?.is_some())
}

/// Best-effort: is a passphrase currently stored?
pub fn is_stored() -> Result<bool, KeyringError> {
    Ok(retrieve()?.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Every call opens a new in-memory store, so nothing is kept between calls:
    // these tests cover the error mapping. Saving and finding again on a real
    // keyring is `tests/saved_passphrase.rs`.
    #[test]
    fn retrieve_maps_missing_secret_to_none() {
        // A fresh (unset) entry: `NoEntry` must map to `Ok(None)`, never an Err.
        match retrieve() {
            Ok(None) => {}
            other => panic!("expected Ok(None) for an unset entry, got {other:?}"),
        }
        assert!(!is_stored().unwrap());
    }

    #[test]
    fn store_and_clear_do_not_error_against_the_backend() {
        // set_password succeeds…
        store(&SecretString::from("hunter2".to_string())).unwrap();
        // …and clear is idempotent (delete of a possibly-absent entry is Ok).
        clear().unwrap();
        clear().unwrap();
    }
}
