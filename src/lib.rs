//! ![sear](https://raw.githubusercontent.com/iqlusioninc/sear/main/img/sear-logo.svg)
//!
//! Create encrypted archives with [`Builder`]. File data is streamed into
//! authenticated chunks. Calling [`Builder::finish`] appends the encrypted
//! index and writes the footer. The format is experimental and the crate
//! does not yet provide a reader or archive signatures.
//!
//! ```no_run
//! use sear::{Builder, Entry, KeyRing};
//! use std::fs::File;
//!
//! let mut keys = KeyRing::new();
//! keys.load_symmetric_key("encryption.key")?;
//! let key = keys.symmetric_key().expect("one key loaded");
//! let mut archive = Builder::new(File::create_new("example.sear")?, key, Default::default())?;
//! archive.append(Entry::for_file("example.txt")?, File::open("example.txt")?)?;
//! archive.finish()?;
//! # Ok::<(), sear::Error>(())
//! ```

#![doc(html_root_url = "https://docs.rs/sear/0.0.0")]
#![forbid(unsafe_code)]
#![warn(missing_docs, rust_2024_compatibility, unused_qualifications)]

pub mod error;

pub mod builder;
pub mod crypto;
pub mod entry;
pub mod keyring;
pub mod protos;
pub mod uuid;

pub use self::{builder::Builder, entry::Entry, error::Error, keyring::KeyRing};
