//! Key ring for encryption, signing, and verification keys

use crate::{
    crypto::kdf,
    error::{Error, ErrorKind},
};
use std::{fs, io, path::Path};
use zeroize::Zeroizing;

/// Key ring
#[derive(Debug, Default)]
pub struct KeyRing {
    symmetric_keys: Vec<kdf::Key>,
}

impl KeyRing {
    /// Create an empty keyring
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a symmetric key to the keyring
    pub fn add_symmetric_key(&mut self, key: kdf::Key) {
        self.symmetric_keys.push(key);
    }

    /// Load a symmetric key stored on disk in CryptoURI format
    pub fn load_symmetric_key(&mut self, path: impl AsRef<Path>) -> Result<(), Error> {
        let path = path.as_ref();

        let key_uri = Zeroizing::new(fs::read_to_string(path).map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                ErrorKind::FileNotFound.context(path.display().to_string())
            } else {
                Error::from(e)
            }
        })?);

        let symmetric_key = kdf::Key::parse_uri(&key_uri).map_err(|e| {
            ErrorKind::Parse.context(format!("error loading key from {}: {e}", path.display()))
        })?;

        self.add_symmetric_key(symmetric_key);
        Ok(())
    }

    /// Return the encryption key only when the selection is unambiguous.
    pub fn symmetric_key(&self) -> Option<&kdf::Key> {
        match self.symmetric_keys.as_slice() {
            [key] => Some(key),
            _ => None,
        }
    }
}
