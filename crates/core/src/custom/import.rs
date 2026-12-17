//! Adding personal cursor themes: from a theme folder or a downloaded
//! archive. Every cursor is decoded before it is copied, links may only
//! point at other cursors of the same theme, and the theme is written in a
//! hidden folder and renamed into place.
//!
//! Themes made for X11 often only have the old names (`left_ptr`, `hand2`),
//! and newer ones only the CSS names (`default`, `pointer`); the missing
//! names of each group in `theme::NAMES` are added as links so every app
//! finds its cursor.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::{Custom, PREFIX, archive, images};
use crate::error::{Error, Result};
use crate::{theme, xcursor};

/// Themes found in one folder or archive.
const MAX_THEMES: usize = 32;
/// Cursor files (and links) in one theme.
const MAX_CURSORS: usize = 1000;
/// All cursor files of one theme together.
const MAX_THEME_BYTES: u64 = 256 * 1024 * 1024;
/// Folders visited while looking for themes.
const MAX_DIRS: usize = 5000;
const MAX_SEARCH_DEPTH: usize = 6;

/// A file name that stays in its folder: letters, digits, `_`, `-`, `.`,
/// `+`, not starting with a dot. Cursor names (including the hash names
/// some themes use) all fit.
pub(crate) fn plain_name(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && !s.starts_with('.')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'+'))
}

/// One cursor of a theme being added.
pub(crate) enum Cursor {
    /// An Xcursor file, already checked.
    File(Vec<u8>),
    /// Another cursor of the same theme, by name.
    Link(String),
}

/// A theme as read, before names are filled in.
pub(crate) struct Raw {
    pub title: String,
    /// Its folder name, which other themes use in `Inherits=`.
    pub folder: String,
    pub inherits: Vec<String>,
    pub files: BTreeMap<String, Vec<u8>>,
    pub links: BTreeMap<String, String>,
}

/// A theme ready to be written.
pub(crate) struct Theme {
    pub title: String,
    pub cursors: BTreeMap<String, Cursor>,
}

/// Add every cursor theme found in `src`, a folder or an archive. Returns
/// the themes added. Nothing is added when none is valid.
pub fn add(icons: &Path, src: &Path) -> Result<Vec<Custom>> {
    let meta = std::fs::metadata(src).map_err(|e| Error::io(src, e))?;
    let _unpacked;
    let root = if meta.is_dir() {
        src.to_path_buf()
    } else if archive::is_archive(src) {
        let tmp = tempfile::tempdir().map_err(|e| Error::io(std::env::temp_dir(), e))?;
        archive::unpack(src, tmp.path())?;
        let root = tmp.path().to_path_buf();
        _unpacked = tmp;
        root
    } else {
        return Err(Error::Other(format!(
            "{}: choose a cursor theme folder or a .tar.gz, .tar.xz, .tar.bz2 or .zip file",
            src.display()
        )));
    };

    let found = find(&root)?;
    let mut raws = Vec::new();
    let mut errors = Vec::new();
    for (dir, from_images) in &found.themes {
        let read = if *from_images {
            images::read(dir, title(dir), folder_name(dir))
        } else {
            read_theme(dir)
        };
        match read {
            Ok(t) => raws.push(t),
            Err(e) => errors.push(format!("{}: {e}", short(&root, dir))),
        }
    }
    inherit_within(&mut raws);
    let mut themes = Vec::new();
    for r in raws {
        let folder = r.folder.clone();
        match finish(r) {
            Ok(t) => themes.push(t),
            Err(e) => errors.push(format!("{folder}: {e}")),
        }
    }
    if themes.is_empty() {
        return Err(if let Some(e) = errors.into_iter().next() {
            Error::Other(e)
        } else if found.windows_cursors {
            Error::Other(
                "This has Windows cursors (.cur/.ani), not Linux ones; download the Linux \
                 (X11/Xcursor) version of the theme"
                    .into(),
            )
        } else {
            Error::Other(
                "No cursor theme found: expected a theme folder with a `cursors` folder inside, \
                 or images named after cursors (left_ptr.png, pointer.png, ...)"
                    .into(),
            )
        });
    }
    for e in errors {
        tracing::warn!("skipped {e}");
    }

    let mut added = Vec::new();
    for t in themes {
        let slug = free_slug(icons, &t.title)?;
        let dir = install(icons, &slug, &t)?;
        added.push(Custom {
            slug,
            title: t.title,
            sizes: super::read(&dir, crate::PointerState::Arrow)
                .map(|i| {
                    let mut s: Vec<u32> = i.iter().map(|i| i.nominal).collect();
                    s.sort_unstable();
                    s.dedup();
                    s
                })
                .unwrap_or_default(),
            dir,
        });
    }
    Ok(added)
}

