//! Seekable access to an encrypted `sear:0` archive.
//!
//! The trailer locates the encrypted index. The index gives file lengths in
//! insertion order, so their prefix sums are offsets into the plaintext
//! stream. Only the final step converts a plaintext offset to a disk offset
//! by accounting for the tag on each intervening chunk.

use crate::{
    builder::MAGIC_BYTES,
    crypto::{
        kdf,
        stream::{self, writer::ChunkSize},
        symmetric,
    },
    entry::Entry,
    error::{Error, ErrorKind},
    protos::{self, Footer, Header, Metadata, entry::Kind},
    uuid::Uuid,
};
use prost::Message;
use std::{
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};
use zeroize::Zeroizing;

/// Default limit on the encoded index and other metadata, in bytes.
/// A reader can opt into a larger index with [`Archive::with_metadata_limit`].
pub const DEFAULT_METADATA_LIMIT: usize = 16 * 1024 * 1024;

/// A seekable archive whose encrypted index has been read and validated.
///
/// Each chunk is authenticated before use. Opening the index does not verify
/// unrelated file contents. The `sear:0` header and footer are plaintext
/// framing outside the AEAD associated data. There is no archive signature.
pub struct Archive<R> {
    stream: Stream<R>,
    entries: Vec<protos::Entry>,
}

impl<R: Read + Seek> Archive<R> {
    /// Open an archive at offset zero with the [`DEFAULT_METADATA_LIMIT`].
    pub fn new(reader: R, key: &kdf::Key) -> Result<Self, Error> {
        Self::with_metadata_limit(reader, key, DEFAULT_METADATA_LIMIT)
    }

    /// Open an archive with a byte limit on the serialized metadata.
    ///
    /// Check the footer's length before reading any encrypted chunks. The
    /// decoded protobuf objects may occupy more memory than their encoding.
    pub fn with_metadata_limit(mut reader: R, key: &kdf::Key, limit: usize) -> Result<Self, Error> {
        // Both protobuf frames have a two-byte little-endian length. The
        // first length precedes its frame and the last follows its frame.
        reader.rewind()?;
        let mut magic = [0; MAGIC_BYTES.len()];
        reader.read_exact(&mut magic)?;
        if &magic != MAGIC_BYTES {
            return Err(ErrorKind::Parse.context("expected a sear:0 archive"));
        }
        let header_len = read_length(&mut reader)?;
        let header: Header = read_frame(&mut reader, header_len)?;
        let start = reader.stream_position()?;

        let trailer = reader.seek(SeekFrom::End(-2))?;
        let footer_len = read_length(&mut reader)?;
        let end = trailer
            .checked_sub(u64::from(footer_len))
            .filter(|&end| end > start)
            .ok_or_else(|| ErrorKind::Parse.context("overlapping archive frames"))?;
        reader.seek(SeekFrom::Start(end))?;
        let footer: Footer = read_frame(&mut reader, footer_len)?;
        if !footer.signature.is_empty()
            || !header.signing_key_fingerprint.is_empty()
            || !header.encryption_key_fingerprint.is_empty()
        {
            return Err(ErrorKind::Parse.context("unsupported signature or key fingerprint"));
        }

        // The builder pads the UUID with newlines for display. Only its
        // canonical, unpadded ASCII representation is the HKDF salt.
        let uuid = Uuid::parse_str(header.uuid.trim()).map_err(|_| ErrorKind::Parse)?;
        if uuid.get_version_num() != 4 || header.uuid != format!("\n{uuid}\n") {
            return Err(ErrorKind::Parse.context("invalid archive UUID"));
        }
        let mut stream = Stream::new(
            reader,
            key.derive_symmetric_key(uuid.to_string()),
            start,
            end - start,
            header.chunk_size,
        )?;

        // The index terminates the same plaintext stream as the files. The
        // preceding bytes must all be accounted for by the decoded entries.
        let len = footer.metadata_length;
        let files_len = stream
            .plain_len
            .checked_sub(len)
            .filter(|_| len != 0 && len <= limit as u64)
            .ok_or_else(|| ErrorKind::Parse.context("invalid or excessive metadata length"))?;
        let mut bytes = Zeroizing::new(Vec::new());
        bytes
            .try_reserve_exact(len as usize)
            .map_err(|e| ErrorKind::Overflow.context(e))?;
        stream.copy_range(files_len, len, &mut *bytes)?;
        let metadata =
            Metadata::decode(bytes.as_slice()).map_err(|e| ErrorKind::Parse.context(e))?;
        let entries = metadata
            .index
            .ok_or_else(|| ErrorKind::Parse.context("missing index"))?
            .entries;
        validate_index(&entries, files_len)?;
        Ok(Self { stream, entries })
    }

    /// Entries in archive order. Treat paths and link targets as data.
    pub fn entries(&self) -> &[protos::Entry] {
        &self.entries
    }

    /// Copy one regular file by its exact stored name, returning its length.
    ///
    /// Missing names, duplicate matches, and links are errors. The caller
    /// chooses the destination. A later read or authentication failure can
    /// leave a prefix of authenticated chunks in the destination.
    pub fn copy_file(&mut self, name: &str, output: impl Write) -> Result<u64, Error> {
        // The sum of all lengths was checked when the archive was opened.
        // Resolve the entire name before writing so duplicates are unambiguous.
        let mut offset = 0;
        let mut found = None;
        for entry in &self.entries {
            if entry.path == name {
                if found.is_some() {
                    return Err(ErrorKind::Path.context("ambiguous archive entry"));
                }
                found = Some((offset, entry));
            }
            offset += entry.length;
        }
        let (start, entry) = found.ok_or(ErrorKind::FileNotFound)?;
        if !matches!(entry.kind, Some(Kind::File(_))) {
            return Err(ErrorKind::Path.context("expected a regular file"));
        }
        self.stream.copy_range(start, entry.length, output)?;
        Ok(entry.length)
    }

