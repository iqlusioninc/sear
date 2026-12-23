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
    Builder, Entry,
    crypto::{
        kdf::Key,
        stream::{Writer, writer::ChunkSize},
    },
    protos::{Footer, Header, Metadata},
};
use sha2::Sha256;
use std::io;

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
