//! Argument parsing and archive creation.

use clap::Parser;
use sear::{Builder, Entry, KeyRing, entry::Kind};
use std::{
    env,
    error::Error,
    fs::File,
    io,
    path::{self, PathBuf},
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

    /// Change directory before looking up input files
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
        // Resolve -K and -f in the caller's directory. Only the input paths
        // are relative to -C, and the index records the names as supplied.
        let mut keyring = KeyRing::new();
        keyring.load_symmetric_key(&self.encryption_key)?;
        let key = keyring
            .symmetric_key()
            .ok_or("expected one encryption key")?;
        let archive = path::absolute(self.archive)?;
        let parent = archive.parent().ok_or("expected an archive filename")?;
        let destination = if archive.try_exists()? {
            let resolved = archive.canonicalize()?;
            if resolved == self.encryption_key.canonicalize()? {
                return Err("archive and encryption key must be different files".into());
            }
            Some(resolved)
        } else {
            None
        };

        // Write beside the destination so a failed read or encryption leaves
        // the previous archive intact. Replace it only after writing the footer.
        let mut output = NamedTempFile::new_in(parent)?;
        if let Some(dir) = self.chdir {
            env::set_current_dir(dir)?;
        }

        let mut builder = Builder::new(output.as_file_mut(), key, Default::default())?;
        for path in self.files {
            let entry =
                Entry::for_file(&path).map_err(|error| format!("{}: {error}", path.display()))?;
            if let Some(destination) = &destination
                && (path::absolute(&path)? == archive
                    || (matches!(entry.kind, Kind::File) && path.canonicalize()? == *destination))
            {
                return Err("archive cannot also be an input file".into());
            }

            if self.verbose {
                eprintln!("Adding {} ({})", path.display(), entry.length_formatted());
            }
            if matches!(entry.kind, Kind::Link { .. }) {
                builder.append(entry, io::empty())?;
            } else {
                builder.append(entry, File::open(path)?)?;
            }
        }

        builder.finish()?;
        output.persist(archive)?;
        Ok(())
    }
}
