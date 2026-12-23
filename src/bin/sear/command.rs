//! Argument parsing, local keys, and archive operations.

use crate::input::Inputs;
use cap_std::{
    ambient_authority,
    fs::{Dir, Metadata},
};
use clap::{ArgGroup, Parser, ValueEnum};
use cryptouri::{
    Encodable,
    secret_key::{Algorithm, HkdfSha256Key},
};
use sear::{Archive, Builder, KeyRing, archive::DEFAULT_METADATA_LIMIT, crypto::kdf};
use std::{
    collections::HashSet,
    error::Error,
    fs::{self, File},
    io::{self, Write},
    path::{self, Path, PathBuf},
};
use tempfile::NamedTempFile;
use zeroize::Zeroizing;

/// Create, list, or read an encrypted archive.
#[derive(Parser)]
#[command(version, disable_version_flag = true, group(ArgGroup::new("operation").required(true)
    .args(["generate_key", "create", "list", "extract"])))]
pub struct SearCmd {
    // Keep -V reserved for signature verification.
    /// Print version
    #[arg(long, action = clap::ArgAction::Version)]
    version: Option<bool>,

    /// Generate a new private CryptoURI key file at -K
    #[arg(short = 'g', long)]
    generate_key: bool,

    /// Select the cipher for a new key (default: chacha20poly1305)
    #[arg(long, value_enum, conflicts_with_all = ["create", "list", "extract"])]
    cipher: Option<Cipher>,

    /// Create a new .sear archive
    #[arg(short = 'c', long)]
    create: bool,

    /// List the entries in an archive
    #[arg(short = 't', long)]
    list: bool,

    /// Extract one regular file by exact name (requires -O)
    #[arg(short = 'x', long, requires = "to_stdout")]
    extract: bool,

    /// Write extracted bytes to standard output
    #[arg(short = 'O', long, conflicts_with_all = ["generate_key", "create", "list"])]
    to_stdout: bool,

    /// Archive to read or write
    #[arg(
        short = 'f',
        long,
        value_name = "ARCHIVE",
        required_unless_present = "generate_key",
        conflicts_with = "generate_key"
    )]
    archive: Option<PathBuf>,

    /// CryptoURI key file
    #[arg(short = 'K', long, value_name = "KEY")]
    encryption_key: PathBuf,

    /// Read relative input names beneath this directory
    #[arg(short = 'C', long, value_name = "DIR", conflicts_with_all = ["generate_key", "list", "extract"])]
    chdir: Option<PathBuf>,

    /// Print the name and size of each entry
    #[arg(short = 'v', long, conflicts_with_all = ["generate_key", "extract"])]
    verbose: bool,

    /// Paths to include when creating, or one stored name when extracting
    #[arg(conflicts_with_all = ["generate_key", "list"])]
    files: Vec<PathBuf>,
}

#[derive(Copy, Clone, ValueEnum)]
enum Cipher {
    #[value(name = "aes256gcm")]
    Aes256Gcm,
    #[value(name = "chacha20poly1305")]
    ChaCha20Poly1305,
}

impl SearCmd {
    pub fn run(self) -> Result<(), Box<dyn Error>> {
        if self.generate_key {
            return self.generate();
        }

        // Keep the same key file open through creation so the input resolver
        // can exclude it by identity, even when the key has multiple names.
        let mut keyring = KeyRing::new();
        let key_file = File::open(&self.encryption_key)?;
        keyring.read_symmetric_key(&key_file)?;
        let key = keyring
            .symmetric_key()
            .ok_or("expected one encryption key")?;
        let archive = path::absolute(self.archive.as_ref().ok_or("expected -f ARCHIVE")?)?;
        if self.create {
            return self.create_archive(archive, key, &key_file);
        }

        let mut reader = Archive::new(File::open(archive)?, key)?;
        let mut stdout = io::stdout().lock();
        if self.list {
            for entry in reader.entries() {
                if self.verbose {
                    write!(stdout, "{}\t", entry.length)?;
                }
                writeln!(stdout, "{}", entry.path.escape_debug())?;
            }
        } else {
            let [file] = self.files.as_slice() else {
                return Err("expected one stored filename for -xO".into());
            };
            let name = file.to_str().ok_or("expected a UTF-8 filename")?;
            reader.copy_file(name, &mut stdout)?;
        }
        stdout.flush()?;
        Ok(())
    }

    fn generate(&self) -> Result<(), Box<dyn Error>> {
        let algorithm = match self.cipher.unwrap_or(Cipher::ChaCha20Poly1305) {
            Cipher::Aes256Gcm => Algorithm::Aes256Gcm,
            Cipher::ChaCha20Poly1305 => Algorithm::ChaCha20Poly1305,
        };
        let mut ikm = Zeroizing::new([0u8; 32]);
        getrandom::fill(&mut *ikm)?;
        let key = HkdfSha256Key::new(&*ikm, algorithm)?;
        let uri = Zeroizing::new(key.to_uri_string());

        // Write privately beside the destination. Only publish the complete
        // key, and never replace a key that may protect existing archives.
        let path = path::absolute(&self.encryption_key)?;
        let mut file = NamedTempFile::new_in(path.parent().ok_or("expected a key filename")?)?;
        writeln!(file, "{}", uri.as_str())?;
        file.as_file().sync_all()?;
        file.persist_noclobber(path)?;
        Ok(())
    }

    fn create_archive(
        self,
        archive: PathBuf,
        key: &kdf::Key,
        key_file: &File,
    ) -> Result<(), Box<dyn Error>> {
        let parent = archive.parent().ok_or("expected an archive filename")?;
        let root = Dir::open_ambient_dir(
            self.chdir.as_deref().unwrap_or_else(|| Path::new(".")),
            ambient_authority(),
        )?;
        let mut inputs = Inputs::new(root, &Metadata::from_file(key_file)?);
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

        // Every archive the CLI writes should fit its own index budget.
        builder.finish_with_metadata_limit(DEFAULT_METADATA_LIMIT)?;
        output.persist(archive)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_options_for_other_operations_before_opening_files() {
        // A missing key or archive would also give the CLI a nonzero exit
        // status. Check the parser directly to distinguish those errors.
        for args in [
            &["-tOf", "archive"][..],
            &["-cOf", "archive"],
            &["-gO"],
            &["-tf", "archive", "-C", "."],
            &["-xOf", "archive", "-C", ".", "file"],
            &["-g", "-C", "."],
            &["-tf", "archive", "--cipher", "aes256gcm"],
            &["-cf", "archive", "--cipher", "aes256gcm"],
            &["-xOf", "archive", "--cipher", "aes256gcm", "file"],
            &["-xf", "archive", "file"],
        ] {
            let argv = ["sear", "-K", "key"]
                .into_iter()
                .chain(args.iter().copied());
            assert!(SearCmd::try_parse_from(argv).is_err(), "{args:?}");
        }
    }
}
