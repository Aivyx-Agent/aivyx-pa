//! The X25519 transport key (A19 §2): the Noise static key, sealed at rest
//! under a subkey of the storage [`MasterKey`], exactly like the Ed25519
//! federation identity (`Identity::load_or_generate`).

use std::io::ErrorKind;
use std::path::Path;

use aivyx_crypto::{MasterKey, NONCE_LEN};
use snow::resolvers::{CryptoResolver, DefaultResolver};
use zeroize::Zeroize as _;

use crate::NetError;
use crate::card::fingerprint;
use crate::link::NOISE_PARAMS;

/// HKDF `info` for the transport-key wrapping subkey (versioned).
const KEY_WRAP_INFO: &[u8] = b"aivyx-federation-transport-key-v1";
/// AEAD additional data binding the sealed key to its purpose.
const KEY_WRAP_AAD: &[u8] = b"aivyx-federation-transport";
/// Sealed key file: `nonce(12) || ciphertext+tag(48)`.
const ENCRYPTED_KEY_LEN: usize = NONCE_LEN + 48;

/// This instance's X25519 static key for the Noise link.
///
/// `Debug` shows only the public key's fingerprint; the private half is
/// zeroed on drop.
pub struct TransportKey {
    private: [u8; 32],
    public: [u8; 32],
}

impl TransportKey {
    /// Generate a fresh random keypair.
    pub fn generate() -> Result<Self, NetError> {
        let params = NOISE_PARAMS
            .parse()
            .map_err(|e| NetError::Key(format!("noise params: {e}")))?;
        let mut kp = snow::Builder::new(params)
            .generate_keypair()
            .map_err(|e| NetError::Key(format!("generate keypair: {e}")))?;
        let private: Result<[u8; 32], _> = kp.private.as_slice().try_into();
        let public: Result<[u8; 32], _> = kp.public.as_slice().try_into();
        kp.private.zeroize();
        match (private, public) {
            (Ok(private), Ok(public)) => Ok(Self { private, public }),
            _ => Err(NetError::Key("generated key is not 32 bytes".into())),
        }
    }

    /// Rebuild from a private key, deriving the public half.
    fn from_private(private: [u8; 32]) -> Result<Self, NetError> {
        let mut dh = DefaultResolver
            .resolve_dh(&snow::params::DHChoice::Curve25519)
            .ok_or_else(|| NetError::Key("no X25519 implementation".into()))?;
        dh.set(&private);
        let public: [u8; 32] = dh
            .pubkey()
            .try_into()
            .map_err(|_| NetError::Key("derived public key is not 32 bytes".into()))?;
        Ok(Self { private, public })
    }

    /// Load the key sealed at `path`, or generate, seal and save one if the
    /// file does not exist. The file is `0o600`. A wrong master key, a
    /// tampered file or a file of the wrong size is an error, never a silent
    /// regeneration.
    pub fn load_or_generate(path: &Path, master: &MasterKey) -> Result<Self, NetError> {
        let subkey = master
            .derive_subkey(KEY_WRAP_INFO)
            .map_err(|e| NetError::Key(format!("derive transport wrap key: {e}")))?;

        let read = || match std::fs::read(path) {
            Ok(data) => Ok(Some(data)),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(NetError::Key(format!("read transport key: {e}"))),
        };
        let mut found = read()?;
        if found.is_none() {
            let key = Self::generate()?;
            match key.save_sealed(path, &subkey) {
                Ok(()) => return Ok(key),
                // Another process made one just now: that is the key.
                Err(e) if e.kind() == ErrorKind::AlreadyExists => found = read()?,
                Err(e) => return Err(NetError::Key(format!("write transport key: {e}"))),
            }
        }
        let data = found.ok_or_else(|| NetError::Key("the transport key is gone".into()))?;
        if data.len() != ENCRYPTED_KEY_LEN {
            return Err(NetError::Key(format!(
                "transport key file has unexpected size {} (expected {ENCRYPTED_KEY_LEN})",
                data.len()
            )));
        }
        let mut plaintext = subkey
            .open(&data[..NONCE_LEN], KEY_WRAP_AAD, &data[NONCE_LEN..])
            .map_err(|_| NetError::Key("transport key decryption failed".into()))?;
        let private: Result<[u8; 32], _> = plaintext.as_slice().try_into();
        plaintext.zeroize();
        let private = private.map_err(|_| NetError::Key("decrypted key is not 32 bytes".into()))?;
        Self::from_private(private)
    }