/// Delete a personal theme. Only `mousex-custom-*` folders are touched.
pub fn remove(icons: &Path, slug: &str) -> Result<()> {
    if !slug.starts_with(PREFIX) {
        return Err(Error::Other(format!("{slug} is not a custom theme")));
    }
    theme::uninstall(icons, slug)
}

fn short(root: &Path, dir: &Path) -> String {
    let rel = dir.strip_prefix(root).unwrap_or(dir);
    if rel.as_os_str().is_empty() {
        root.file_name().map_or_else(
            || root.display().to_string(),
            |n| n.to_string_lossy().into(),
        )
    } else {
        rel.display().to_string()
    }
}

#[derive(Default)]
struct Found {
    /// Theme folders; `true` for a folder of images to build from.
    themes: Vec<(PathBuf, bool)>,
    windows_cursors: bool,
}

/// Folders that hold a theme: a `cursors` folder with at least one Xcursor
/// file, or images to build one from (see images.rs). Symlinked folders are
/// not followed.
fn find(root: &Path) -> Result<Found> {
    let mut found = Found::default();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    let mut visited = 0;
    while let Some((dir, depth)) = stack.pop() {
        visited += 1;
        if visited > MAX_DIRS {
            return Err(Error::Limit("too many folders to search".into()));
        }
        let kind = if has_xcursor(&dir.join("cursors")) {
            Some(false)
        } else if images::detect(&dir) {
            Some(true)
        } else {
            None
        };
        if let Some(from_images) = kind {
            found.themes.push((dir, from_images));
            if found.themes.len() > MAX_THEMES {
                return Err(Error::Limit(format!(
                    "more than {MAX_THEMES} themes; choose one theme folder"
                )));
            }
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() && depth < MAX_SEARCH_DEPTH {
                stack.push((e.path(), depth + 1));
            } else if ft.is_file() {
                let name = e.file_name().to_string_lossy().to_ascii_lowercase();
                found.windows_cursors |= name.ends_with(".cur") || name.ends_with(".ani");
            }
        }
    }
    found.themes.sort();
    Ok(found)
}

