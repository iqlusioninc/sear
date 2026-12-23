//! Check sear:0 framing independently of the writer, using the public AEAD
//! implementations to authenticate each chunk and read the encrypted index.

use aead::{AeadInOut, KeyInit};
use aes_gcm::Aes256Gcm;
use chacha20poly1305::ChaCha20Poly1305;
use cryptouri::{
    Encodable,
    secret_key::{Algorithm, HkdfSha256Key},
};
use hkdf::Hkdf;
use prost::Message;
use sear::{
    Archive, Builder, Entry,
    crypto::{
        kdf::Key,
        stream::{Writer, writer::ChunkSize},
    },
    protos::{Footer, Header, Metadata},
};
use sha2::Sha256;
use std::io::{self, Cursor, Read, Seek, SeekFrom};

const IKM: [u8; 32] = [42; 32];
const CHUNK: usize = 1024;
const TAG: usize = 16;

fn root(algorithm: Algorithm) -> Key {
    let uri = HkdfSha256Key::new(&IKM, algorithm).unwrap().to_uri_string();
    Key::parse_uri(&uri).unwrap()
}

fn decrypt(body: &[u8], salt: &[u8], algorithm: Algorithm) -> Vec<u8> {
    let mut key = [0u8; 32];
    Hkdf::<Sha256>::new(Some(salt), &IKM)
        .expand(b"sear:0", &mut key)
        .unwrap();

    // The last ciphertext may be short or exactly full. Its position in the
    // stream determines the final bit independently of its length.
    let chunks = body.chunks(CHUNK + TAG);
    let last = chunks.len() - 1;
    let mut plaintext = Vec::new();
    for (i, chunk) in chunks.enumerate() {
        let mut nonce = [0u8; 12];
        nonce[7] = u8::from(i == last);
        nonce[8..].copy_from_slice(&u32::try_from(i).unwrap().to_le_bytes());
        let mut data = chunk.to_vec();
        match algorithm {
            Algorithm::Aes256Gcm => Aes256Gcm::new((&key).into()).decrypt_in_place(
                (&nonce).into(),
                b"sear:0",
                &mut data,
            ),
            Algorithm::ChaCha20Poly1305 => ChaCha20Poly1305::new((&key).into()).decrypt_in_place(
                (&nonce).into(),
                b"sear:0",
                &mut data,
            ),
            _ => unreachable!(),
        }
        .unwrap();
        plaintext.extend_from_slice(&data);
    }
    plaintext
}

#[test]
fn archive_contains_one_stream_and_an_encrypted_index() {
    for algorithm in [Algorithm::Aes256Gcm, Algorithm::ChaCha20Poly1305] {
        let mut archive = Vec::new();
        let mut builder = Builder::new(&mut archive, &root(algorithm), ChunkSize::Kib1).unwrap();
        let first = vec![0x55; 2 * CHUNK - 2];
        let mut entry = Entry::for_file("tests/fixtures/files/foo.txt").unwrap();
        entry.length = 0;
        builder.append(entry, first.as_slice()).unwrap();

        // Use the same on-disk bytes for the known length and the payload,
        // including any line ending conversion performed by Git.
        let path = "tests/fixtures/files/bar.txt";
        let second = std::fs::read(path).unwrap();
        let entry = Entry::for_file(path).unwrap();
        builder.append(entry, second.as_slice()).unwrap();
        builder.finish().unwrap();

        // Both lengths exclude their own two-byte little-endian fields.
        assert_eq!(&archive[..6], b"sear:0");
        let start = 8 + usize::from(u16::from_le_bytes(archive[6..8].try_into().unwrap()));
        let end = archive.len() - 2;
        let offset = end - usize::from(u16::from_le_bytes(archive[end..].try_into().unwrap()));
        let header = Header::decode(&archive[8..start]).unwrap();
        let footer = Footer::decode(&archive[offset..end]).unwrap();
        assert_eq!(header.chunk_size, CHUNK as u64);
        assert!(footer.signature.is_empty());

        // Only the unpadded UUID is used as salt. Check that file two starts
        // inside the preceding chunk and that the index follows it directly.
        let uuid = header.uuid.trim();
        assert_eq!(header.uuid, format!("\n{uuid}\n"));
        assert_eq!(
            sear::uuid::Uuid::parse_str(uuid).unwrap().get_version_num(),
            4
        );
        let plain = decrypt(&archive[start..offset], uuid.as_bytes(), algorithm);
        let (files, metadata) = plain.split_at(plain.len() - footer.metadata_length as usize);
        assert_eq!(&files[..first.len()], first);
        assert_eq!(&files[first.len()..], second);
        let index = Metadata::decode(metadata).unwrap().index.unwrap();
        assert_eq!(index.entries.len(), 2);
        assert_eq!(index.entries[0].path, "tests/fixtures/files/foo.txt");
        assert_eq!(index.entries[0].length, first.len() as u64);
        assert_eq!(index.entries[1].path, path);
        assert_eq!(index.entries[1].length, second.len() as u64);
    }
}

