//! Segmented AEAD streams

pub mod encryptor;
pub mod writer;

pub use self::{encryptor::Encryptor, writer::Writer};

use super::symmetric::NONCE_SIZE;

/// The last four nonce bytes carry the little-endian chunk counter.
pub(crate) const NONCE_PREFIX_SIZE: usize = NONCE_SIZE - 4;

/// Encode the position in the sear STREAM construction. The low bit of the
/// last prefix byte distinguishes the last chunk, even when it is full.
/// Both directions must use exactly the same nonce for a given position.
pub(crate) fn nonce(
    prefix: &[u8; NONCE_PREFIX_SIZE],
    counter: u32,
    last: bool,
) -> [u8; NONCE_SIZE] {
    let mut nonce = [0; NONCE_SIZE];
    nonce[..NONCE_PREFIX_SIZE].copy_from_slice(prefix);
    nonce[NONCE_PREFIX_SIZE - 1] = (prefix[NONCE_PREFIX_SIZE - 1] & !1) | u8::from(last);
    nonce[NONCE_PREFIX_SIZE..].copy_from_slice(&counter.to_le_bytes());
    nonce
}
