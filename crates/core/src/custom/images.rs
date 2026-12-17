//! Building a personal theme from images, in the two layouts people use:
//!
//! 1. **xcursorgen configs**, the classic X11 way (the X.org whiteglass,
//!    redglass and handhelds sources look like this). `<name>.cfg` has one
//!    line per image: `size xhot yhot file.png [delay_ms]`. Several lines
//!    with the same size make an animation. Sizes and hotspots are used as
//!    written.
//!
//! 2. **Plain images** named after the cursor: `left_ptr.png`, `pointer.gif`
//!    (animated GIFs play), or numbered frames `wait-01.png`, `wait-02.png`.
//!    Transparent borders are cropped, the hotspot is guessed from the shape
//!    (the tip for arrows, the top for hands, the middle for the rest), and
//!    every standard size is rendered.
//!
//! Images go through the same limited decoders as skins.

use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path, PathBuf};

use rayon::prelude::*;

use super::import::{Raw, plain_name};
use crate::convert::DEFAULT_SIZES;
use crate::decode::{Animation, Frame, Pixmap, decode_image};
use crate::error::{Error, Result};
use crate::model::PointerState;
use crate::render::{self, SizedCursor};
use crate::{limits, theme, xcursor};

const MAX_IMAGE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_CFG_LINES: usize = 4096;
const MAX_CURSORS: usize = 500;
/// Delay between numbered frames, which carry no timing of their own.
const FRAME_DELAY_MS: u32 = 50;

/// True if `dir` looks like a theme made of images.
pub(crate) fn detect(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().take(5000).any(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(stem) = name.strip_suffix(".cfg") {
            return plain_name(stem);
        }
        image_name(&name).is_some_and(|(cursor, _)| state_of(&cursor).is_some())
    })
}

/// Build every cursor found in `dir`.
pub(crate) fn read(dir: &Path, title: String, folder: String) -> Result<Raw> {
    let mut cfgs = Vec::new();
    let mut groups: BTreeMap<String, Vec<(u32, PathBuf)>> = BTreeMap::new();
    let entries = std::fs::read_dir(dir).map_err(|e| Error::io(dir, e))?;
    for e in entries.flatten() {
        if !e.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(stem) = name.strip_suffix(".cfg").filter(|s| plain_name(s)) {
            cfgs.push((stem.to_string(), e.path()));
        } else if let Some((cursor, frame)) = image_name(&name) {
            groups.entry(cursor).or_default().push((frame, e.path()));
        }
    }
    // A folder with configs is an xcursorgen source: its PNGs are named by
    // size (left_ptr-24.png), not by frame, so only the configs count.
    let jobs: Vec<(String, Job)> = if cfgs.is_empty() {
        groups
            .into_iter()
            .map(|(name, mut frames)| {
                frames.sort();
                (name, Job::Images(frames))
            })
            .collect()
    } else {
        cfgs.into_iter().map(|(n, p)| (n, Job::Cfg(p))).collect()
    };
    if jobs.len() > MAX_CURSORS {
        return Err(Error::Limit(format!("more than {MAX_CURSORS} cursors")));
    }

    let built: Vec<(String, Result<Vec<u8>>)> = jobs
        .into_par_iter()
        .map(|(name, job)| {
            let r = match job {
                Job::Cfg(path) => from_cfg(dir, &path),
                Job::Images(frames) => from_images(&name, &frames),
            };
            (name, r)
        })
        .collect();
    let mut files = BTreeMap::new();
    let mut first_err = None;
    let mut skipped = 0;
    for (name, r) in built {
        match r {
            Ok(data) => {
                files.insert(name, data);
            }
            Err(e) => {
                tracing::debug!("skipping cursor {name}: {e}");
                skipped += 1;
                first_err.get_or_insert(format!("{name}: {e}"));
            }
        }
    }
    if skipped > 0 && !files.is_empty() {
        tracing::warn!(
            "{folder}: skipped {skipped} cursors that could not be built (-vv shows why)"
        );
    }
    if files.is_empty() {
        return Err(Error::Other(
            first_err.unwrap_or_else(|| "no usable images".into()),
        ));
    }
    Ok(Raw {
        title,
        folder,
        inherits: Vec::new(),
        files,
        links: BTreeMap::new(),
    })
}