#[test]
fn full_final_chunk_survives_eof_and_empty_writes() {
    let alg = Algorithm::Aes256Gcm;
    let key = root(alg).derive_symmetric_key(b"salt");
    let mut writer = Writer::new(Vec::new(), key, b"salt", b"sear:0", ChunkSize::Kib1);
    let data = vec![7; CHUNK * 2];
    assert_eq!(writer.encrypt_reader(data.as_slice()).unwrap(), data.len());
    assert_eq!(writer.write_all([]).unwrap(), 0);
    assert_eq!(writer.encrypt_reader(io::empty()).unwrap(), 0);
    let body = writer.finish().unwrap();
    assert_eq!(body.len(), 2 * (CHUNK + TAG));
    assert_eq!(decrypt(&body, b"salt", alg), data);
}

#[test]
fn require_an_archive_cipher_in_the_key_uri() {
    for algorithm in [Algorithm::Ed25519, Algorithm::Aes128Gcm] {
        let uri = HkdfSha256Key::new(&IKM, algorithm).unwrap().to_uri_string();
        assert!(Key::parse_uri(&uri).is_err());
    }
    let uri = HkdfSha256Key::try_from(&IKM[..]).unwrap().to_uri_string();
    assert!(Key::parse_uri(&uri).is_err());
}

#[test]
fn archive_names_are_relative_and_unambiguous() {
    use std::path::Path;

    for name in [
        "",
        "/",
        "/absolute",
        ".",
        "..",
        "./file",
        "dir/..",
        "../file",
        "dir/../file",
        "dir/./file",
        "dir//file",
        "dir/",
        "C:/file",
        r"dir\file",
        r"\\host\share",
        "a\0b",
    ] {
        assert!(Entry::validate_path(Path::new(name)).is_err(), "{name:?}");
    }
    for name in ["file", "sub/.config", "one/two/three", "a..b"] {
        assert_eq!(Entry::validate_path(Path::new(name)).unwrap(), name);
    }
}

#[test]
fn invalid_name_is_rejected_before_consuming_input() {
    let key = root(Algorithm::ChaCha20Poly1305);
    let mut archive = Vec::new();
    let mut builder = Builder::new(&mut archive, &key, ChunkSize::Kib1).unwrap();
    let mut entry = Entry::for_file("tests/fixtures/files/foo.txt").unwrap();
    entry.path = "../invalid".into();
    let mut input = io::Cursor::new(b"data");
    let err = builder.append(entry, &mut input).unwrap_err();
    assert_eq!(*err.kind(), sear::error::ErrorKind::Path);
    assert_eq!(input.position(), 0);
}

fn archive_bytes(algorithm: Algorithm, files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut data = Vec::new();
    let mut builder = Builder::new(&mut data, &root(algorithm), ChunkSize::Kib1).unwrap();
    let template = Entry::for_file("tests/fixtures/files/foo.txt").unwrap();
    for &(name, bytes) in files {
        let mut entry = template.clone();
        entry.path = name.into();
        entry.length = bytes.len() as u64;
        builder.append(entry, bytes).unwrap();
    }
    builder.finish().unwrap();
    data
}

/// Count bytes delivered by the input independently of seek position.
struct Meter<'a> {
    cursor: Cursor<&'a [u8]>,
    bytes: usize,
}

impl Read for Meter<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.cursor.read(buf)?;
        self.bytes += n;
        Ok(n)
    }
}

impl Seek for Meter<'_> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.cursor.seek(pos)
    }
}

#[test]
fn selected_file_fetches_only_its_two_chunks_and_the_index() {
    for algorithm in [Algorithm::Aes256Gcm, Algorithm::ChaCha20Poly1305] {
        // Span exactly 15 full data chunks. The four-byte file straddles
        // the boundary between chunks 5 and 6. Metadata starts at chunk 15.
        let bytes = archive_bytes(
            algorithm,
            &[
                ("before", &vec![1; 6 * CHUNK - 2]),
                ("wanted", b"data"),
                ("after", &vec![2; 9 * CHUNK - 2]),
            ],
        );
        let input = Meter {
            cursor: Cursor::new(&bytes),
            bytes: 0,
        };
        let mut archive = Archive::new(input, &root(algorithm)).unwrap();
        assert_eq!(archive.entries().len(), 3);
        let mut file = Vec::new();
        assert_eq!(archive.copy_file("wanted", &mut file).unwrap(), 4);
        assert_eq!(file, b"data");
        assert_eq!(archive.into_inner().bytes, bytes.len() - 13 * (CHUNK + TAG));
    }
}

