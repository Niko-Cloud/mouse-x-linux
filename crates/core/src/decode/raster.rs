//! PNG and GIF through the pure-Rust `image` crate, with allocation limits.

use std::io::Cursor;

use image::codecs::gif::GifDecoder;
use image::{AnimationDecoder, ImageDecoder, ImageFormat, ImageReader, Limits};

use super::{Animation, Frame, PixelBudget, check_size, pixmap_from_rgba};
use crate::error::{Error, Result};
use crate::limits;

fn image_limits() -> Limits {
    let mut l = Limits::default();
    l.max_image_width = Some(limits::MAX_IMAGE_SIDE);
    l.max_image_height = Some(limits::MAX_IMAGE_SIDE);
    l.max_alloc = Some(limits::MAX_PIXELS_PER_POINTER * 4);
    l
}

fn bad(e: image::ImageError) -> Error {
    match e {
        image::ImageError::Limits(e) => Error::Limit(e.to_string()),
        e => Error::Invalid(e.to_string()),
    }
}

pub fn decode_png(bytes: &[u8]) -> Result<Animation> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    reader.limits(image_limits());
    let img = reader.decode().map_err(bad)?.into_rgba8();
    let (w, h) = img.dimensions();
    check_size(w, h)?;
    Ok(Animation::still(pixmap_from_rgba(img.into_raw(), w, h)?))
}

/// GIF frames come out of `image` already composited onto the full canvas
/// with the GIF disposal rules applied, so each frame is a complete picture.
pub fn decode_gif(bytes: &[u8]) -> Result<Animation> {
    let mut decoder = GifDecoder::new(Cursor::new(bytes)).map_err(bad)?;
    decoder.set_limits(image_limits()).map_err(bad)?;
    let (w, h) = decoder.dimensions();
    check_size(w, h)?;

    let mut budget = PixelBudget::new();
    let mut frames = Vec::new();
    for frame in decoder.into_frames() {
        if frames.len() == limits::MAX_FRAMES {
            tracing::warn!(
                "GIF has more than {} frames; extra frames dropped",
                limits::MAX_FRAMES
            );
            break;
        }
        let frame = frame.map_err(bad)?;
        let (num, den) = frame.delay().numer_denom_ms();
        let buf = frame.into_buffer();
        let (fw, fh) = buf.dimensions();
        if (fw, fh) != (w, h) {
            return Err(Error::Invalid("GIF frame size differs from canvas".into()));
        }
        budget.take(fw, fh)?;
        frames.push(Frame {
            pixmap: pixmap_from_rgba(buf.into_raw(), fw, fh)?,
            delay_ms: gif_delay_ms(num, den),
        });
    }
    if frames.is_empty() {
        return Err(Error::Invalid("GIF has no frames".into()));
    }
    Ok(Animation { frames })
}

/// Browsers show GIF delays of 0 or 10 ms as 100 ms; do the same so skins
/// look the way their authors saw them.
fn gif_delay_ms(num: u32, den: u32) -> u32 {
    let ms = num.checked_div(den).unwrap_or(0);
    if ms <= 10 { 100 } else { ms }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use image::codecs::gif::{GifEncoder, Repeat};
    use image::{Delay, RgbaImage};

    pub fn png_bytes(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
        let img = RgbaImage::from_pixel(w, h, image::Rgba(rgba));
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .expect("encode png");
        out
    }

    pub fn gif_bytes(frames: &[([u8; 4], u32)]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = GifEncoder::new(&mut out);
            enc.set_repeat(Repeat::Infinite).expect("repeat");
            for (color, ms) in frames {
                let img = RgbaImage::from_pixel(4, 3, image::Rgba(*color));
                enc.encode_frame(image::Frame::from_parts(
                    img,
                    0,
                    0,
                    Delay::from_numer_denom_ms(*ms, 1),
                ))
                .expect("encode frame");
            }
        }
        out
    }

    #[test]
    fn png_still_is_premultiplied() {
        let a = super::super::decode_image(&png_bytes(3, 2, [200, 100, 0, 128])).expect("png");
        assert_eq!(a.frames.len(), 1);
        assert_eq!((a.width(), a.height()), (3, 2));
        assert_eq!(&a.frames[0].pixmap.data()[..4], &[100, 50, 0, 128]);
    }

    #[test]
    fn gif_frames_and_delays() {
        let bytes = gif_bytes(&[([255, 0, 0, 255], 70), ([0, 0, 255, 255], 0)]);
        let a = super::super::decode_image(&bytes).expect("gif");
        assert_eq!(a.frames.len(), 2);
        assert_eq!((a.width(), a.height()), (4, 3));
        assert_eq!(a.frames[0].delay_ms, 70);
        assert_eq!(a.frames[1].delay_ms, 100, "0 ms is shown as 100 ms");
        assert_eq!(&a.frames[1].pixmap.data()[..4], &[0, 0, 255, 255]);
    }

    #[test]
    fn oversized_png_is_refused() {
        let bytes = png_bytes(limits::MAX_IMAGE_SIDE + 1, 1, [0, 0, 0, 255]);
        assert!(matches!(decode_png(&bytes), Err(Error::Limit(_))));
    }

    #[test]
    fn truncated_input_errors_without_panicking() {
        let png = png_bytes(8, 8, [1, 2, 3, 255]);
        let gif = gif_bytes(&[([1, 2, 3, 255], 50)]);
        // Every prefix must decode or fail cleanly; cuts inside the data must fail.
        for cut in 0..png.len() {
            let _ = decode_png(&png[..cut]);
        }
        for cut in 0..gif.len() {
            let _ = decode_gif(&gif[..cut]);
        }
        assert!(decode_png(&png[..png.len() / 2]).is_err());
        assert!(decode_gif(&gif[..7]).is_err());
    }
}
