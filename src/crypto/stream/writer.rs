//! Segmented AEAD STREAM writer

use crate::{
    crypto::{stream, symmetric},
    error::{Error, ErrorKind},
};
use std::io;

/// Valid chunk sizes
#[repr(usize)]
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, PartialOrd, Ord)]
pub enum ChunkSize {
    /// 1 kibibyte (1024 bytes)
    Kib1 = 1024,

    /// 128 kibibytes (131,072 bytes)
    #[default]
    Kib128 = 131_072,
}

/// Segmented AEAD STREAM writer
pub struct Writer<W: io::Write> {
    /// Additional associated data
    aad: Vec<u8>,

    /// Internal buffer to fill before writing a chunk
    buffer: Vec<u8>,

    /// Position within our internal buffer
    buffer_pos: usize,

    /// Chunk counter
    chunk_counter: u32,

    /// Size of chunks to write
    chunk_size: ChunkSize,

    /// STREAM encryptor
    encryptor: stream::Encryptor,

    /// Underlying I/O object to write to
    io: W,
}

impl<W: io::Write> Writer<W> {
    /// Create a STREAM writer with an archive-specific key. The salt is
    /// already used in key derivation by [`crate::Builder`]. It is retained
    /// in this interface for compatibility and has no effect on the nonce.
    pub fn new(
        io: W,
        key: symmetric::Key,
        _salt: &[u8],
        aad: impl Into<Vec<u8>>,
        chunk_size: ChunkSize,
    ) -> Self {
        // sear:0 derives a fresh key for each archive. The UUID has already
        // been used as the HKDF salt, so the nonce prefix starts at zero.
        let nonce_prefix = Default::default();

        // Reserve space for the tag. The first spare byte lets us look one
        // byte ahead before deciding whether a full chunk is the last one.
        let mut buffer = Vec::with_capacity(chunk_size as usize + symmetric::TAG_SIZE);
        buffer.resize(chunk_size as usize + 1, 0);

        Self {
            aad: aad.into(),
            buffer,
            buffer_pos: 0,
            chunk_counter: 0,
            chunk_size,
            encryptor: stream::Encryptor::new(key, nonce_prefix),
            io,
        }
    }

    /// Append plaintext from a reader, returning the number of bytes consumed.
    pub fn encrypt_reader(&mut self, mut reader: impl io::Read) -> Result<usize, Error> {
        let mut length = 0usize;
        loop {
            let count = match reader.read(&mut self.buffer[self.buffer_pos..]) {
                Ok(0) => return Ok(length),
                Ok(n) => n,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error.into()),
            };

            length = length.checked_add(count).ok_or(ErrorKind::Overflow)?;
            self.buffer_pos += count;

            // A reader can end exactly at a chunk boundary. Only a subsequent
            // byte proves we can seal the full chunk with the final bit clear.
            // Otherwise finish() will seal it with the final bit set.
            if self.buffer_pos > self.chunk_size as usize {
                self.encrypt_chunk()?;
            }
        }
    }

    /// Append a plaintext slice to the same stream as [`Self::encrypt_reader`].
    pub fn write_all(&mut self, data: impl AsRef<[u8]>) -> Result<usize, Error> {
        self.encrypt_reader(data.as_ref())
    }

    /// Encrypt and write out any remaining data in the internal buffer with
    /// the last block flag set and return the inner I/O object
    pub fn finish(mut self) -> Result<W, Error> {
        if self.chunk_counter == 0 && self.buffer_pos == 0 {
            // In this case nothing was ever written to the STREAM
            return Ok(self.io);
        }

        // We always lazily encrypt, so otherwise the buffer should never be empty
        assert_ne!(self.buffer_pos, 0, "unexpected empty buffer");

        // Otherwise encrypt the remaining data in the buffer as the last block
        self.buffer.truncate(self.buffer_pos);
        self.encryptor
            .encrypt_in_place(self.chunk_counter, true, &self.aad, &mut self.buffer)?;
        self.io.write_all(&self.buffer)?;

        Ok(self.io)
    }

    /// Seal a non-final chunk and retain the first byte of its successor.
    fn encrypt_chunk(&mut self) -> Result<(), Error> {
        let next_counter = self
            .chunk_counter
            .checked_add(1)
            .ok_or_else(|| ErrorKind::Crypto.context("STREAM chunk counter overflowed"))?;

        // The tag will occupy the lookahead byte's slot during encryption.
        let size = self.chunk_size as usize;
        let next_byte = self.buffer[size];
        self.buffer.truncate(size);
        self.encryptor
            .encrypt_in_place(self.chunk_counter, false, &self.aad, &mut self.buffer)?;
        self.io.write_all(&self.buffer)?;

        // Restore space for one more byte of lookahead on the next read.
        self.chunk_counter = next_counter;
        self.buffer.truncate(size + 1);
        self.buffer[0] = next_byte;
        self.buffer_pos = 1;
        Ok(())
    }
}