#[test]
fn repeated_reads_empty_entries_and_multichunk_index() {
    let algorithm = Algorithm::ChaCha20Poly1305;
    let key = root(algorithm);
    let writer = Builder::new(Vec::new(), &key, ChunkSize::Kib1).unwrap();
    assert!(writer.finish_with_metadata_limit(0).is_err());

    let empty = archive_bytes(algorithm, &[]);
    assert!(
        Archive::new(Cursor::new(empty), &key)
            .unwrap()
            .entries()
            .is_empty()
    );

    let long_name = "a".repeat(CHUNK * 2);
    let data = vec![0x55; CHUNK * 3 + 1];
    let bytes = archive_bytes(
        algorithm,
        &[
            ("first", &data),
            (&long_name, b"abc"),
            ("empty", b""),
            ("duplicate", b"1"),
            ("duplicate", b"2"),
        ],
    );
    assert!(Archive::with_metadata_limit(Cursor::new(&bytes), &key, CHUNK).is_err());
    let mut archive = Archive::new(Cursor::new(bytes), &key).unwrap();
    let mut output = Vec::new();
    assert!(archive.copy_file("unknown", &mut output).is_err());
    assert!(archive.copy_file("duplicate", &mut output).is_err());
    assert_eq!(archive.copy_file("empty", &mut output).unwrap(), 0);
    assert!(output.is_empty());
    archive.copy_file(&long_name, &mut output).unwrap();
    assert_eq!(output, b"abc");
    output.clear();
    archive.copy_file("first", &mut output).unwrap();
    assert_eq!(output, data);
}

#[test]
fn reject_bad_framing_and_authenticate_before_output() {
    let algorithm = Algorithm::Aes256Gcm;
    let key = root(algorithm);
    let bytes = archive_bytes(algorithm, &[("file", &vec![7; CHUNK * 2])]);
    let start = 8 + usize::from(u16::from_le_bytes([bytes[6], bytes[7]]));
    let end = bytes.len() - 2;
    let footer = end - usize::from(u16::from_le_bytes([bytes[end], bytes[end + 1]]));
    for n in [0, 6, 7, start, footer, end, end + 1] {
        assert!(Archive::new(Cursor::new(&bytes[..n]), &key).is_err());
    }
    for i in [0, 7, footer - 1, end + 1] {
        let mut bad = bytes.clone();
        bad[i] ^= 0x80;
        assert!(Archive::new(Cursor::new(bad), &key).is_err());
    }

    // The index occupies its own chunk. Corruption of a file chunk is
    // detected when that file is requested, before any of its bytes escape.
    let mut bad = bytes;
    bad[start] ^= 1;
    let mut archive = Archive::new(Cursor::new(bad), &key).unwrap();
    let mut out = Vec::new();
    let error = archive.copy_file("file", &mut out).unwrap_err();
    assert_eq!(*error.kind(), sear::error::ErrorKind::Crypto);
    assert!(out.is_empty());
}

#[test]
fn index_and_file_share_a_full_final_chunk() {
    let algorithm = Algorithm::Aes256Gcm;
    // Choose two lengths with the same protobuf varint width. Subtracting
    // the measured metadata length then puts the archive exactly on a
    // chunk boundary without changing the encoded size of the index.
    let sample = archive_bytes(algorithm, &[("file", &[0; 2 * CHUNK])]);
    let end = sample.len() - 2;
    let footer = end - usize::from(u16::from_le_bytes([sample[end], sample[end + 1]]));
    let metadata_len = Footer::decode(&sample[footer..end])
        .unwrap()
        .metadata_length as usize;
    let expected = vec![42; 2 * CHUNK - metadata_len];
    let bytes = archive_bytes(algorithm, &[("file", &expected)]);
    let start = 8 + usize::from(u16::from_le_bytes([bytes[6], bytes[7]]));
    let end = bytes.len() - 2;
    let footer = end - usize::from(u16::from_le_bytes([bytes[end], bytes[end + 1]]));
    assert_eq!(footer - start, 2 * (CHUNK + TAG));
    let mut archive = Archive::new(Cursor::new(bytes), &root(algorithm)).unwrap();
    let mut file = Vec::new();
    archive.copy_file("file", &mut file).unwrap();
    assert_eq!(file, expected);
}
