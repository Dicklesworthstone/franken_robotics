//! Bound design reads and creates to a directory handle. Identical file
//! retries reuse the bytes. Never truncate an existing file or follow links.

// These helpers return frob-core's public `Refusal` envelope unboxed, as frob-core and the verb modules do.
#![allow(clippy::result_large_err)]

use crate::envelope::HandlerFault;
use crate::operator::argument_fields;
use cap_std::fs::{Dir, File, MetadataExt, OpenOptions, OpenOptionsExt};
use frob_core::refusal::{Repair, RetryPolicy};
use std::io::{ErrorKind, Read, Write};
use std::path::{Component, Path, PathBuf};

pub(super) const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
pub(super) const MAX_PATH_BYTES: usize = 4096;
const MAX_DOCUMENT_BYTES: u64 = 16 * 1024 * 1024;
pub(super) const MAX_MESH_BYTES: u64 = 32 * 1024 * 1024;

fn outside(argument: &str, observed: &str) -> HandlerFault {
    let mut fields = argument_fields(argument, "path-outside-roots");
    fields.observed = match (argument, observed) {
        ("out", "symlink-escape") => "symlink-in-write-path",
        _ => observed,
    }
    .into();
    fields.required =
        "a relative path to a regular file, without '..', backslashes or symbolic links".into();
    fields.retry = RetryPolicy::Never;
    fields.repairs = vec![Repair::new(
        "Copy the file below the working directory and use a relative path.",
    )];
    HandlerFault::Refused {
        code: "FROB-REF-734".into(),
        fields,
    }
}

fn problem(arg: &str, got: &str, want: &str) -> HandlerFault {
    let mut fields = argument_fields(arg, &format!("{arg}: expected {want}, observed {got}"));
    fields.observed = got.into();
    fields.required = want.into();
    fields.repairs = vec![Repair::new(format!(
        "Supply {want} below the working directory."
    ))];
    HandlerFault::Refused {
        code: "FROB-REF-802".into(),
        fields,
    }
}

fn parent(root: &Path, name: &str, arg: &str) -> Result<(Dir, PathBuf), HandlerFault> {
    locate(root, name, arg)?.ok_or_else(|| problem(arg, "missing directory", "a readable path"))
}

fn locate(root: &Path, name: &str, arg: &str) -> Result<Option<(Dir, PathBuf)>, HandlerFault> {
    if name.is_empty() {
        return Err(outside(arg, "empty"));
    }
    if name.len() > MAX_PATH_BYTES {
        return Err(outside(arg, "too-long"));
    }
    if name.chars().any(char::is_control) {
        return Err(outside(arg, "control-character"));
    }
    if name.contains('\\') {
        return Err(outside(arg, "backslash"));
    }
    let mut parts = Path::new(name).components().peekable();
    let mut dir = Dir::open_ambient_dir(root, cap_std::ambient_authority())
        .map_err(|_| outside(arg, "root-unset"))?;
    while let Some(c) = parts.next() {
        let item = match c {
            Component::Normal(p) => Path::new(p),
            Component::CurDir => continue,
            Component::ParentDir => return Err(outside(arg, "parent-component")),
            Component::RootDir | Component::Prefix(_) => return Err(outside(arg, "absolute")),
        };
        if parts.peek().is_none() {
            return Ok(Some((dir, item.to_owned())));
        }
        let meta = match dir.symlink_metadata(item) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            entry => entry.map_err(|_| problem(arg, name, "a readable directory"))?,
        };
        dir = open_checked(&dir, item, &meta, arg)?;
    }
    Err(outside(arg, "not-regular"))
}

fn open_checked(
    dir: &Dir,
    name: &Path,
    checked: &cap_std::fs::Metadata,
    arg: &str,
) -> Result<Dir, HandlerFault> {
    if checked.is_symlink() {
        return Err(outside(arg, "symlink-escape"));
    }
    let next = dir
        .open_dir(name)
        .map_err(|_| outside(arg, "not-regular"))?;
    let opened = next
        .dir_metadata()
        .map_err(|_| outside(arg, "not-regular"))?;
    if (opened.dev(), opened.ino()) != (checked.dev(), checked.ino()) {
        return Err(outside(arg, "symlink-escape"));
    }
    Ok(next)
}

pub(super) fn bytes(
    root: &Path,
    name: &str,
    arg: &str,
    limit: u64,
) -> Result<Vec<u8>, HandlerFault> {
    let (dir, file) = parent(root, name, arg)?;
    read_at(&dir, &file, arg, limit)?.ok_or_else(|| problem(arg, name, "a readable robot file"))
}