    /// Return the underlying reader at its current position.
    pub fn into_inner(self) -> R {
        self.stream.reader
    }
}

/// Validate the member names and account for every byte before the index.
/// This bounds all prefix sums used by [`Archive::copy_file`].
fn validate_index(entries: &[protos::Entry], files_len: u64) -> Result<(), Error> {
    let mut total = 0_u64;
    for entry in entries {
        // Apply the builder's name grammar even to archives produced elsewhere.
        // A symlink target is opaque metadata and occupies no payload bytes.
        Entry::validate_path(Path::new(&entry.path))?;
        match &entry.kind {
            Some(Kind::File(_)) => (),
            Some(Kind::Link(link)) if link.symbolic && entry.length == 0 => (),
            _ => return Err(ErrorKind::Parse.context("invalid entry type or link length")),
        }
        total = total.checked_add(entry.length).ok_or(ErrorKind::Overflow)?;
    }
    if total != files_len {
        return Err(ErrorKind::Parse.context("index does not cover the file data"));
    }
    Ok(())
}

fn read_length(reader: &mut impl Read) -> Result<u16, Error> {
    let mut bytes = [0; 2];
    reader.read_exact(&mut bytes)?;
    Ok(u16::from_le_bytes(bytes))
}

fn read_frame<M: Message + Default>(reader: &mut impl Read, len: u16) -> Result<M, Error> {
    let mut bytes = vec![0; usize::from(len)];
    reader.read_exact(&mut bytes)?;
    M::decode(bytes.as_slice()).map_err(|e| ErrorKind::Parse.context(e))
}

/// Byte coordinates of the encrypted body. Each chunk adds one tag.
struct Stream<R> {
    reader: R,
    key: symmetric::Key,
    start: u64,
    chunk: u64,
    plain_len: u64,
}

const TAG: u64 = symmetric::TAG_SIZE as u64;

impl<R: Read + Seek> Stream<R> {
    fn new(
        reader: R,
        key: symmetric::Key,
        start: u64,
        encoded: u64,
        chunk: u64,
    ) -> Result<Self, Error> {
        // The wire value controls buffer sizes. Use only the sizes emitted
        // by the writer and require at least one ciphertext byte plus a tag.
        if chunk != ChunkSize::Kib1 as u64 && chunk != ChunkSize::Kib128 as u64 {
            return Err(ErrorKind::Parse.context("unsupported chunk size"));
        }
        let stride = chunk + TAG;
        // Subtracting one counts complete chunks *before* the last,
        // including when the last chunk is full. A final tag alone is invalid.
        let last = encoded.checked_sub(1).ok_or(ErrorKind::Parse)? / stride;
        if last > u64::from(u32::MAX) || encoded - last * stride <= TAG {
            return Err(ErrorKind::Parse.context("invalid encrypted stream length"));
        }
        let plain_len = encoded - (last + 1) * TAG;
        Ok(Self {
            reader,
            key,
            start,
            chunk,
            plain_len,
        })
    }

    /// Copy a validated plaintext interval, authenticating each covering
    /// chunk in full. No chunk outside this interval needs to be fetched.
    fn copy_range(&mut self, offset: u64, len: u64, mut output: impl Write) -> Result<(), Error> {
        if len == 0 {
            return Ok(());
        }

        // Chunk i starts at plaintext offset i*C and disk offset
        // start + i*(C + TAG). The first requested byte can lie inside it.
        // The full interval is bounded by the validated body length.
        let mut i = offset / self.chunk;
        let disk = self.start + i * (self.chunk + TAG);
        self.reader.seek(SeekFrom::Start(disk))?;
        let end = offset + len;
        let mut buffer = Zeroizing::new(Vec::with_capacity((self.chunk + TAG) as usize));
        while i * self.chunk < end {
            // The final bit belongs to the last chunk of the entire archive,
            // even if this request ends much earlier or exactly on a boundary.
            let base = i * self.chunk;
            let size = self.chunk.min(self.plain_len - base);
            let last = base + size == self.plain_len;
            buffer.resize((size + TAG) as usize, 0);
            self.reader.read_exact(&mut buffer)?;
            let counter = u32::try_from(i).map_err(|_| ErrorKind::Overflow)?;
            let nonce = stream::nonce(&[0; stream::NONCE_PREFIX_SIZE], counter, last);
            self.key
                .decrypt_in_place(&nonce, MAGIC_BYTES, &mut *buffer)?;

            // Intersect [offset, end) with this chunk, then translate that
            // intersection back to indices within the decrypted buffer.
            let lo = offset.saturating_sub(base);
            let hi = size.min(end - base);
            output.write_all(&buffer[lo as usize..hi as usize])?;
            i += 1;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_member_names_are_paths() {
        let mut link = protos::Entry {
            path: "dir/link".into(),
            kind: Some(Kind::Link(protos::entry::LinkEntry {
                symbolic: true,
                target: "../target".into(),
            })),
            ..Default::default()
        };
        validate_index(std::slice::from_ref(&link), 0).unwrap();

        link.path = "../target".into();
        let err = validate_index(&[link], 0).unwrap_err();
        assert_eq!(*err.kind(), ErrorKind::Path);
    }
}
