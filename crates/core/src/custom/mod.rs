//! Personal cursor themes: Xcursor themes in the icons folder named
//! `mousex-custom-<name>`, added with [`add`] from a downloaded theme, built
//! from the user's own images, or put there by hand. They are not built from Mouse X data, so sync and remove
//! leave them alone; apply and reset treat them like any other mousex theme.
//! They are for the user's own desktop only.

mod archive;
mod images;
mod import;

pub use archive::is_archive;
pub use import::{add, remove};

use std::path::{Path, PathBuf};

use crate::decode::{Frame, IntSize, Pixmap};
use crate::error::{Error, Result};
use crate::model::PointerState;
use crate::render::SizedCursor;
use crate::{theme, xcursor};

pub const PREFIX: &str = "mousex-custom-";

/// Cursor files are read whole; real ones are a few MB at most.
const FILE_LIMIT: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct Custom {
    /// Folder name, also the theme name given to the desktop.
    pub slug: String,
    /// `Name=` from index.theme, else the folder name.
    pub title: String,
    pub dir: PathBuf,
    /// Nominal sizes of its default cursor, smallest first.
    pub sizes: Vec<u32>,
}

/// Every `mousex-custom-*` theme in `icons` that has a default cursor,
/// sorted by title.
pub fn list(icons: &Path) -> Vec<Custom> {
    let Ok(dir) = std::fs::read_dir(icons) else {
        return Vec::new();
    };
    let mut out: Vec<Custom> = dir
        .flatten()
        .filter_map(|e| {
            let slug = e.file_name().into_string().ok()?;
            if !slug.starts_with(PREFIX) || !theme::is_our_slug(&slug) {
                return None;
            }
            let dir = e.path();
            let images = read(&dir, PointerState::Arrow).ok()?;
            let mut sizes: Vec<u32> = images.iter().map(|i| i.nominal).collect();
            sizes.sort_unstable();
            sizes.dedup();
            let title = title(&dir).unwrap_or_else(|| slug.clone());
            Some(Custom {
                slug,
                title,
                dir,
                sizes,
            })
        })
        .collect();
    out.sort_by_key(|c| c.title.to_lowercase());
    out
}

fn title(dir: &Path) -> Option<String> {
    let text = crate::error::read_limited(&dir.join("index.theme"), 64 * 1024).ok()?;
    let text = String::from_utf8(text).ok()?;
    let name = text.lines().find_map(|l| l.strip_prefix("Name="))?.trim();
    (!name.is_empty()).then(|| name.chars().take(80).collect())
}

/// The images of one state's cursor file. A symlink may point to another
/// file of the same theme, never outside it.
fn read(dir: &Path, state: PointerState) -> Result<Vec<xcursor::Image>> {
    let cursors = dir.join("cursors");
    let path = cursors.join(theme::file_name(state));
    let real = path.canonicalize().map_err(|e| Error::io(&path, e))?;
    let root = cursors.canonicalize().map_err(|e| Error::io(&cursors, e))?;
    if !real.starts_with(&root) {
        return Err(Error::Invalid(format!(
            "{} points outside its theme",
            path.display()
        )));
    }
    let images = xcursor::decode(&crate::error::read_limited(&real, FILE_LIMIT)?)?;
    if images.is_empty() {
        return Err(Error::Invalid(format!("{} has no images", path.display())));
    }
    Ok(images)
}