    fn save_sealed(&self, path: &Path, subkey: &aivyx_crypto::SubKey) -> std::io::Result<()> {
        let mut nonce = [0u8; NONCE_LEN];
        rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut nonce);
        let ciphertext = subkey
            .seal(&nonce, KEY_WRAP_AAD, &self.private)
            .map_err(|e| std::io::Error::other(format!("seal: {e}")))?;
        let mut data = Vec::with_capacity(ENCRYPTED_KEY_LEN);
        data.extend_from_slice(&nonce);
        data.extend_from_slice(&ciphertext);
        aivyx_federation::key_file::write_new(path, &data)
    }

    /// The X25519 public key.
    pub fn public(&self) -> [u8; 32] {
        self.public
    }

    /// The private key, for the Noise builder (and tests).
    pub(crate) fn private_bytes(&self) -> &[u8; 32] {
        &self.private
    }
}

impl std::fmt::Debug for TransportKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TransportKey")
            .field("public", &fingerprint(&self.public))
            .finish()
    }
}

impl Drop for TransportKey {
    fn drop(&mut self) {
        // `zeroize` uses volatile writes the optimiser cannot drop. Known
        // limit: snow's `Dh25519` keeps its own copy of the private key for
        // the life of each handshake/transport state, and does not zero it.
        self.private.zeroize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sealed_key_reloads_and_a_wrong_master_fails() {
        let dir = std::env::temp_dir().join(format!("fednet-{}", uuid::Uuid::new_v4()));
        let path = dir.join("transport.key");
        let m1 = aivyx_crypto::MasterKey::from_raw([1u8; 32]);
        let a = TransportKey::load_or_generate(&path, &m1).unwrap();
        let b = TransportKey::load_or_generate(&path, &m1).unwrap();
        assert_eq!(a.public(), b.public());
        let m2 = aivyx_crypto::MasterKey::from_raw([2u8; 32]);
        assert!(TransportKey::load_or_generate(&path, &m2).is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn debug_never_shows_the_private_key() {
        let k = TransportKey::generate().unwrap();
        assert!(!format!("{k:?}").contains(&hex::encode(k.private_bytes())));
    }

    /// The daemon and a `federation` command starting together must end up
    /// with the one key that is on disk, and leave nothing else there.
    #[test]
    fn starting_twice_at_once_gives_one_key() {
        for _ in 0..20 {
            let master = std::sync::Arc::new(aivyx_crypto::MasterKey::from_raw([7u8; 32]));
            let path = std::env::temp_dir().join(format!("fednet-{}", uuid::Uuid::new_v4())).join("transport.key");
            let start = std::sync::Arc::new(std::sync::Barrier::new(8));
            let keys: Vec<_> = (0..8)
                .map(|_| {
                    let (master, path, start) = (master.clone(), path.clone(), start.clone());
                    std::thread::spawn(move || {
                        start.wait();
                        TransportKey::load_or_generate(&path, &master).map(|k| k.public()).map_err(|e| e.to_string())
                    })
                })
                .collect();
            let keys: Vec<_> = keys.into_iter().map(|t| t.join().unwrap()).collect();
            let on_disk = TransportKey::load_or_generate(&path, &master).unwrap().public();
            for key in keys {
                assert_eq!(key, Ok(on_disk));
            }
            let dir = path.parent().unwrap();
            assert_eq!(std::fs::read_dir(dir).unwrap().count(), 1);
            std::fs::remove_dir_all(dir).ok();
        }
    }
}
