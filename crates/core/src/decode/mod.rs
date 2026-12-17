//! Decoders: skin pointer data in, premultiplied RGBA frames out.
//!
//! Every decoder returns an [`Animation`] (one frame for still images).
//! Hotspots stay normalized; the decoders never see them.

mod avif;
mod composite;
pub(crate) mod raster;
mod svg;

pub use avif::decode_avif;
pub use svg::Svg;

pub use resvg::tiny_skia::{IntSize, Pixmap};

use crate::error::{Error, Result};
use crate::limits;
use crate::model::{Pointer, PointerData};

/// One animation frame: premultiplied RGBA8 pixels and how long to show them.
#[derive(Clone, Debug)]
pub struct Frame {
    pub pixmap: Pixmap,
    pub delay_ms: u32,
}

#[derive(Clone, Debug)]
pub struct Animation {
    /// Never empty. All frames have the same size.
    pub frames: Vec<Frame>,
}

impl Animation {
    pub fn still(pixmap: Pixmap) -> Self {
        Animation {
            frames: vec![Frame {
                pixmap,
                delay_ms: 0,
            }],
        }
    }

    pub fn width(&self) -> u32 {
        self.frames[0].pixmap.width()
    }

    pub fn height(&self) -> u32 {
        self.frames[0].pixmap.height()
    }
}

/// Decode any pointer into frames at its natural size. SVG is rendered at
/// its intrinsic size, composites are flattened, reactive pointers use
/// their idle loop. Used for composite layers and for everything that is
/// not a top-level SVG.
pub fn decode_pointer(p: &Pointer, smooth: bool, depth: u32) -> Result<Animation> {
    if depth > limits::MAX_DEPTH {
        return Err(Error::Limit("pointers nested too deeply".into()));
    }
    match &p.data {
        PointerData::Image(b) | PointerData::Gif(b) => decode_image(b),
        PointerData::Avif(b) => decode_avif(b),
        PointerData::Svg(text) => {
            let svg = Svg::parse(text)?;
            let (w, h) = svg.size();
            let longest = (w.max(h).round() as u32).clamp(1, limits::MAX_IMAGE_SIDE);
            svg.render(longest)
        }
        PointerData::Composite(layers) => {
            composite::flatten(layers, smooth, &|lp| decode_pointer(lp, smooth, depth + 1))
        }
        PointerData::Reactive(r) => match &r.idle_loop {
            Some(idle) => decode_pointer(idle, smooth, depth + 1),
            None => Err(Error::Unsupported(
                "reactive pointer without idle loop".into(),
            )),
        },
        PointerData::Procedural => Err(Error::Unsupported("procedural pointer".into())),
        PointerData::Invalid => Err(Error::Invalid("empty pointer".into())),
    }
}

/// Decode a still or animated raster image, picking the format from its magic bytes.
pub fn decode_image(bytes: &[u8]) -> Result<Animation> {
    match sniff(bytes) {
        Format::Png => raster::decode_png(bytes),
        Format::Gif => raster::decode_gif(bytes),
        Format::Avif => avif::decode_avif(bytes),
        Format::Unknown => Err(Error::Unsupported(
            "image format (only PNG, GIF and AVIF are supported)".into(),
        )),
    }
}

enum Format {
    Png,
    Gif,
    Avif,
    Unknown,
}

fn sniff(bytes: &[u8]) -> Format {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Format::Png
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Format::Gif
    } else if bytes.get(4..8) == Some(b"ftyp")
        && matches!(bytes.get(8..12), Some(b"avif" | b"avis"))
    {
        Format::Avif
    } else {
        Format::Unknown
    }
}

/// Refuse images larger than MAX_IMAGE_SIDE or empty ones.
pub(crate) fn check_size(width: u32, height: u32) -> Result<()> {
    if width == 0 || height == 0 {
        return Err(Error::Invalid("image has no pixels".into()));
    }
    if width > limits::MAX_IMAGE_SIDE || height > limits::MAX_IMAGE_SIDE {
        return Err(Error::Limit(format!(
            "image is {width}x{height} (limit {0}x{0})",
            limits::MAX_IMAGE_SIDE
        )));
    }
    Ok(())
}

/// Counts decoded pixels so a long animation of large frames is stopped early.
pub(crate) struct PixelBudget(u64);

impl PixelBudget {
    pub fn new() -> Self {
        PixelBudget(limits::MAX_PIXELS_PER_POINTER)
    }

    pub fn take(&mut self, width: u32, height: u32) -> Result<()> {
        let px = u64::from(width) * u64::from(height);
        self.0 = self
            .0
            .checked_sub(px)
            .ok_or_else(|| Error::Limit("animation decodes to too many pixels".into()))?;
        Ok(())
    }
}

/// Straight (non-premultiplied) RGBA8 into a premultiplied pixmap.
pub(crate) fn pixmap_from_rgba(mut rgba: Vec<u8>, width: u32, height: u32) -> Result<Pixmap> {
    for px in rgba.as_chunks_mut::<4>().0 {
        let a = u16::from(px[3]);
        if a != 255 {
            for c in &mut px[..3] {
                *c = ((u16::from(*c) * a + 127) / 255) as u8;
            }
        }
    }
    pixmap_from_premultiplied(rgba, width, height)
}

/// Already premultiplied RGBA8 into a pixmap (checks the buffer length).
pub(crate) fn pixmap_from_premultiplied(data: Vec<u8>, width: u32, height: u32) -> Result<Pixmap> {
    let size =
        IntSize::from_wh(width, height).ok_or_else(|| Error::Invalid("bad image size".into()))?;
    Pixmap::from_vec(data, size).ok_or_else(|| Error::Invalid("bad pixel buffer".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn premultiplies() {
        let p = pixmap_from_rgba(vec![255, 128, 0, 128, 10, 20, 30, 255], 2, 1).expect("pixmap");
        assert_eq!(&p.data()[..4], &[128, 64, 0, 128]);
        assert_eq!(&p.data()[4..], &[10, 20, 30, 255]);
    }

    #[test]
    fn size_and_budget_limits() {
        assert!(check_size(0, 5).is_err());
        assert!(check_size(limits::MAX_IMAGE_SIDE + 1, 1).is_err());
        assert!(check_size(256, 256).is_ok());
        let mut b = PixelBudget::new();
        assert!(b.take(1024, 1024).is_ok());
        let mut b = PixelBudget(10);
        assert!(b.take(3, 3).is_ok());
        assert!(b.take(1, 2).is_err());
    }

    #[test]
    fn unknown_formats_are_unsupported() {
        assert!(matches!(
            decode_image(b"\xff\xd8\xff\xe0 jpeg"),
            Err(Error::Unsupported(_))
        ));
        assert!(decode_image(b"").is_err());
    }
}
