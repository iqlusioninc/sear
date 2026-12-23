//! Argument parsing and archive creation.

use crate::input::Inputs;
use cap_std::{
    ambient_authority,
    fs::{Dir, Metadata},
};
use clap::Parser;
use sear::{Builder, KeyRing};
use std::{
    collections::HashSet,
    error::Error,
    fs::{self, File},
    io,
    path::{self, Path, PathBuf},
};
use tempfile::NamedTempFile;

/// Create an encrypted archive from the listed files.
#[derive(Parser)]
pub struct SearCmd {
    /// Create a new .sear archive
    #[arg(short = 'c', long, required = true)]
    create: bool,

    /// Write the archive to this path
    #[arg(short = 'f', long, value_name = "ARCHIVE")]
    archive: PathBuf,

    /// Read the encryption key from this CryptoURI file
    #[arg(short = 'K', long, value_name = "KEY")]
    encryption_key: PathBuf,

    /// Read relative input names beneath this directory
    #[arg(short = 'C', long, value_name = "DIR")]
    chdir: Option<PathBuf>,

    /// Print the name and size of each entry
    #[arg(short = 'v', long)]
    verbose: bool,

    /// Paths to include in the archive
    files: Vec<PathBuf>,
}

impl SearCmd {
    pub fn run(self) -> Result<(), Box<dyn Error>> {
        // The key and destination are caller-selected paths outside the input namespace.
        let mut keyring = KeyRing::new();
        let key_file = File::open(&self.encryption_key)?;
        keyring.read_symmetric_key(&key_file)?;
        let key = keyring
            .symmetric_key()
            .ok_or("expected one encryption key")?;
        let archive = path::absolute(self.archive)?;
        let parent = archive.parent().ok_or("expected an archive filename")?;
        let root = Dir::open_ambient_dir(
            self.chdir.as_deref().unwrap_or_else(|| Path::new(".")),
            ambient_authority(),
        )?;
        let mut inputs = Inputs::new(root, &Metadata::from_file(&key_file)?);
        match fs::symlink_metadata(&archive) {
            Ok(meta) if meta.is_file() => {
                #[cfg(unix)]
                let metadata = Metadata::from_just_metadata(meta);
                #[cfg(not(unix))]
                let metadata = Metadata::from_file(&File::open(&archive)?)?;
                inputs.exclude(&metadata)?;
            }
            Ok(_) => return Err("expected a regular archive destination".into()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }

        // The caller chooses the output independently of the input root.
        // Publish the new archive only once every input has been processed.
        let mut output = NamedTempFile::new_in(parent)?;
        inputs.exclude(&Metadata::from_file(output.as_file())?)?;
        let mut builder = Builder::new(output.as_file_mut(), key, Default::default())?;
        let mut names = HashSet::new();
        for path in &self.files {
            if !names.insert(path) {
                return Err("duplicate archive member".into());
            }
            let (entry, file) = inputs
                .open(path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            if self.verbose {
                eprintln!("Adding {} ({})", path.display(), entry.length_formatted());
            }
            if let Some(file) = file {
                builder.append(entry, file)?;
            } else {
                builder.append(entry, io::empty())?;
            }
        }

        builder.finish()?;
        output.persist(archive)?;
        Ok(())
    }
}
