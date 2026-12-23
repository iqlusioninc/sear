//! `sear` library error types

use core::fmt::{self, Display};
use std::{error, io};
use thiserror::Error;

/// Kinds of errors
#[derive(Copy, Clone, Debug, Eq, Error, PartialEq)]
pub enum ErrorKind {
    /// Invalid argument or other parameter
    #[error("invalid argument")]
    Argument,

    /// Error occurred while building an archive
    #[error("couldn't make archive")]
    Builder,

    /// Failure in a cryptographic primitive
    #[error("crypto failure")]
    Crypto,

    /// File not found at the provided path
    #[error("file not found")]
    FileNotFound,

    /// Input/output error
    #[error("I/O error")]
    Io,

    /// Value overflow error
    #[error("value overflowed")]
    Overflow,

    /// Error parsing data
    #[error("parse error")]
    Parse,

    /// Invalid paths
    #[error("path error")]
    Path,
}

impl ErrorKind {
    /// Attach the cause without erasing the category of the error.
    pub fn context(self, source: impl Into<Box<dyn error::Error + Send + Sync>>) -> Error {
        Error {
            kind: self,
            source: Some(source.into()),
        }
    }
}

/// An archive error and its optional underlying cause.
#[derive(Debug)]
pub struct Error {
    kind: ErrorKind,
    source: Option<Box<dyn error::Error + Send + Sync>>,
}

impl Error {
    /// Category of this error.
    pub fn kind(&self) -> &ErrorKind {
        &self.kind
    }
}

impl Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.kind.fmt(f)?;
        if let Some(source) = &self.source {
            write!(f, ": {source}")?;
        }
        Ok(())
    }
}

impl From<ErrorKind> for Error {
    fn from(kind: ErrorKind) -> Self {
        Self { kind, source: None }
    }
}

impl error::Error for Error {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        self.source
            .as_deref()
            .map(|source| source as &dyn error::Error)
    }
}

impl From<cryptouri::Error> for Error {
    fn from(err: cryptouri::Error) -> Error {
        ErrorKind::Parse.context(err)
    }
}

impl From<io::Error> for Error {
    fn from(err: io::Error) -> Self {
        ErrorKind::Io.context(err)
    }
}

impl From<mime::FromStrError> for Error {
    fn from(err: mime::FromStrError) -> Self {
        ErrorKind::Parse.context(err)
    }
}

impl From<prost::EncodeError> for Error {
    fn from(err: prost::EncodeError) -> Self {
        ErrorKind::Builder.context(err)
    }
}
