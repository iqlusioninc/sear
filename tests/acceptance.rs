//! Exercise the built CLI, including the input directory selected by -C.

use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

const KEY: &str = include_str!("fixtures/keys/encryption.key");

fn sear(dir: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sear"));
    cmd.current_dir(dir);
    cmd
}

#[test]
fn require_one_operation_and_reject_unimplemented_options() {
    let dir = tempdir().unwrap();
    let path = dir.path();
    fs::write(path.join("key"), KEY).unwrap();
    let cmd = sear(path).output().unwrap();
    assert_eq!(cmd.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&cmd.stderr).contains("--create"));

    for flag in [
        "", "-x", "-xO", "-cS", "-cV", "-cP", "-cp", "-ct", "-tO", "-g",
    ] {
        let mut cmd = sear(path);
        cmd.args(["-K", "key", "-f", "out.sear"]);
        if !flag.is_empty() {
            cmd.arg(flag);
        }
        if matches!(flag, "-cS" | "-cV") {
            cmd.arg("key");
        }

        let output = cmd.output().unwrap();
        assert_eq!(output.status.code(), Some(1), "{flag}");
        assert!(!path.join("out.sear").exists());
    }
}

#[test]
fn create_with_relative_paths_and_clustered_flags() {
    let dir = tempdir().unwrap();
    let path = dir.path();
    fs::write(path.join("key"), KEY).unwrap();
    fs::create_dir(path.join("files")).unwrap();
    fs::write(path.join("files/foo.txt"), b"foo\n").unwrap();
    let output = sear(path)
        .args(["-K", "key", "-C", "files", "-cvf", "out.sear", "foo.txt"])
        .output()
        .unwrap();

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.contains("foo.txt (4 bytes)"));
    assert!(output.stdout.is_empty());
    assert!(
        fs::read(path.join("out.sear"))
            .unwrap()
            .starts_with(b"sear:0")
    );
    assert!(!path.join("files/out.sear").exists());
}

#[test]
fn leave_existing_files_intact_on_failure() {
    let dir = tempdir().unwrap();
    let path = dir.path();
    fs::write(path.join("key"), KEY).unwrap();
    fs::write(path.join("out"), b"original").unwrap();
    fs::write(path.join("input"), b"contents").unwrap();

    for args in [
        ["-cf", "out", "input", "missing"],
        ["-cf", "out", "input", "out"],
        ["-cf", "key", "input", "input"],
    ] {
        let output = sear(path).args(["-K", "key"]).args(args).output().unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(fs::read(path.join("out")).unwrap(), b"original");
        assert_eq!(fs::read_to_string(path.join("key")).unwrap(), KEY);
    }
    assert_eq!(fs::read_dir(path).unwrap().count(), 3);
}

#[cfg(unix)]
#[test]
fn replace_an_archive_without_following_input_symlinks() {
    use std::os::unix::fs::symlink;

    let dir = tempdir().unwrap();
    let path = dir.path();
    fs::write(path.join("key"), KEY).unwrap();
    fs::write(path.join("out.sear"), b"previous archive").unwrap();
    symlink("missing", path.join("link")).unwrap();
    let output = sear(path)
        .args(["-K", "key", "-cf", "out.sear", "link"])
        .output()
        .unwrap();

    assert!(output.status.success(), "{:?}", output.stderr);
    assert!(output.stderr.is_empty());
    assert!(
        fs::read(path.join("out.sear"))
            .unwrap()
            .starts_with(b"sear:0")
    );
}

#[test]
fn invalid_key_is_not_echoed() {
    let dir = tempdir().unwrap();
    let path = dir.path();
    let invalid = format!("{}bad", KEY.trim_end());
    fs::write(path.join("key"), &invalid).unwrap();
    let output = sear(path)
        .args(["-K", "key", "-cf", "out.sear"])
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("invalid CryptoURI"));
    assert!(!stderr.contains(KEY.trim_end()));
    assert!(!path.join("out.sear").exists());
}

