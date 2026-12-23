//! Resolve archive inputs relative to a directory chosen by the caller.
//!
//! A name in the archive is data. Only the open directory grants authority
//! to read it. Resolve one component per lookup so that a no-follow rule on
//! the final component of each lookup applies to every directory in the path.

use cap_fs_ext::{DirExt, FollowSymlinks, MetadataExt, OpenOptionsFollowExt, OpenOptionsSyncExt};
use cap_std::fs::{Dir, File, Metadata, OpenOptions};
use file_format::FileFormat;
use sear::{
    Entry, Error,
    entry::{Attributes, Kind, Owner, Permissions},
    error::ErrorKind,
};
use std::{io::Seek, path::Path};
use tai64::Tai64N;

/// A directory handle and the file identities reserved by this invocation.
/// Comparing the open files also catches hard links with unrelated names.
pub(super) struct Inputs {
    root: Dir,
    excluded: Vec<(u64, u64)>,
}

impl Inputs {
    pub(super) fn new(root: Dir, key: &Metadata) -> Self {
        Self {
            root,
            excluded: vec![identity(key)],
        }
    }

    /// Reserve both the old archive (if any) and its pending replacement.
    pub(super) fn exclude(&mut self, file: &Metadata) -> Result<(), Error> {
        self.check(file)?;
        self.excluded.push(identity(file));
        Ok(())
    }

    fn check(&self, file: &Metadata) -> Result<(), Error> {
        if self.excluded.contains(&identity(file)) {
            return Err(ErrorKind::Path.context("key, archive, and inputs must be distinct"));
        }
        Ok(())
    }

    /// Return the entry and the same open file used to inspect it. A symlink
    /// contributes only its target string and has no associated file handle.
    pub(super) fn open(&self, path: &Path) -> Result<(Entry, Option<File>), Error> {
        let name = Entry::validate_path(path)?;
        let mut parts = name.split('/');
        let leaf = parts.next_back().ok_or(ErrorKind::Path)?;
        let mut dir = self.root.try_clone()?;
        for part in parts {
            dir = dir.open_dir_nofollow(part)?;
        }

        // Classify without following the leaf. Reading a link records the
        // literal target, even when dangling. Never open the target.
        let meta = dir.symlink_metadata(leaf)?;
        if meta.is_symlink() {
            let kind = Kind::Link {
                symbolic: true,
                target: dir.read_link_contents(leaf)?,
            };
            return Ok((entry(path, &meta, kind, "inode/symlink")?, None));
        }
        if !meta.is_file() {
            return Err(ErrorKind::Path.context("expected a regular file or symbolic link"));
        }

        // The name may change after classification. Refuse to follow a
        // replacement symlink, avoid blocking on a FIFO, and recheck the
        // opened object before reading even the bytes used for MIME detection.
        let mut options = OpenOptions::new();
        options.read(true).follow(FollowSymlinks::No).nonblock(true);
        let mut file = dir.open_with(leaf, &options)?;
        let opened = file.metadata()?;
        if !opened.is_file() {
            return Err(ErrorKind::Path.context("expected a regular file"));
        }
        self.check(&opened)?;
        let format = FileFormat::from_reader(&mut file)?;
        file.rewind()?;
        Ok((
            entry(path, &opened, Kind::File, format.media_type())?,
            Some(file),
        ))
    }
}

fn identity(meta: &Metadata) -> (u64, u64) {
    (meta.dev(), meta.ino())
}

/// Construct metadata from the already-open file or the link itself. Path
/// based metadata helpers would repeat resolution with ambient authority.
fn entry(path: &Path, meta: &Metadata, kind: Kind, mime: &str) -> Result<Entry, Error> {
    #[cfg(unix)]
    let (owner, mode) = {
        use cap_std::fs::MetadataExt;
        (
            Owner::Id {
                uid: meta.uid(),
                gid: meta.gid(),
            },
            meta.mode(),
        )
    };
    #[cfg(not(unix))]
    let (owner, mode) = (Owner::Unspecified, 0o644);

    Ok(Entry {
        path: path.to_owned(),
        length: if meta.is_file() { meta.len() } else { 0 },
        kind,
        owner,
        permissions: Permissions {
            mode: mode.try_into()?,
            posix_acls: Vec::new(),
            selinux_labels: Vec::new(),
        },
        attributes: Attributes {
            created_at: meta
                .created()
                .ok()
                .map(|t| Tai64N::from_system_time(&t.into_std())),
            modified_at: meta
                .modified()
                .ok()
                .map(|t| Tai64N::from_system_time(&t.into_std())),
            content_type: mime.parse()?,
            xattr: Vec::new(),
        },
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use cap_std::ambient_authority;
    use std::{fs, io::Read, os::unix::fs::symlink};

    #[test]
    fn read_the_inspected_file_and_never_dereference_link_contents() {
        let dir = tempfile::tempdir().unwrap();
        let root = Dir::open_ambient_dir(dir.path(), ambient_authority()).unwrap();
        let key = root.create("key").unwrap();
        let inputs = Inputs::new(root, &key.metadata().unwrap());
        let path = dir.path().join("data");
        fs::write(&path, b"original").unwrap();
        let (entry, file) = inputs.open(Path::new("data")).unwrap();
        assert_eq!(entry.length, 8);

        // Replacing the name after opening must not change the bytes read.
        fs::remove_file(&path).unwrap();
        symlink("../missing", &path).unwrap();
        let mut data = Vec::new();
        file.unwrap().read_to_end(&mut data).unwrap();
        assert_eq!(data, b"original");

        let (link, file) = inputs.open(Path::new("data")).unwrap();
        assert!(file.is_none());
        assert_eq!(link.length, 0);
        assert_eq!(
            link.kind,
            Kind::Link {
                symbolic: true,
                target: "../missing".into()
            }
        );
    }
}
