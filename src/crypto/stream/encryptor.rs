//! Segmented AEAD stream encryptor

use super::{NONCE_PREFIX_SIZE, nonce};
use crate::{crypto::symmetric, error::Error};
use aead::Buffer;

/// A STREAM encryptor with a 32-bit counter, generalized AEAD algorithms with
/// 96-bit nonces.
///
/// This corresponds to the ℰ stream encryptor object as defined in the paper
/// "Online Authenticated-Encryption and its Nonce-Reuse Misuse-Resistance".
///
/// <https://eprint.iacr.org/2015/189.pdf>
pub struct Encryptor {
    /// Encryption key
    key: symmetric::Key,

    /// Leading prefix of the STREAM nonce
    nonce_prefix: [u8; NONCE_PREFIX_SIZE],
}

impl Encryptor {
    /// Create a new STREAM encryptor, initialized with a given key and nonce.
    ///
    /// Use a different key for each archive, as [`crate::Builder`] does.
    pub fn new(key: symmetric::Key, nonce_prefix: [u8; NONCE_PREFIX_SIZE]) -> Self {
        Self { key, nonce_prefix }
    }

    /// Encrypt a message located at the given position in the stream in-place
    pub fn encrypt_in_place(
        &self,
        counter: u32,
        last_block: bool,
        associated_data: &[u8],
        buffer: &mut impl Buffer,
    ) -> Result<(), Error> {
        let nonce = nonce(&self.nonce_prefix, counter, last_block);
        self.key.encrypt_in_place(&nonce, associated_data, buffer)
    }
}
