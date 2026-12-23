![sear](https://raw.githubusercontent.com/iqlusioninc/sear/main/img/sear-logo.svg)

[![Crate][crate-img]][crate-link]
[![Docs][docs-img]][docs-link]
[![Apache 2.0 License][license-image]][license-link]
![MSRV][msrv-image]
[![Safety Dance][safety-image]][safety-link]
[![Build Status][build-image]][build-link]

`sear` is a Rust library and command-line tool for encrypted archives.
It streams file contents into encrypted chunks and stores an encrypted
index at the end. You can list the archive or read a single file without
processing the other files in full.

**Experimental.** Keep the originals. The `sear:0` format is unstable.
Archive signatures and an HTTP client are still design goals.

## Try it

Install from a checkout with `cargo install --locked --path .` using
[Rust 1.88 or newer][Install Rust]. The build compiles the [Protocol Buffers]
schemas in Rust and needs no external `protoc`.

In a fresh directory, generate a private key, archive two files, and
recover one by its stored name.

```sh
printf 'first\n' > first.txt
printf 'second\n' > second.txt
sear -g -K archive.key
sear -K archive.key -cf sample.sear first.txt second.txt
sear -K archive.key -tf sample.sear
sear -K archive.key -xOf sample.sear second.txt > recovered.txt
cmp second.txt recovered.txt
```

Creation opens `-C` (default `.`) as a directory handle. The key (`-K`) and
archive (`-f`) are separate paths chosen by the caller. With `-v`, sear
prints each input's name and size to stderr. It replaces a regular output
file only after writing the complete archive.

Listing reads the index and escapes control characters in names. Use `-tv`
to include sizes in bytes. Extraction requires `-xO` and one exact, unique
regular file name. It writes binary data to stdout and never follows stored
links or creates paths from the archive. Check the exit status before using
the output. A later read failure can leave a partial file.

### Archive paths

Use unique relative names such as `etc/hosts`. To archive `/etc/hosts`,
pass `-C / etc/hosts`. Each name uses UTF-8 and forward slashes. Empty
components, `.`, `..`, backslashes, colons, and NUL are rejected on both
creation and reading. These rules apply to member names. A stored symlink
target is opaque metadata.

The CLI uses [cap-std](https://docs.rs/cap-std/) to open each directory
component without following symlinks. A final symlink stores its literal
target as metadata. For regular files, sear inspects and reads the same
open handle. It excludes the key and output by file identity, including
hard links to either one.

Choose a trusted input directory. Other hard links and mounted filesystems
inside it are part of the readable tree. Directory handles do not freeze
file contents. Treat stored names, link targets, modes, and ownership as
data. Do not use an archive name as an ambient filesystem path.

Run `cargo test --locked --all-features` to exercise the CLI and library.
Use `cargo test --locked --no-default-features` for just the library.

## Encryption keys

The key file holds one [CryptoURI] containing 32 bytes of HKDF-SHA-256
input key material. The prefix selects the cipher for the entire archive.
Key generation uses the operating system's random source and defaults to
ChaCha20-Poly1305. Use `sear -g -K archive.key --cipher aes256gcm` for
AES-256-GCM. Generation refuses to overwrite an existing key.

| Prefix | Cipher |
| --- | --- |
| `crypto:sec:key:hkdfsha256+aes256gcm:` | AES-256-GCM |
| `crypto:sec:key:hkdfsha256+chacha20poly1305:` | ChaCha20-Poly1305 |

CryptoURI 0.5 uses Bech32m. Keys encoded by CryptoURI 0.4 need to be
re-encoded with the same key bytes and algorithm. The checksum is part of
the encoding. Keep the key file private and out of the archive.

## File format

1. The writer emits `sear:0`, a little-endian 16-bit header length, and a
   plaintext [header](protos/header.proto) containing the archive UUID and
   plaintext chunk size.
2. It concatenates file contents in argument order and appends the encoded
   [metadata](protos/metadata.proto). The metadata includes the creation
   time and an ordered [index of entries](protos/entry.proto). Symbolic
   links record their targets in the index and contribute no file bytes.
3. The writer encrypts this stream in chunks. Each full chunk holds 128 KiB
   of plaintext by default, followed by a 16-byte authentication tag. A
   single chunk can contain parts of several files.
4. A plaintext [footer](protos/footer.proto) records the length of the
   encrypted metadata's plaintext. A little-endian 16-bit footer length
   ends the archive.

The writer uses the UUID string as the [HKDF] salt and `sear:0` as the
HKDF info to derive a per-archive key. Each chunk has its own nonce
containing its position and a final-chunk bit. The associated data is
`sear:0`. The header and footer are outside the encrypted stream, and
the fingerprint and signature fields are currently empty.

The Rust `Archive` reader accepts any `Read + Seek` source. It locates the
footer from the last two bytes and authenticates the chunks containing the
index. `copy_file` sums the lengths of preceding entries to find the first
byte of a file. It reads and authenticates each chunk that overlaps the
file before copying the requested bytes. Files can share a chunk.

This checks only the chunks read. The plaintext header and footer are
outside the authenticated data. Anyone with the archive key can read or
create archives. There is no sender authentication or rollback protection.

The CLI limits encoded metadata to 16 MiB on both creation and reading.
For a different budget, use `Archive::with_metadata_limit` and
`Builder::finish_with_metadata_limit`. This limit applies to the index and
other metadata, independently of file sizes.

## Code of Conduct

We abide by the [Contributor Covenant][cc] and ask that you do as well.

For more information, please see [CODE_OF_CONDUCT.md].

## License

Copyright © 2019-2020 iqlusion

Licensed under the Apache License, Version 2.0 (the "License");
you may not use this file except in compliance with the License.
You may obtain a copy of the License at

    https://www.apache.org/licenses/LICENSE-2.0

Unless required by applicable law or agreed to in writing, software
distributed under the License is distributed on an "AS IS" BASIS,
WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
See the License for the specific language governing permissions and
limitations under the License.

## Contribution

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in the work by you shall be dual licensed as above,
without any additional terms or conditions.

[//]: # (badges)

[crate-img]: https://img.shields.io/crates/v/sear.svg
[crate-link]: https://crates.io/crates/sear
[docs-img]: https://docs.rs/sear/badge.svg
[docs-link]: https://docs.rs/sear/
[license-image]: https://img.shields.io/badge/license-Apache2.0-blue.svg
[license-link]: https://github.com/iqlusioninc/sear/blob/main/LICENSE
[msrv-image]: https://img.shields.io/badge/rustc-1.88+-blue.svg
[safety-image]: https://img.shields.io/badge/unsafe-forbidden-success.svg
[safety-link]: https://github.com/rust-secure-code/safety-dance/
[build-image]: https://github.com/iqlusioninc/sear/actions/workflows/rust.yml/badge.svg?branch=main&event=push
[build-link]: https://github.com/iqlusioninc/sear/actions/workflows/rust.yml

[//]: # (general links)

[Install Rust]: https://www.rust-lang.org/en-US/install.html
[HKDF]: https://www.rfc-editor.org/rfc/rfc5869.html
[Protocol Buffers]: https://developers.google.com/protocol-buffers/
[CryptoURI]: https://github.com/cryptouri/cryptouri-spec/blob/main/cryptouri.md
[cc]: https://contributor-covenant.org
[CODE_OF_CONDUCT.md]: https://github.com/iqlusioninc/sear/blob/main/CODE_OF_CONDUCT.md