/// One state of a custom theme for previews: all frames of the nominal
/// size closest to `longest` pixels (the next larger one if there is one).
pub fn preview(c: &Custom, state: PointerState, longest: u32) -> Result<SizedCursor> {
    let images = read(&c.dir, state)?;
    let side = |i: &xcursor::Image| i.width.max(i.height);
    let nominal = images
        .iter()
        .filter(|i| side(i) >= longest)
        .min_by_key(|i| side(i))
        .or_else(|| images.iter().max_by_key(|i| side(i)))
        .map(|i| i.nominal)
        .unwrap_or(0);
    let picked: Vec<&xcursor::Image> = images.iter().filter(|i| i.nominal == nominal).collect();
    let first = picked[0];
    let frames = picked
        .iter()
        .filter(|i| i.width == first.width && i.height == first.height)
        .map(|i| {
            Ok(Frame {
                pixmap: pixmap(i)?,
                delay_ms: i.delay_ms,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(SizedCursor {
        nominal,
        width: first.width,
        height: first.height,
        xhot: first.xhot,
        yhot: first.yhot,
        frames,
    })
}

/// Premultiplied ARGB words -> premultiplied RGBA pixmap.
fn pixmap(i: &xcursor::Image) -> Result<Pixmap> {
    let mut data = Vec::with_capacity(i.pixels.len() * 4);
    for &p in &i.pixels {
        let [b, g, r, a] = p.to_le_bytes();
        data.extend_from_slice(&[r, g, b, a]);
    }
    let size = IntSize::from_wh(i.width, i.height)
        .ok_or_else(|| Error::Invalid("bad image size".into()))?;
    Pixmap::from_vec(data, size).ok_or_else(|| Error::Invalid("bad pixel buffer".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::SizedCursor;

    fn cursor(nominal: u32, frames: usize) -> SizedCursor {
        let mut px = Pixmap::new(nominal, nominal).expect("pixmap");
        px.data_mut()[..4].copy_from_slice(&[10, 20, 30, 255]);
        SizedCursor {
            nominal,
            width: nominal,
            height: nominal,
            xhot: 1,
            yhot: 2,
            frames: (0..frames)
                .map(|_| Frame {
                    pixmap: px.clone(),
                    delay_ms: 70,
                })
                .collect(),
        }
    }

    fn make_theme(icons: &Path, slug: &str, name: &str) -> PathBuf {
        let dir = icons.join(slug);
        std::fs::create_dir_all(dir.join("cursors")).expect("dir");
        let data = xcursor::encode(&[cursor(24, 2), cursor(48, 2)]).expect("encode");
        std::fs::write(dir.join("cursors/left_ptr"), data).expect("write");
        std::os::unix::fs::symlink("left_ptr", dir.join("cursors/default")).expect("link");
        std::fs::write(
            dir.join("index.theme"),
            format!("[Icon Theme]\nName={name}\n"),
        )
        .expect("index");
        dir
    }

    #[test]
    fn lists_reads_and_picks_the_closest_size() {
        let tmp = tempfile::tempdir().expect("tmp");
        make_theme(tmp.path(), "mousex-custom-revenant", "Revenant");
        make_theme(tmp.path(), "mousex-hatsune", "Not custom");
        std::fs::create_dir_all(tmp.path().join("mousex-custom-empty")).expect("dir");

        let all = list(tmp.path());
        assert_eq!(all.len(), 1, "only custom themes with a default cursor");
        let c = &all[0];
        assert_eq!(
            (c.slug.as_str(), c.title.as_str()),
            ("mousex-custom-revenant", "Revenant")
        );
        assert_eq!(c.sizes, vec![24, 48]);

        let p = preview(c, PointerState::Arrow, 30).expect("preview");
        assert_eq!((p.nominal, p.frames.len(), p.xhot, p.yhot), (48, 2, 1, 2));
        // ARGB in the file comes back as the same RGBA pixel.
        assert_eq!(&p.frames[0].pixmap.data()[..4], &[10, 20, 30, 255]);
        assert_eq!(
            preview(c, PointerState::Arrow, 500)
                .expect("largest")
                .nominal,
            48
        );
    }

    #[test]
    fn a_link_out_of_the_theme_is_refused() {
        let tmp = tempfile::tempdir().expect("tmp");
        let dir = make_theme(tmp.path(), "mousex-custom-evil", "Evil");
        std::fs::write(tmp.path().join("outside"), b"Xcur").expect("write");
        std::fs::remove_file(dir.join("cursors/default")).expect("rm");
        std::os::unix::fs::symlink("../../outside", dir.join("cursors/default")).expect("link");
        assert!(list(tmp.path()).is_empty());
    }
}
