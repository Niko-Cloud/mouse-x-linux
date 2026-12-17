//! Unpacking downloaded cursor themes: .tar, .tar.gz, .tar.xz, .tar.bz2
//! and .zip.
//!
//! Archives come from the internet, so unpacking is strict:
//! - entry paths must be plain relative paths (no `/`, no `..`), or the
//!   whole archive is refused;
//! - only folders, files and symlinks to a plain name in the same folder
//!   (how cursor themes alias one cursor to another) are unpacked; other
//!   links, devices and the like are skipped;
//! - files are never written through something that already exists;
//! - entry count, file size and total size are capped, so a small archive
//!   cannot unpack into gigabytes.

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Component, Path, PathBuf};

use crate::error::{Error, Result};

const MAX_ENTRIES: usize = 20_000;
const MAX_FILE: u64 = 64 * 1024 * 1024;
const MAX_TOTAL: u64 = 512 * 1024 * 1024;
const MAX_DEPTH: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Tar,
    TarGz,
    TarXz,
    TarBz2,
    Zip,
}

fn kind(path: &Path) -> Option<Kind> {
    let name = path.file_name()?.to_str()?.to_ascii_lowercase();
    let ends = |exts: &[&str]| exts.iter().any(|e| name.ends_with(e));
    Some(if ends(&[".tar.gz", ".tgz"]) {
        Kind::TarGz
    } else if ends(&[".tar.xz", ".txz"]) {
        Kind::TarXz
    } else if ends(&[".tar.bz2", ".tbz2", ".tbz"]) {
        Kind::TarBz2
    } else if ends(&[".tar"]) {
        Kind::Tar
    } else if ends(&[".zip"]) {
        Kind::Zip
    } else {
        return None;
    })
}

/// True for file names this module can unpack.
pub fn is_archive(path: &Path) -> bool {
    kind(path).is_some()
}

/// Unpack `archive` into the empty folder `dest`.
pub fn unpack(archive: &Path, dest: &Path) -> Result<()> {
    let kind = kind(archive).ok_or_else(|| {
        Error::Other(format!(
            "{}: not a .tar.gz, .tar.xz, .tar.bz2, .tar or .zip file",
            archive.display()
        ))
    })?;
    let file = File::open(archive).map_err(|e| Error::io(archive, e))?;
    let mut out = Writer::new(dest);
    let read = BufReader::new(file);
    match kind {
        Kind::Tar => untar(read, &mut out),
        Kind::TarGz => untar(flate2::read::GzDecoder::new(read), &mut out),
        Kind::TarXz => untar(lzma_rust2::XzReader::new(read, true), &mut out),
        Kind::TarBz2 => untar(bzip2::read::MultiBzDecoder::new(read), &mut out),
        Kind::Zip => unzip(read, &mut out),
    }
    .map_err(|e| match e {
        Error::Io { source, .. }
            if matches!(
                source.kind(),
                std::io::ErrorKind::InvalidData | std::io::ErrorKind::UnexpectedEof
            ) =>
        {
            Error::Other(format!(
                "{} is damaged or incomplete; try downloading it again",
                archive.display()
            ))
        }
        e => e,
    })
}

fn untar(read: impl Read, out: &mut Writer) -> Result<()> {
    let bad = |e: std::io::Error| Error::Other(format!("archive: {e}"));
    let mut tar = tar::Archive::new(read);
    for entry in tar.entries().map_err(bad)? {
        let mut entry = entry.map_err(bad)?;
        out.count()?;
        let path = entry.path().map_err(bad)?.into_owned();
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            out.dir(&path)?;
        } else if kind.is_file() {
            out.file(&path, &mut entry)?;
        } else if kind.is_symlink()
            && let Some(target) = entry.link_name().map_err(bad)?
        {
            out.link(&path, &target.to_string_lossy())?;
        }
        // Hard links, devices, fifos: never needed by a cursor theme.
    }
    Ok(())
}