enum Job {
    Cfg(PathBuf),
    Images(Vec<(u32, PathBuf)>),
}

/// `wait-03.png` -> ("wait", 3); `left_ptr.png` -> ("left_ptr", 0).
fn image_name(file: &str) -> Option<(String, u32)> {
    let lower = file.to_ascii_lowercase();
    let stem = lower
        .strip_suffix(".png")
        .or_else(|| lower.strip_suffix(".gif"))
        .map(|_| &file[..file.len() - 4])?;
    if let Some((base, n)) = stem.rsplit_once('-')
        && (1..=4).contains(&n.len())
        && n.bytes().all(|b| b.is_ascii_digit())
        && plain_name(base)
    {
        return Some((base.to_string(), n.parse().ok()?));
    }
    plain_name(stem).then(|| (stem.to_string(), 0))
}

fn state_of(name: &str) -> Option<PointerState> {
    theme::NAMES
        .iter()
        .find(|(_, file, aliases)| *file == name || aliases.contains(&name))
        .map(|(s, _, _)| *s)
}

fn load(path: &Path) -> Result<Animation> {
    decode_image(&crate::error::read_limited(path, MAX_IMAGE_BYTES)?)
}

/// One xcursorgen config into an Xcursor file.
fn from_cfg(dir: &Path, cfg: &Path) -> Result<Vec<u8>> {
    let text = crate::error::read_limited(cfg, 256 * 1024)?;
    let text = String::from_utf8_lossy(&text);
    let mut sizes: BTreeMap<u32, Vec<Placed>> = BTreeMap::new();
    let mut cache: HashMap<PathBuf, Pixmap> = HashMap::new();
    for (i, line) in text.lines().enumerate() {
        if i >= MAX_CFG_LINES {
            return Err(Error::Limit("config is too long".into()));
        }
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let bad = || {
            Error::Other(format!(
                "line {}: expected `size xhot yhot file.png [delay]`",
                i + 1
            ))
        };
        let f: Vec<&str> = line.split_whitespace().collect();
        let [size, xhot, yhot, file, rest @ ..] = f.as_slice() else {
            return Err(bad());
        };
        let num = |s: &str| s.parse::<u32>().map_err(|_| bad());
        let (size, xhot, yhot) = (num(size)?, num(xhot)?, num(yhot)?);
        let delay = rest.first().map(|d| num(d)).transpose()?.unwrap_or(0);
        if size == 0 || size > limits::MAX_IMAGE_SIDE {
            return Err(bad());
        }
        let path = inside(dir, file).ok_or_else(|| {
            Error::Other(format!(
                "line {}: {file} is outside the theme folder",
                i + 1
            ))
        })?;
        let pixmap = match cache.get(&path) {
            Some(p) => p.clone(),
            None => {
                let p = load(&path)?.frames.swap_remove(0).pixmap;
                cache.insert(path, p.clone());
                p
            }
        };
        let (w, h) = (pixmap.width(), pixmap.height());
        let frames = sizes.entry(size).or_default();
        if frames.len() >= limits::MAX_FRAMES {
            return Err(Error::Limit("too many frames".into()));
        }
        frames.push(Placed {
            pixmap,
            xhot: xhot.min(w - 1),
            yhot: yhot.min(h - 1),
            delay_ms: delay,
        });
    }
    if sizes.is_empty() {
        return Err(Error::Other("config has no images".into()));
    }
    let sizes = sizes
        .into_iter()
        .map(|(nominal, frames)| align(nominal, frames))
        .collect::<Result<Vec<_>>>()?;
    xcursor::encode(&sizes)
}

/// One config line: an image and its own hotspot.
struct Placed {
    pixmap: Pixmap,
    xhot: u32,
    yhot: u32,
    delay_ms: u32,
}

