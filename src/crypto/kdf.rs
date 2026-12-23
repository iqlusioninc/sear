//! Key derivation functionality

use super::symmetric;
use crate::{
    builder::MAGIC_BYTES,
    error::{Error, ErrorKind},
};
use aead::KeyInit;
use aes_gcm::Aes256Gcm;
use chacha20poly1305::ChaCha20Poly1305;
use cryptouri::{
    CryptoUri,
    secret_key::{Algorithm, HkdfSha256Key},
};
use hkdf::Hkdf;
use sha2::Sha256;
use std::fmt::{self, Debug};
use zeroize::Zeroizing;

/// Key derivation algorithm configured with input key material
// TODO(tarcieri): support for other KDFs besides HKDF-SHA-256?
pub struct Key(HkdfSha256Key);

impl Key {
    /// Parse a CryptoURI v0.5 HKDF key with an explicit archive cipher.
    pub fn parse_uri(key_str: &str) -> Result<Self, Error> {
        // Key files can end in a line break. Keep parser diagnostics out of
        // error messages because the input contains secret key material.
        let uri = CryptoUri::parse_uri(key_str.trim_end_matches(['\r', '\n']))
            .map_err(|_| ErrorKind::Parse.context("invalid CryptoURI"))?;
        let key = uri
            .secret_key()
            .and_then(|key| key.hkdfsha256_key())
            .ok_or_else(|| ErrorKind::Parse.context("expected an HKDF-SHA-256 secret key"))?;

        match key.derived_alg() {
            Some(Algorithm::Aes256Gcm | Algorithm::ChaCha20Poly1305) => Ok(Self(key.clone())),
            _ => Err(ErrorKind::Parse
                .context("key type must be hkdfsha256+aes256gcm or hkdfsha256+chacha20poly1305")),
        }
    }

    /// Derive a symmetric key using HKDF
    pub fn derive_symmetric_key(&self, salt: impl AsRef<[u8]>) -> symmetric::Key {
        // The sear:0 salt is the 36-byte UUID string without the newlines
        // used to display it in the header. Both ciphers need 32 bytes of
        // output from HKDF-Expand with the archive magic as info (RFC 5869).
        let mut derived_key = Zeroizing::new([0u8; 32]);
        Hkdf::<Sha256>::new(Some(salt.as_ref()), self.0.as_ref())
            .expand(MAGIC_BYTES, &mut *derived_key)
            .expect("32 bytes fit in one SHA-256 output block");

        match self.0.derived_alg() {
            Some(Algorithm::Aes256Gcm) => {
                symmetric::Key::Aes256Gcm(Box::new(Aes256Gcm::new((&*derived_key).into())))
            }
            Some(Algorithm::ChaCha20Poly1305) => symmetric::Key::ChaCha20Poly1305(Box::new(
                ChaCha20Poly1305::new((&*derived_key).into()),
            )),
            _ => unreachable!(), // Checked above in `Key::parse_uri`
        }
    }
}

impl Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> Result<(), fmt::Error> {
        f.debug_struct("kdf::Key")
            .field("derived_alg", &self.0.derived_alg())
            .finish_non_exhaustive()
    }
}
