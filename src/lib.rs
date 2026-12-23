//! ![sear](https://raw.githubusercontent.com/iqlusioninc/sear/main/img/sear-logo.svg)
//!
//! Create an encrypted archive with [`Builder`], then open its encrypted
//! index with [`Archive`]. Extracting one file reads just the chunks that
//! intersect it. The experimental format does not support signatures.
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
//!
//! let mut archive = sear::Archive::new(File::open("example.sear")?, key)?;
//! archive.copy_file("example.txt", std::io::stdout().lock())?;
//! # Ok::<(), sear::Error>(())
//! ```

#![doc(html_root_url = "https://docs.rs/sear/0.0.0")]
#![forbid(unsafe_code)]
#![warn(missing_docs, rust_2024_compatibility, unused_qualifications)]

pub mod error;

pub mod archive;
pub mod builder;
pub mod crypto;
pub mod entry;
pub mod keyring;
pub mod protos;
pub mod uuid;

pub use self::{archive::Archive, builder::Builder, entry::Entry, error::Error, keyring::KeyRing};