/// xcursorgen lets the frames of one size differ in size and hotspot (the
/// X.org watch cursors switch between an arrow and a wider arrow with a
/// watch). Xcursor readers expect one size per animation, so every frame is
/// drawn on a shared canvas with the hotspots lined up.
fn align(nominal: u32, frames: Vec<Placed>) -> Result<SizedCursor> {
    use resvg::tiny_skia::{PixmapPaint, Transform};
    let xhot = frames.iter().map(|f| f.xhot).max().unwrap_or(0);
    let yhot = frames.iter().map(|f| f.yhot).max().unwrap_or(0);
    let width = frames
        .iter()
        .map(|f| xhot - f.xhot + f.pixmap.width())
        .max()
        .unwrap_or(1);
    let height = frames
        .iter()
        .map(|f| yhot - f.yhot + f.pixmap.height())
        .max()
        .unwrap_or(1);
    crate::decode::check_size(width, height)?;
    let frames = frames
        .into_iter()
        .map(|f| {
            let same = (f.pixmap.width(), f.pixmap.height(), f.xhot, f.yhot)
                == (width, height, xhot, yhot);
            let pixmap = if same {
                f.pixmap
            } else {
                let mut canvas =
                    Pixmap::new(width, height).ok_or_else(|| Error::Other("bad size".into()))?;
                canvas.draw_pixmap(
                    (xhot - f.xhot) as i32,
                    (yhot - f.yhot) as i32,
                    f.pixmap.as_ref(),
                    &PixmapPaint::default(),
                    Transform::identity(),
                    None,
                );
                canvas
            };
            Ok(Frame {
                pixmap,
                delay_ms: f.delay_ms,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(SizedCursor {
        nominal,
        width,
        height,
        xhot,
        yhot,
        frames,
    })
}

/// `file` relative to `dir`, with no way out of it.
fn inside(dir: &Path, file: &str) -> Option<PathBuf> {
    let rel = Path::new(file);
    let ok = rel.components().count() <= 4
        && rel.components().all(|c| matches!(c, Component::Normal(_)));
    ok.then(|| dir.join(rel))
}

/// One image, an animated GIF, or numbered frames into an Xcursor file.
fn from_images(name: &str, frames: &[(u32, PathBuf)]) -> Result<Vec<u8>> {
    let anim = if let [(_, path)] = frames {
        load(path)?
    } else {
        if frames.len() > limits::MAX_FRAMES {
            return Err(Error::Limit("too many frames".into()));
        }
        let mut out: Vec<Frame> = Vec::with_capacity(frames.len());
        for (_, path) in frames {
            let pixmap = load(path)?.frames.swap_remove(0).pixmap;
            if let Some(first) = out.first()
                && (first.pixmap.width(), first.pixmap.height())
                    != (pixmap.width(), pixmap.height())
            {
                return Err(Error::Other("frames differ in size".into()));
            }
            out.push(Frame {
                pixmap,
                delay_ms: FRAME_DELAY_MS,
            });
        }
        Animation { frames: out }
    };
    let anim = crop(render::tidy(anim, limits::MAX_FRAMES))?;
    let hot = hotspot(&anim.frames[0].pixmap, state_of(name));
    let sizes = DEFAULT_SIZES
        .iter()
        .map(|&s| render::fit(&anim, s, hot, true))
        .collect::<Result<Vec<_>>>()?;
    xcursor::encode(&sizes)
}

/// Cut away the transparent border all frames share.
fn crop(anim: Animation) -> Result<Animation> {
    let (w, h) = (anim.width(), anim.height());
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for f in &anim.frames {
        for (i, px) in f.pixmap.pixels().iter().enumerate() {
            if px.alpha() > 0 {
                let (x, y) = (i as u32 % w, i as u32 / w);
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            }
        }
    }
    if x0 > x1 {
        return Err(Error::Other("image is fully transparent".into()));
    }
    if (x0, y0, x1, y1) == (0, 0, w - 1, h - 1) {
        return Ok(anim);
    }
    let rect = resvg::tiny_skia::IntRect::from_xywh(x0 as i32, y0 as i32, x1 - x0 + 1, y1 - y0 + 1)
        .ok_or_else(|| Error::Other("bad crop".into()))?;
    let frames = anim
        .frames
        .into_iter()
        .map(|f| {
            let pixmap = f
                .pixmap
                .clone_rect(rect)
                .ok_or_else(|| Error::Other("bad crop".into()))?;
            Ok(Frame {
                pixmap,
                delay_ms: f.delay_ms,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Animation { frames })
}

/// Hotspot (0..1) guessed from the shape, since plain images carry none:
/// the tip of an arrow (the solid pixel closest to the top left corner),
/// the top of a hand, the middle of everything else. Busy and forbidden
/// cursors are often an arrow with a badge: when the shape starts right at
/// the corner, the tip wins there too.
fn hotspot(p: &Pixmap, state: Option<PointerState>) -> (f32, f32) {
    use PointerState as S;
    let (w, h) = (p.width(), p.height());
    let solid = |i: usize| p.pixels()[i].alpha() >= 128;
    let norm = |x: u32, y: u32| (x as f32 / w as f32, y as f32 / h as f32);
    let tip = || {
        (0..(w * h) as usize)
            .filter(|&i| solid(i))
            .map(|i| (i as u32 % w, i as u32 / w))
            .min_by_key(|&(x, y)| (x + y, y))
            .map_or((0.0, 0.0), |(x, y)| norm(x, y))
    };
    match state {
        None | Some(S::Arrow | S::Busy | S::WhatsThis) => tip(),
        Some(S::PointingHand | S::UpArrow) => {
            let top = (0..h).find(|&y| (0..w).any(|x| solid((y * w + x) as usize)));
            top.map_or((0.5, 0.0), |y| {
                let xs: Vec<u32> = (0..w).filter(|&x| solid((y * w + x) as usize)).collect();
                norm(xs[xs.len() / 2], y)
            })
        }
        Some(S::Wait | S::Forbidden) => {
            let t = tip();
            if t.0 + t.1 < 0.2 { t } else { (0.5, 0.5) }
        }
        Some(_) => (0.5, 0.5),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::raster::tests::png_bytes;

    #[test]
    fn names() {
        assert_eq!(image_name("left_ptr.png"), Some(("left_ptr".into(), 0)));
        assert_eq!(image_name("wait-07.PNG"), Some(("wait".into(), 7)));
        assert_eq!(image_name("pointer.gif"), Some(("pointer".into(), 0)));
        assert_eq!(image_name("notes.txt"), None);
        assert_eq!(image_name(".hidden.png"), None);
    }

    #[test]
    fn plain_images_are_cropped_and_get_a_hotspot() {
        let tmp = tempfile::tempdir().expect("tmp");
        let dir = tmp.path();
        // A 40x40 picture with a solid 10x20 block at (12, 8).
        let mut px = vec![0u8; 40 * 40 * 4];
        for y in 8..28 {
            for x in 12..22 {
                px[(y * 40 + x) * 4..][..4].copy_from_slice(&[200, 50, 50, 255]);
            }
        }
        let png = {
            let mut out = Vec::new();
            image::RgbaImage::from_raw(40, 40, px)
                .expect("img")
                .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
                .expect("png");
            out
        };
        std::fs::write(dir.join("left_ptr.png"), &png).expect("write");
        std::fs::write(dir.join("wait-01.png"), &png).expect("write");
        std::fs::write(dir.join("wait-02.png"), png_bytes(40, 40, [0, 0, 255, 255])).expect("w");
        assert!(detect(dir));

        let raw = read(dir, "T".into(), "t".into()).expect("read");
        let arrow = xcursor::decode(&raw.files["left_ptr"]).expect("decode");
        let at24 = arrow.iter().find(|i| i.nominal == 24).expect("24");
        // Cropped to the block (10x20 -> 12x24 at size 24), hotspot at its corner.
        assert_eq!(
            (at24.width, at24.height, at24.xhot, at24.yhot),
            (12, 24, 0, 0)
        );
        let wait = xcursor::decode(&raw.files["wait"]).expect("decode");
        assert_eq!(
            wait.iter().filter(|i| i.nominal == 24).count(),
            2,
            "two frames"
        );
        assert_eq!(wait[0].delay_ms, FRAME_DELAY_MS);
    }

    #[test]
    fn badge_cursors_point_with_their_tip() {
        // A solid square starts at the corner: arrow with a badge.
        let full = Pixmap::from_vec(vec![255; 10 * 10 * 4], int_size(10, 10)).expect("px");
        assert_eq!(hotspot(&full, Some(PointerState::Forbidden)), (0.0, 0.0));
        // A ring: nothing near the corner, so the middle.
        let mut ring = Pixmap::new(10, 10).expect("px");
        for (i, px) in ring
            .data_mut()
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .enumerate()
        {
            let (x, y) = ((i % 10) as f32 - 4.5, (i / 10) as f32 - 4.5);
            if (x * x + y * y).sqrt() > 3.0 && (x * x + y * y).sqrt() < 4.6 {
                *px = [255; 4];
            }
        }
        assert_eq!(hotspot(&ring, Some(PointerState::Forbidden)), (0.5, 0.5));
        assert_eq!(hotspot(&ring, Some(PointerState::Cross)), (0.5, 0.5));
    }

    fn int_size(w: u32, h: u32) -> crate::decode::IntSize {
        crate::decode::IntSize::from_wh(w, h).expect("size")
    }

    #[test]
    fn xcursorgen_configs_are_used_as_written() {
        let tmp = tempfile::tempdir().expect("tmp");
        let dir = tmp.path();
        std::fs::write(dir.join("a-16.png"), png_bytes(16, 16, [9, 9, 9, 255])).expect("w");
        std::fs::write(dir.join("b-16.png"), png_bytes(16, 16, [1, 1, 1, 255])).expect("w");
        std::fs::write(dir.join("a-32.png"), png_bytes(32, 32, [9, 9, 9, 255])).expect("w");
        std::fs::write(
            dir.join("watch.cfg"),
            "# comment\n16 7 4 a-16.png 200\n16 7 4 b-16.png 200\n32 14 8 a-32.png 200\n",
        )
        .expect("w");
        std::fs::write(dir.join("wide-16.png"), png_bytes(24, 16, [5, 5, 5, 255])).expect("w");
        std::fs::write(
            dir.join("left_ptr_watch.cfg"),
            "16 2 2 wide-16.png 500\n16 4 3 a-16.png 500\n",
        )
        .expect("w");
        std::fs::write(dir.join("evil.cfg"), "16 0 0 ../../etc/passwd\n").expect("w");
        assert!(detect(dir));
        let raw = read(dir, "T".into(), "t".into()).expect("read");
        assert!(
            !raw.files.contains_key("evil"),
            "a path out of the folder is refused"
        );
        let imgs = xcursor::decode(&raw.files["watch"]).expect("decode");
        let got: Vec<(u32, u32, u32, u32)> = imgs
            .iter()
            .map(|i| (i.nominal, i.xhot, i.yhot, i.delay_ms))
            .collect();
        assert_eq!(got, [(16, 7, 4, 200), (16, 7, 4, 200), (32, 14, 8, 200)]);
        // Frames of different sizes share one canvas, hotspots lined up:
        // hotspot (4, 3); width max(2 + 24, 0 + 16) = 26; height max(1 + 16, 16) = 17.
        let watch = xcursor::decode(&raw.files["left_ptr_watch"]).expect("decode");
        let dims: Vec<(u32, u32, u32, u32)> = watch
            .iter()
            .map(|i| (i.width, i.height, i.xhot, i.yhot))
            .collect();
        assert_eq!(dims, [(26, 17, 4, 3), (26, 17, 4, 3)]);
    }
}