fn unzip(read: BufReader<File>, out: &mut Writer) -> Result<()> {
    let bad = |e: zip::result::ZipError| Error::Other(format!("zip: {e}"));
    let mut zip = zip::ZipArchive::new(read).map_err(bad)?;
    for i in 0..zip.len() {
        out.count()?;
        let mut entry = zip.by_index(i).map_err(bad)?;
        // enclosed_name() is None for absolute paths and `..`.
        let path = entry.enclosed_name().ok_or_else(|| {
            Error::Other(format!(
                "zip entry {} is unsafe",
                String::from_utf8_lossy(entry.name_raw())
            ))
        })?;
        if entry.is_dir() {
            out.dir(&path)?;
        } else if entry.is_symlink() {
            let mut target = String::new();
            entry
                .by_ref()
                .take(256)
                .read_to_string(&mut target)
                .map_err(|e| Error::Other(format!("zip: {e}")))?;
            out.link(&path, &target)?;
        } else {
            out.file(&path, &mut entry)?;
        }
    }
    Ok(())
}

/// Writes entries under `root`, enforcing the rules above.
struct Writer<'a> {
    root: &'a Path,
    entries: usize,
    total: u64,
}

impl<'a> Writer<'a> {
    fn new(root: &'a Path) -> Self {
        Writer {
            root,
            entries: 0,
            total: 0,
        }
    }

    fn count(&mut self) -> Result<()> {
        self.entries += 1;
        if self.entries > MAX_ENTRIES {
            return Err(Error::Limit(format!(
                "archive has more than {MAX_ENTRIES} entries"
            )));
        }
        Ok(())
    }

    /// `rel` as a path under root, or an error if it could leave root.
    /// `None` for the archive's own top entry (`./`).
    fn place(&self, rel: &Path) -> Result<Option<PathBuf>> {
        let mut out = self.root.to_path_buf();
        let mut depth = 0;
        for c in rel.components() {
            match c {
                Component::Normal(part) => {
                    out.push(part);
                    depth += 1;
                }
                Component::CurDir => {}
                _ => {
                    return Err(Error::Other(format!(
                        "archive entry {} is unsafe",
                        rel.display()
                    )));
                }
            }
        }
        if depth > MAX_DEPTH {
            return Err(Error::Limit(format!(
                "archive entry {} is nested too deeply",
                rel.display()
            )));
        }
        Ok((depth > 0).then_some(out))
    }

    fn dir(&mut self, rel: &Path) -> Result<()> {
        if let Some(path) = self.place(rel)? {
            std::fs::create_dir_all(&path).map_err(|e| Error::io(&path, e))?;
        }
        Ok(())
    }