fn has_xcursor(cursors: &Path) -> bool {
    use std::io::Read;
    if !std::fs::symlink_metadata(cursors).is_ok_and(|m| m.is_dir()) {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(cursors) else {
        return false;
    };
    entries.flatten().take(MAX_CURSORS).any(|e| {
        let mut magic = [0u8; 4];
        e.file_type().is_ok_and(|t| t.is_file())
            && std::fs::File::open(e.path())
                .and_then(|mut f| f.read_exact(&mut magic))
                .is_ok()
            && &magic == b"Xcur"
    })
}

/// Read and check one theme folder.
fn read_theme(dir: &Path) -> Result<Raw> {
    let cursors_dir = dir.join("cursors");
    let mut files = BTreeMap::new();
    let mut links = BTreeMap::new();
    let mut bytes = 0u64;
    let entries = std::fs::read_dir(&cursors_dir).map_err(|e| Error::io(&cursors_dir, e))?;
    for (i, e) in entries.flatten().enumerate() {
        if i >= MAX_CURSORS {
            return Err(Error::Limit(format!("more than {MAX_CURSORS} cursors")));
        }
        let Some(name) = e
            .file_name()
            .to_str()
            .filter(|n| plain_name(n))
            .map(String::from)
        else {
            continue;
        };
        let path = e.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            let target = std::fs::read_link(&path).map_err(|e| Error::io(&path, e))?;
            if let Some(t) = target.to_str().filter(|t| plain_name(t)) {
                links.insert(name, t.to_string());
            }
        } else if meta.is_file() {
            bytes += meta.len();
            if bytes > MAX_THEME_BYTES {
                return Err(Error::Limit("theme is larger than 256 MB".into()));
            }
            let data = crate::error::read_limited(&path, super::FILE_LIMIT)?;
            // Only real cursor files are copied; anything else is dropped.
            if xcursor::decode(&data).is_ok_and(|i| !i.is_empty()) {
                files.insert(name, data);
            } else {
                tracing::debug!("skipping {}: not an Xcursor file", path.display());
            }
        }
    }
    let inherits = theme_value(dir, "Inherits")
        .map(|v| {
            v.split([',', ';'])
                .map(|s| s.trim().trim_matches('"').to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    Ok(Raw {
        title: title(dir),
        folder: folder_name(dir),
        inherits,
        files,
        links,
    })
}

fn folder_name(dir: &Path) -> String {
    dir.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Variants often inherit the cursors they do not change from a sibling
/// (phinger's left handed themes take the text cursor from the right
/// handed one). When that sibling came in the same download, copy those
/// cursors in, so the added theme is complete on its own.
fn inherit_within(raws: &mut [Raw]) {
    for i in 0..raws.len() {
        let parents: Vec<usize> = raws[i]
            .inherits
            .iter()
            .filter_map(|name| raws.iter().position(|r| &r.folder == name))
            .filter(|&j| j != i)
            .collect();
        for j in parents {
            let (files, links) = (raws[j].files.clone(), raws[j].links.clone());
            let child = &mut raws[i];
            let resolve = |name: &str| -> Option<String> {
                let mut cur = name.to_string();
                for _ in 0..8 {
                    if files.contains_key(&cur) {
                        return Some(cur);
                    }
                    cur = links.get(&cur)?.clone();
                }
                None
            };
            for name in files.keys().chain(links.keys()) {
                if child.files.contains_key(name) || child.links.contains_key(name) {
                    continue;
                }
                let Some(file) = resolve(name) else { continue };
                let data = files[&file].clone();
                if *name == file {
                    child.files.insert(file, data);
                } else if !child.files.contains_key(&file) && !child.links.contains_key(&file) {
                    child.files.insert(file.clone(), data);
                    child.links.insert(name.clone(), file);
                } else {
                    child.files.insert(name.clone(), data);
                }
            }
        }
    }
}

/// Resolve links to the file they end at, add the missing names of each
/// cursor group, and require an arrow.
pub(crate) fn finish(raw: Raw) -> Result<Theme> {
    let Raw {
        title,
        files,
        links,
        ..
    } = raw;
    let resolve = |name: &str| -> Option<String> {
        let mut cur = name.to_string();
        for _ in 0..8 {
            if files.contains_key(&cur) {
                return Some(cur);
            }
            cur = links.get(&cur)?.clone();
        }
        None
    };
    let mut cursors: BTreeMap<String, Cursor> = BTreeMap::new();
    for name in links.keys() {
        if let Some(target) = resolve(name).filter(|t| t != name) {
            cursors.insert(name.clone(), Cursor::Link(target));
        }
    }
    for (state_file, aliases) in theme::NAMES.iter().map(|(_, f, a)| (*f, *a)) {
        let group = std::iter::once(state_file).chain(aliases.iter().copied());
        let Some(have) = group.clone().find_map(resolve) else {
            continue;
        };
        for name in group {
            if !files.contains_key(name) && !cursors.contains_key(name) {
                cursors.insert(name.to_string(), Cursor::Link(have.clone()));
            }
        }
    }
    let has_arrow = files.contains_key("default") || cursors.contains_key("default");
    if !has_arrow {
        return Err(Error::Other("no arrow cursor (default or left_ptr)".into()));
    }
    for (name, data) in files {
        cursors.insert(name, Cursor::File(data));
    }
    Ok(Theme { title, cursors })
}

/// A `Key=` value from index.theme, else cursor.theme.
fn theme_value(dir: &Path, key: &str) -> Option<String> {
    let prefix = format!("{key}=");
    ["index.theme", "cursor.theme"].iter().find_map(|file| {
        let text = crate::error::read_limited(&dir.join(file), 64 * 1024).ok()?;
        let text = String::from_utf8_lossy(&text).into_owned();
        let v = text
            .lines()
            .find_map(|l| l.trim().strip_prefix(prefix.as_str()))?
            .trim()
            .trim_matches('"')
            .to_string();
        (!v.is_empty()).then_some(v)
    })
}

/// `Name=` from index.theme or cursor.theme, else the folder name.
fn title(dir: &Path) -> String {
    theme_value(dir, "Name")
        .and_then(|n| clean_title(&n))
        .or_else(|| clean_title(&folder_name(dir)))
        .unwrap_or_else(|| "Custom".into())
}

/// One line, no control characters, at most 80 characters.
pub(crate) fn clean_title(s: &str) -> Option<String> {
    let t: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(80)
        .collect();
    let t = t.trim();
    (!t.is_empty()).then(|| t.to_string())
}

/// `mousex-custom-<title>`, with `-2`, `-3`... if that is taken.
fn free_slug(icons: &Path, title: &str) -> Result<String> {
    let base = theme::slug(title, "x");
    // theme::slug gives "mousex-<name>-x"; keep only the name part.
    let name = base
        .strip_prefix(theme::PREFIX)
        .and_then(|s| s.strip_suffix("-x"))
        .filter(|s| !s.is_empty())
        .unwrap_or("theme");
    let name = name.strip_prefix("custom-").unwrap_or(name);
    for n in 1..100 {
        let slug = if n == 1 {
            format!("{PREFIX}{name}")
        } else {
            format!("{PREFIX}{name}-{n}")
        };
        if std::fs::symlink_metadata(icons.join(&slug)).is_err() {
            return Ok(slug);
        }
    }
    Err(Error::Other(format!(
        "too many custom themes named {title:?}"
    )))
}

/// Write `t` to `<icons>/<slug>` through a hidden temp folder.
pub(crate) fn install(icons: &Path, slug: &str, t: &Theme) -> Result<PathBuf> {
    if !theme::is_our_slug(slug) || !slug.starts_with(PREFIX) {
        return Err(Error::Other(format!("refusing theme name {slug:?}")));
    }
    std::fs::create_dir_all(icons).map_err(|e| Error::io(icons, e))?;
    let dest = icons.join(slug);
    let tmp = icons.join(format!(".{slug}.tmp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let result = write(&tmp, t).and_then(|()| {
        if std::fs::symlink_metadata(&dest).is_ok() {
            return Err(Error::Other(format!("{} already exists", dest.display())));
        }
        std::fs::rename(&tmp, &dest).map_err(|e| Error::io(&dest, e))
    });
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    result.map(|()| dest)
}

fn write(dir: &Path, t: &Theme) -> Result<()> {
    let cursors = dir.join("cursors");
    std::fs::create_dir_all(&cursors).map_err(|e| Error::io(&cursors, e))?;
    let index = format!(
        "[Icon Theme]\nName={}\nComment=Personal cursor theme, added with mousex-linux\nInherits=Adwaita\n",
        t.title
    );
    let path = dir.join("index.theme");
    std::fs::write(&path, index).map_err(|e| Error::io(&path, e))?;
    for (name, c) in &t.cursors {
        let path = cursors.join(name);
        match c {
            Cursor::File(data) => std::fs::write(&path, data),
            Cursor::Link(target) => std::os::unix::fs::symlink(target, &path),
        }
        .map_err(|e| Error::io(&path, e))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::{Frame, Pixmap};
    use crate::render::SizedCursor;

    pub(crate) fn xcur(nominal: u32) -> Vec<u8> {
        let px = Pixmap::new(nominal, nominal).expect("pixmap");
        xcursor::encode(&[SizedCursor {
            nominal,
            width: nominal,
            height: nominal,
            xhot: 0,
            yhot: 0,
            frames: vec![Frame {
                pixmap: px,
                delay_ms: 0,
            }],
        }])
        .expect("encode")
    }

    /// An X11-style theme: only legacy names, aliases as links.
    fn x11_theme(root: &Path, name: &str) -> PathBuf {
        let dir = root.join(name);
        let c = dir.join("cursors");
        std::fs::create_dir_all(&c).expect("dir");
        std::fs::write(c.join("left_ptr"), xcur(24)).expect("write");
        std::fs::write(c.join("hand2"), xcur(24)).expect("write");
        std::fs::write(c.join("notes.txt"), b"not a cursor").expect("write");
        std::os::unix::fs::symlink("left_ptr", c.join("top_left_arrow")).expect("link");
        std::os::unix::fs::symlink("/etc/passwd", c.join("xterm")).expect("link");
        std::fs::write(
            dir.join("index.theme"),
            format!("[Icon Theme]\nName=\"{name}\"\n"),
        )
        .expect("index");
        dir
    }

    #[test]
    fn adds_a_folder_and_fills_in_names() {
        let tmp = tempfile::tempdir().expect("tmp");
        let icons = tmp.path().join("icons");
        let src = x11_theme(tmp.path(), "My Glass");
        let added = add(&icons, &src).expect("add");
        assert_eq!(added.len(), 1);
        assert_eq!(
            (added[0].slug.as_str(), added[0].title.as_str()),
            ("mousex-custom-my-glass", "My Glass")
        );
        let c = added[0].dir.join("cursors");
        // CSS names now exist and point at the X11 files.
        for (name, target) in [
            ("default", "left_ptr"),
            ("pointer", "hand2"),
            ("arrow", "left_ptr"),
        ] {
            assert_eq!(
                std::fs::read_link(c.join(name)).expect(name).to_str(),
                Some(target)
            );
        }
        assert!(
            !c.join("notes.txt").exists(),
            "non-cursor files are dropped"
        );
        assert!(
            std::fs::symlink_metadata(c.join("xterm")).is_err(),
            "outside link dropped"
        );
        assert_eq!(super::super::list(&icons).len(), 1);

        // Adding again picks a new name instead of replacing.
        let again = add(&icons, &src).expect("again");
        assert_eq!(again[0].slug, "mousex-custom-my-glass-2");

        remove(&icons, "mousex-custom-my-glass").expect("remove");
        assert!(!icons.join("mousex-custom-my-glass").exists());
        assert!(
            remove(&icons, "mousex-hatsune").is_err(),
            "only custom themes"
        );
    }

    #[test]
    fn adds_every_theme_of_an_archive() {
        let tmp = tempfile::tempdir().expect("tmp");
        let pack = tmp.path().join("pack");
        x11_theme(&pack, "Light");
        x11_theme(&pack, "Dark");
        let archive = tmp.path().join("pack.tar.gz");
        let gz = flate2::write::GzEncoder::new(
            std::fs::File::create(&archive).expect("create"),
            flate2::Compression::fast(),
        );
        let mut b = tar::Builder::new(gz);
        b.follow_symlinks(false);
        b.append_dir_all("pack", &pack).expect("append");
        b.into_inner().expect("tar").finish().expect("gz");

        let icons = tmp.path().join("icons");
        let added = add(&icons, &archive).expect("add");
        let titles: Vec<&str> = added.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, ["Dark", "Light"]);
    }

    #[test]
    fn a_variant_gets_the_cursors_it_inherits() {
        let tmp = tempfile::tempdir().expect("tmp");
        let pack = tmp.path().join("pack");
        x11_theme(&pack, "base");
        let left = pack.join("base-left/cursors");
        std::fs::create_dir_all(&left).expect("dir");
        std::fs::write(left.join("left_ptr"), xcur(32)).expect("write");
        std::fs::write(
            pack.join("base-left/index.theme"),
            "[Icon Theme]\nName=Base Left\nInherits=\"base\"\n",
        )
        .expect("index");
        let icons = tmp.path().join("icons");
        let added = add(&icons, &pack).expect("add");
        let left = added.iter().find(|c| c.title == "Base Left").expect("left");
        let c = left.dir.join("cursors");
        assert!(c.join("hand2").is_file(), "hand2 copied from base");
        assert!(c.join("pointer").exists(), "and its CSS name added");
        assert_eq!(left.sizes, vec![32], "its own arrow is kept");
    }

    #[test]
    fn explains_what_is_wrong() {
        let tmp = tempfile::tempdir().expect("tmp");
        let icons = tmp.path().join("icons");
        let win = tmp.path().join("win");
        std::fs::create_dir_all(&win).expect("dir");
        std::fs::write(win.join("Normal.cur"), b"\0\0\x02\0").expect("write");
        let err = add(&icons, &win).expect_err("windows");
        assert!(err.to_string().contains("Windows cursors"), "{err}");

        let no_arrow = tmp.path().join("noarrow/cursors");
        std::fs::create_dir_all(&no_arrow).expect("dir");
        std::fs::write(no_arrow.join("hand2"), xcur(24)).expect("write");
        let err = add(&icons, &tmp.path().join("noarrow")).expect_err("no arrow");
        assert!(err.to_string().contains("no arrow"), "{err}");
        assert!(!icons.exists() || std::fs::read_dir(&icons).expect("ls").next().is_none());
    }
}