fn read_at(dir: &Dir, file: &Path, arg: &str, limit: u64) -> Result<Option<Vec<u8>>, HandlerFault> {
    let unreadable =
        |e: std::io::Error| problem(arg, &e.kind().to_string(), "a readable robot file");
    let checked = match dir.symlink_metadata(file) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        check => check.map_err(unreadable)?,
    };
    if checked.is_symlink() {
        return Err(outside(arg, "symlink-escape"));
    }
    if !checked.is_file() {
        return Err(outside(arg, "not-regular"));
    }
    let data = dir.open(file).map_err(unreadable)?;
    let opened = data.metadata().map_err(unreadable)?;
    if (opened.dev(), opened.ino()) != (checked.dev(), checked.ino()) {
        return Err(outside(arg, "symlink-escape"));
    }
    if arg == "out" && opened.nlink() > 1 {
        return Err(outside(arg, "hard-linked-target"));
    }
    let mut bytes = Vec::new();
    data.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(unreadable)?;
    if bytes.len() as u64 > limit {
        return Err(problem(
            arg,
            "a larger file",
            &format!("a file of at most {limit} bytes"),
        ));
    }
    Ok(Some(bytes))
}

// A missing blob may still be next to the original XML. An unreadable,
// oversized, linked or inconsistent blob must be reported, never skipped.
#[cfg(feature = "referee")]
pub(super) fn mesh_blob(
    root: &Path,
    document: &str,
    arg: &str,
    digest: &str,
    limit: u64,
) -> Result<Option<Vec<u8>>, HandlerFault> {
    let id = frob_core::id::Blake3::from_hex(digest)
        .map_err(|_| problem(arg, digest, "a mesh digest"))?;
    let (dir, _) = parent(root, document, arg)?;
    let checked = match dir.symlink_metadata("blobs") {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        check => check.map_err(|_| problem(arg, "blobs", "a readable mesh directory"))?,
    };
    let blobs = open_checked(&dir, Path::new("blobs"), &checked, arg)?;
    read_at(&blobs, Path::new(&id.to_hex()), arg, limit)
}

#[cfg(feature = "referee")]
pub(super) fn include(root: &Path, name: &str, arg: &str) -> Result<Option<String>, HandlerFault> {
    let Some((dir, file)) = locate(root, name, arg)? else {
        return Ok(None);
    };
    read_at(&dir, &file, arg, MAX_FILE_BYTES)?
        .map(String::from_utf8)
        .transpose()
        .map_err(|_| problem(arg, name, "a UTF-8 include"))
}

pub(super) fn read(root: &Path, name: &str, arg: &str) -> Result<String, HandlerFault> {
    let limit = if name.ends_with(".fbot") {
        MAX_DOCUMENT_BYTES
    } else {
        MAX_FILE_BYTES
    };
    String::from_utf8(bytes(root, name, arg, limit)?)
        .map_err(|_| problem(arg, "non-UTF-8", "a UTF-8 design or XML text file"))
}

pub(super) fn publish(
    root: &Path,
    name: &str,
    content: &[u8],
    assets: Option<&std::collections::BTreeMap<String, Vec<u8>>>,
) -> Result<(), HandlerFault> {
    let (dir, file) = parent(root, name, "out")?;
    if content.len() as u64 > MAX_DOCUMENT_BYTES {
        return Err(problem("out", "oversized document", "at most 16 MiB"));
    }
    if let Some(assets) = assets.filter(|a| !a.is_empty()) {
        if let Some(old) = read_at(&dir, &file, "out", MAX_DOCUMENT_BYTES)?
            && old != content
        {
            return Err(problem("out", "different file exists", "a new file name"));
        }
        if let Err(e) = dir.create_dir("blobs")
            && e.kind() != ErrorKind::AlreadyExists
        {
            return Err(problem("out", "blobs", "a writable mesh directory"));
        }
        let checked = dir
            .symlink_metadata("blobs")
            .map_err(|_| problem("out", "blobs", "a writable mesh directory"))?;
        let blobs = open_checked(&dir, Path::new("blobs"), &checked, "out")?;
        // Publish the document last so a reader can always resolve its blobs.
        for data in assets.values() {
            let id = frob_core::id::hash_blob(data).to_hex();
            publish_at(&blobs, Path::new(&id), data, MAX_MESH_BYTES)?;
        }
    }
    publish_at(&dir, &file, content, MAX_DOCUMENT_BYTES)
}