#[test]
fn names_are_relative_to_the_input_directory() {
    let dir = tempdir().unwrap();
    let path = dir.path();
    fs::write(path.join("key"), KEY).unwrap();
    fs::create_dir_all(path.join("root/sub")).unwrap();
    fs::write(path.join("root/sub/data"), b"contents").unwrap();
    fs::write(path.join("sibling"), b"outside").unwrap();
    fs::write(path.join("out"), b"original").unwrap();

    let absolute = path.join("sibling");
    for name in [
        "../sibling",
        "sub/../sub/data",
        "sub//data",
        absolute.to_str().unwrap(),
    ] {
        let output = sear(path)
            .args(["-K", "key", "-C", "root", "-cf", "out", name])
            .output()
            .unwrap();
        assert!(!output.status.success(), "{name:?}");
        assert_eq!(fs::read(path.join("out")).unwrap(), b"original");
    }
    let duplicate = sear(path)
        .args([
            "-K", "key", "-C", "root", "-cf", "out", "sub/data", "sub/data",
        ])
        .output()
        .unwrap();
    assert!(!duplicate.status.success());
    assert_eq!(fs::read(path.join("out")).unwrap(), b"original");
    let output = sear(path)
        .args(["-K", "key", "-C", "root", "-cf", "out", "sub/data"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(fs::read(path.join("out")).unwrap().starts_with(b"sear:0"));

    // Once the inputs are gone the archive is sufficient. The name is
    // relative to the original root, and extraction creates no local tree.
    fs::remove_dir_all(path.join("root")).unwrap();
    let listing = sear(path)
        .args(["-K", "key", "-tf", "out"])
        .output()
        .unwrap();
    assert!(listing.status.success());
    assert_eq!(listing.stdout, b"sub/data\n");
    let read = sear(path)
        .args(["-K", "key", "-xOf", "out", "sub/data"])
        .output()
        .unwrap();
    assert!(read.status.success());
    assert_eq!(read.stdout, b"contents");
    assert!(!path.join("sub").exists());

    // -C grants access to inputs during creation only.
    let invalid = sear(path)
        .args(["-K", "key", "-C", ".", "-xOf", "out", "sub/data"])
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    assert!(invalid.stdout.is_empty());
}

#[cfg(unix)]
#[test]
fn no_link_ancestors_or_reserved_file_aliases() {
    use std::os::unix::fs::symlink;

    let dir = tempdir().unwrap();
    let path = dir.path();
    fs::create_dir_all(path.join("root/sub")).unwrap();
    fs::write(path.join("root/sub/data"), b"contents").unwrap();
    fs::write(path.join("key"), KEY).unwrap();
    fs::write(path.join("out"), b"previous").unwrap();
    fs::write(path.join("sibling"), b"outside").unwrap();
    symlink("sub", path.join("root/inside")).unwrap();
    symlink("..", path.join("root/outside")).unwrap();
    fs::hard_link(path.join("key"), path.join("root/key-alias")).unwrap();
    fs::hard_link(path.join("out"), path.join("root/out-alias")).unwrap();

    for name in ["inside/data", "outside/sibling", "key-alias", "out-alias"] {
        let output = sear(path)
            .args(["-K", "key", "-C", "root", "-cf", "out", name])
            .output()
            .unwrap();
        assert!(!output.status.success(), "{name:?}");
        assert_eq!(fs::read(path.join("out")).unwrap(), b"previous");
    }
    let output = sear(path)
        .args(["-K", "key", "-cf", "root/key-alias"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert_eq!(
        fs::read_to_string(path.join("root/key-alias")).unwrap(),
        KEY
    );
    assert_eq!(fs::read_to_string(path.join("key")).unwrap(), KEY);
}

#[test]
fn generate_create_list_and_extract() {
    for cipher in ["chacha20poly1305", "aes256gcm"] {
        let dir = tempdir().unwrap();
        let path = dir.path();
        let key_path = path.join("key");
        let generated = sear(path)
            .args(["-gK", "key", "--cipher", cipher])
            .output()
            .unwrap();
        assert!(generated.status.success());
        assert!(generated.stdout.is_empty() && generated.stderr.is_empty());
        let key = fs::read_to_string(&key_path).unwrap();
        assert!(key.starts_with(&format!("crypto:sec:key:hkdfsha256+{cipher}:")));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&key_path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }

        // Re-running key generation must leave the original key intact.
        let retry = sear(path).args(["-gK", "key"]).output().unwrap();
        assert!(!retry.status.success());
        assert!(retry.stdout.is_empty());
        assert!(fs::read_to_string(&key_path).unwrap() == key);

        let data = [0, 1, 0xff, b'\n'];
        fs::write(path.join("empty"), []).unwrap();
        fs::write(path.join("data"), data).unwrap();
        let created = sear(path)
            .args(["-K", "key", "-cf", "sample", "empty", "data"])
            .output()
            .unwrap();
        assert!(created.status.success());
        fs::remove_file(path.join("data")).unwrap();
        let list = sear(path)
            .args(["-K", "key", "-tvf", "sample"])
            .output()
            .unwrap();
        assert!(list.status.success());
        assert_eq!(list.stdout, b"0\tempty\n4\tdata\n");
        let read = sear(path)
            .args(["-K", "key", "-xOf", "sample", "data"])
            .output()
            .unwrap();
        assert!(read.status.success());
        assert_eq!(read.stdout, data);
        assert!(read.stderr.is_empty());
        assert!(!path.join("data").exists());

        let other = sear(path).args(["-gK", "other"]).output().unwrap();
        assert!(other.status.success());
        let wrong_key = sear(path)
            .args(["-K", "other", "-xOf", "sample", "data"])
            .output()
            .unwrap();
        assert!(!wrong_key.status.success());
        assert!(wrong_key.stdout.is_empty());
    }
}

#[cfg(unix)]
#[test]
fn escape_listings_and_never_follow_stored_links() {
    use std::os::unix::fs::symlink;
    let dir = tempdir().unwrap();
    let path = dir.path();
    fs::write(path.join("key"), KEY).unwrap();
    symlink("key", path.join("link\nnext")).unwrap();
    let created = sear(path)
        .args(["-K", "key", "-cf", "sample", "link\nnext"])
        .output()
        .unwrap();
    assert!(created.status.success());
    let listing = sear(path)
        .args(["-K", "key", "-tf", "sample"])
        .output()
        .unwrap();
    assert!(listing.status.success());
    assert_eq!(listing.stdout, b"link\\nnext\n");
    let extract = sear(path)
        .args(["-K", "key", "-xOf", "sample", "link\nnext"])
        .output()
        .unwrap();
    assert!(!extract.status.success());
    assert!(extract.stdout.is_empty());
}
