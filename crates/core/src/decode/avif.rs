//! Animated AVIF through the system libavif. This is the only module in the
//! crate allowed to use `unsafe`.
//!
//! Why C here: no mature pure-Rust decoder returns per-frame durations for
//! AVIF image sequences, and Workshop skins rely on them. To keep the C
//! surface small:
//! - libavif's own limits are set to ours before parsing (dimension, pixel
//!   count, frame count), so it refuses hostile files itself,
//! - Exif and XMP are not parsed,
//! - every C object is owned by a Rust guard that frees it on all paths.
#![allow(unsafe_code)]

use std::ffi::CStr;
use std::ptr::NonNull;

use super::{Animation, Frame, PixelBudget, check_size, pixmap_from_premultiplied};
use crate::error::{Error, Result};
use crate::limits;

#[allow(
    non_upper_case_globals,
    non_camel_case_types,
    non_snake_case,
    dead_code,
    clippy::all
)]
mod sys {
    include!(concat!(env!("OUT_DIR"), "/avif_sys.rs"));
}

/// Owns an `avifDecoder`; destroys it on drop.
struct Decoder(NonNull<sys::avifDecoder>);

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: the pointer came from avifDecoderCreate and is destroyed exactly once.
        unsafe { sys::avifDecoderDestroy(self.0.as_ptr()) }
    }
}

/// Owns the pixel buffer of an `avifRGBImage`; frees it on drop.
struct RgbPixels(sys::avifRGBImage);

impl Drop for RgbPixels {
    fn drop(&mut self) {
        // SAFETY: pixels were allocated by avifRGBImageAllocatePixels (or are null,
        // which avifRGBImageFreePixels accepts).
        unsafe { sys::avifRGBImageFreePixels(&mut self.0) }
    }
}

fn check(result: sys::avifResult, what: &str) -> Result<()> {
    if result == sys::avifResult_AVIF_RESULT_OK {
        return Ok(());
    }
    // SAFETY: avifResultToString returns a static NUL-terminated string for any value.
    let msg = unsafe { CStr::from_ptr(sys::avifResultToString(result)) };
    Err(Error::Invalid(format!(
        "AVIF {what}: {}",
        msg.to_string_lossy()
    )))
}

pub fn decode_avif(bytes: &[u8]) -> Result<Animation> {
    // SAFETY: plain constructor; null means out of memory.
    let raw = unsafe { sys::avifDecoderCreate() };
    let decoder = Decoder(NonNull::new(raw).ok_or_else(|| Error::Other("out of memory".into()))?);
    let dec = decoder.0.as_ptr();

    // SAFETY: `dec` is a valid decoder. libavif does not copy the input, so
    // `bytes` must outlive the decoder: both live until the end of this function.
    unsafe {
        (*dec).maxThreads = 1; // we already parallelize across pointers
        (*dec).ignoreExif = 1;
        (*dec).ignoreXMP = 1;
        (*dec).imageDimensionLimit = limits::MAX_IMAGE_SIDE;
        (*dec).imageSizeLimit = limits::MAX_IMAGE_SIDE * limits::MAX_IMAGE_SIDE;
        (*dec).imageCountLimit = limits::MAX_FRAMES as u32;
        check(
            sys::avifDecoderSetIOMemory(dec, bytes.as_ptr(), bytes.len()),
            "input",
        )?;
        check(sys::avifDecoderParse(dec), "parse")?;
    }

    // SAFETY: after a successful parse, imageCount is valid.
    let count = unsafe { (*dec).imageCount };
    if count < 1 {
        return Err(Error::Invalid("AVIF has no images".into()));
    }

    let mut budget = PixelBudget::new();
    let mut frames = Vec::with_capacity(count as usize);
    for _ in 0..count {
        // SAFETY: decoder parsed successfully; NextImage fills (*dec).image.
        unsafe { check(sys::avifDecoderNextImage(dec), "frame")? };

        // SAFETY: (*dec).image is valid after a successful NextImage.
        let (image, duration) = unsafe { ((*dec).image, (*dec).imageTiming.duration) };
        if image.is_null() {
            return Err(Error::Invalid("AVIF frame missing".into()));
        }
        // SAFETY: image is non-null and owned by the decoder.
        let (w, h) = unsafe { ((*image).width, (*image).height) };
        check_size(w, h)?;
        budget.take(w, h)?;

        // SAFETY: zeroed is a valid starting state; SetDefaults fills every field.
        let mut rgb = RgbPixels(unsafe { std::mem::zeroed() });
        // SAFETY: image is valid; rgb is a writable avifRGBImage.
        unsafe {
            sys::avifRGBImageSetDefaults(&mut rgb.0, image);
            rgb.0.format = sys::avifRGBFormat_AVIF_RGB_FORMAT_RGBA;
            rgb.0.depth = 8;
            rgb.0.alphaPremultiplied = 1;
            check(sys::avifRGBImageAllocatePixels(&mut rgb.0), "allocate")?;
            check(sys::avifImageYUVToRGB(image, &mut rgb.0), "convert")?;
        }

        let row_bytes = rgb.0.rowBytes as usize;
        let row_len = w as usize * 4;
        if rgb.0.pixels.is_null() || row_bytes < row_len || rgb.0.width != w || rgb.0.height != h {
            return Err(Error::Invalid(
                "AVIF produced an unexpected pixel buffer".into(),
            ));
        }
        // SAFETY: libavif allocated rowBytes * height bytes at `pixels`, and we
        // checked that each row holds at least `row_len` bytes.
        let src = unsafe { std::slice::from_raw_parts(rgb.0.pixels, row_bytes * h as usize) };
        let mut data = Vec::with_capacity(row_len * h as usize);
        for row in src.chunks_exact(row_bytes) {
            data.extend_from_slice(&row[..row_len]);
        }

        frames.push(Frame {
            pixmap: pixmap_from_premultiplied(data, w, h)?,
            delay_ms: seconds_to_ms(duration),
        });
    }

    if frames.iter().any(|f| {
        f.pixmap.width() != frames[0].pixmap.width()
            || f.pixmap.height() != frames[0].pixmap.height()
    }) {
        return Err(Error::Invalid("AVIF frames differ in size".into()));
    }
    Ok(Animation { frames })
}

/// Frame duration in seconds to whole milliseconds. Stills (no duration) get 0.
fn seconds_to_ms(s: f64) -> u32 {
    if !s.is_finite() || s <= 0.0 {
        return 0;
    }
    (s * 1000.0).round().clamp(1.0, 60_000.0) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(seconds_to_ms(4.0 / 60.0), 67, "timescale 60, duration 4");
        assert_eq!(seconds_to_ms(0.0), 0);
        assert_eq!(seconds_to_ms(f64::NAN), 0);
        assert_eq!(seconds_to_ms(0.0001), 1);
        assert_eq!(seconds_to_ms(1e9), 60_000);
    }

    #[test]
    fn garbage_is_an_error() {
        assert!(decode_avif(b"").is_err());
        assert!(decode_avif(b"\0\0\0\x20ftypavis\0\0\0\0avisavifmif1miaf").is_err());
        assert!(decode_avif(&[0xAB; 4096]).is_err());
    }
}