    fn file(&mut self, rel: &Path, data: &mut impl Read) -> Result<()> {
        let Some(path) = self.place(rel)? else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
        }
        // create_new: never write through an existing file or symlink.
        let mut file = match File::options().write(true).create_new(true).open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Ok(()),
            Err(e) => return Err(Error::io(&path, e)),
        };
        let left = MAX_TOTAL - self.total;
        let cap = MAX_FILE.min(left);
        let n =
            std::io::copy(&mut data.take(cap + 1), &mut file).map_err(|e| Error::io(&path, e))?;
        if n > cap {
            return Err(Error::Limit(if cap == MAX_FILE {
                format!("{} is larger than {MAX_FILE} bytes", rel.display())
            } else {
                format!("archive unpacks to more than {MAX_TOTAL} bytes")
            }));
        }
        self.total += n;
        Ok(())
    }

    /// Only links to a sibling by plain name, the way cursor themes alias
    /// cursors (`arrow -> left_ptr`). Such a link can never point outside.
    fn link(&mut self, rel: &Path, target: &str) -> Result<()> {
        if !super::import::plain_name(target) {
            tracing::debug!("skipping link {} -> {target}", rel.display());
            return Ok(());
        }
        let Some(path) = self.place(rel)? else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
        }
        match std::os::unix::fs::symlink(target, &path) {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => Err(Error::io(&path, e)),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tar_with(entries: &[(&str, tar::EntryType, &[u8], Option<&str>)]) -> Vec<u8> {
        let mut b = tar::Builder::new(Vec::new());
        for (path, kind, data, link) in entries {
            let mut h = tar::Header::new_gnu();
            h.set_entry_type(*kind);
            h.set_size(data.len() as u64);
            h.set_mode(0o644);
            if let Some(l) = link {
                h.set_link_name(l).expect("link");
            }
            // set_path refuses `..`, so write the raw name like a hostile tool would.
            let name = &mut h.as_old_mut().name;
            name[..path.len()].copy_from_slice(path.as_bytes());
            h.set_cksum();
            b.append(&h, *data).expect("append");
        }
        b.into_inner().expect("tar")
    }

    fn unpack_tar(bytes: &[u8]) -> (tempfile::TempDir, Result<()>) {
        let tmp = tempfile::tempdir().expect("tmp");
        let file = tmp.path().join("t.tar");
        std::fs::write(&file, bytes).expect("write");
        let dest = tmp.path().join("out");
        std::fs::create_dir(&dest).expect("dir");
        let r = unpack(&file, &dest);
        (tmp, r)
    }

    #[test]
    fn unpacks_files_and_sibling_links() {
        use tar::EntryType as T;
        let (tmp, r) = unpack_tar(&tar_with(&[
            ("theme/cursors/left_ptr", T::Regular, b"Xcur", None),
            ("theme/cursors/arrow", T::Symlink, b"", Some("left_ptr")),
            (
                "theme/cursors/evil",
                T::Symlink,
                b"",
                Some("../../../etc/passwd"),
            ),
            ("theme/cursors/abs", T::Symlink, b"", Some("/etc/passwd")),
        ]));
        r.expect("unpack");
        let c = tmp.path().join("out/theme/cursors");
        assert_eq!(std::fs::read(c.join("arrow")).expect("read"), b"Xcur");
        assert!(!c.join("evil").exists() && !c.join("abs").exists());
    }

    #[test]
    fn refuses_paths_that_leave_the_folder() {
        use tar::EntryType as T;
        let (tmp, r) = unpack_tar(&tar_with(&[("../escape", T::Regular, b"x", None)]));
        assert!(matches!(r, Err(Error::Other(_))), "{r:?}");
        assert!(!tmp.path().join("escape").exists());
    }

    #[test]
    fn never_writes_through_a_link() {
        use tar::EntryType as T;
        let (tmp, r) = unpack_tar(&tar_with(&[
            ("a", T::Regular, b"first", None),
            ("b", T::Symlink, b"", Some("a")),
            ("b", T::Regular, b"second", None),
        ]));
        r.expect("unpack");
        assert_eq!(
            std::fs::read(tmp.path().join("out/a")).expect("read"),
            b"first"
        );
    }

    #[test]
    fn zip_round_trip_and_unknown_types() {
        let tmp = tempfile::tempdir().expect("tmp");
        let path = tmp.path().join("t.zip");
        let mut z = zip::ZipWriter::new(File::create(&path).expect("create"));
        z.start_file(
            "pack/cursors/left_ptr",
            zip::write::SimpleFileOptions::default(),
        )
        .expect("start");
        std::io::Write::write_all(&mut z, b"Xcur").expect("write");
        z.finish().expect("finish");
        let dest = tmp.path().join("out");
        std::fs::create_dir(&dest).expect("dir");
        unpack(&path, &dest).expect("unpack");
        assert!(dest.join("pack/cursors/left_ptr").is_file());

        assert!(matches!(
            unpack(&tmp.path().join("x.rar"), &dest),
            Err(Error::Other(_))
        ));
    }
}