fn publish_at(dir: &Dir, file: &Path, content: &[u8], limit: u64) -> Result<(), HandlerFault> {
    let existing = || read_at(dir, file, "out", limit);
    let unchanged = |old: &[u8]| {
        if old == content {
            Ok(())
        } else {
            Err(problem(
                "out",
                "different file exists",
                "a new file name or an identical document",
            ))
        }
    };
    if let Some(old) = existing()? {
        return unchanged(&old);
    }
    match publish_new(dir, file, |out| out.write_all(content)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            let old = existing()?.ok_or_else(|| problem("out", "changed path", "a stable path"))?;
            unchanged(&old)
        }
        Err(e) => Err(problem("out", &e.kind().to_string(), "a writable new file")),
    }
}

/// Stage inside the checked directory. A reader sees either no destination
/// or the complete, synced file. Linking refuses a concurrent publication.
/// Keep mode 0600 on the final link too. An import may copy private source
/// text or mesh bytes into a shared directory under a permissive umask.
pub(super) fn publish_new(
    dir: &Dir,
    file: &Path,
    write: impl FnOnce(&mut File) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let mut random = [0_u8; 16];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut random)?;
    let temp = format!(".frob-{:032x}.tmp", u128::from_ne_bytes(random));
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true).mode(0o600);
    let mut writer = dir.open_with(&temp, &opts)?;
    let held = writer.metadata()?;
    let ours = || {
        dir.symlink_metadata(&temp)
            .is_ok_and(|m| m.is_file() && (m.dev(), m.ino()) == (held.dev(), held.ino()))
    };
    let result = (|| {
        write(&mut writer)?;
        writer.sync_all()?;
        if !ours() || writer.metadata()?.nlink() != 1 {
            return Err(ErrorKind::InvalidData.into());
        }
        dir.hard_link(&temp, dir, file)
    })();
    // Only the private staging name created by this call may be retired.
    if ours() {
        dir.remove_file(&temp)?;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn partial_writes_stay_private_and_a_racing_publisher_cannot_overwrite() {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let root = std::env::temp_dir().join(format!(
            "frob-doc-{}-{}",
            std::process::id(),
            now.as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let dir = Dir::open_ambient_dir(&root, cap_std::ambient_authority()).unwrap();
        let name = Path::new("robot.fbot");
        let partial = publish_new(&dir, name, |out| {
            out.write_all(b"partial")?;
            assert_eq!(
                dir.symlink_metadata(name).unwrap_err().kind(),
                ErrorKind::NotFound
            );
            Err(ErrorKind::Interrupted.into())
        });
        assert_eq!(partial.unwrap_err().kind(), ErrorKind::Interrupted);
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
        let lost = publish_new(&dir, name, |out| {
            out.write_all(b"later")?;
            publish_at(&dir, name, b"first", 64).unwrap();
            Ok(())
        });
        assert_eq!(lost.unwrap_err().kind(), ErrorKind::AlreadyExists);
        let before = dir.symlink_metadata(name).unwrap();
        publish_at(&dir, name, b"first", 64).unwrap();
        assert!(publish_at(&dir, name, b"different", 64).is_err());
        assert_eq!(dir.symlink_metadata(name).unwrap().ino(), before.ino());
        assert_eq!(dir.read(name).unwrap(), b"first");
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
    }

    #[test]
    fn new_documents_and_blobs_are_private_and_retries_preserve_modes() -> std::io::Result<()> {
        use std::os::unix::fs::PermissionsExt;

        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let root = std::env::temp_dir().join(format!(
            "frob-doc-mode-{}-{}",
            std::process::id(),
            now.as_nanos()
        ));
        std::fs::create_dir(&root)?;
        let mesh = b"v 0 0 0\n";
        let assets = std::collections::BTreeMap::from([("wheel.obj".to_owned(), mesh.to_vec())]);
        let doc = root.join("robot.fbot");
        let blob = root
            .join("blobs")
            .join(frob_core::id::hash_blob(mesh).to_hex());
        let save = || publish(&root, "robot.fbot", b"design", Some(&assets)).unwrap();
        save();
        assert_eq!(std::fs::read(&doc)?, b"design");
        assert_eq!(std::fs::read(&blob)?, mesh);
        for file in [&doc, &blob] {
            let mode = std::fs::metadata(file)?.permissions().mode();
            assert_eq!(mode & 0o077, 0);
            assert_ne!(mode & 0o400, 0);
            std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o400))?;
        }
        save();
        for file in [doc, blob] {
            assert_eq!(std::fs::metadata(file)?.permissions().mode() & 0o777, 0o400);
        }
        Ok(())
    }
}
