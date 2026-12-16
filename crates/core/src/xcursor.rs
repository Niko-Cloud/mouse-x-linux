//! Xcursor file writer (and a reader used by tests and `doctor`).
//!
//! The format is small enough that our own writer is simpler and safer than
//! linking libXcursor:
//!
//! ```text
//! header  "Xcur" u32:16 u32:0x10000 u32:ntoc
//! toc     ntoc x (u32:0xFFFD0002 u32:nominal_size u32:file_offset)
//! image   u32:36 u32:0xFFFD0002 u32:nominal u32:1 u32:w u32:h u32:xhot u32:yhot u32:delay_ms
//!         w*h x u32 premultiplied ARGB, little endian
//! ```
//! An animation is several images with the same nominal size, in order.

use crate::error::{Error, Result};
use crate::render::SizedCursor;

const MAGIC: &[u8; 4] = b"Xcur";
const FILE_HEADER: u32 = 16;
const FILE_VERSION: u32 = 0x1_0000;
const IMAGE_TYPE: u32 = 0xFFFD_0002;
const IMAGE_HEADER: u32 = 36;
const IMAGE_VERSION: u32 = 1;
/// Largest width/height the format allows.
const MAX_DIM: u32 = 0x7FFF;

/// Serialize all sizes of one cursor into an Xcursor file.
pub fn encode(sizes: &[SizedCursor]) -> Result<Vec<u8>> {
    let count: usize = sizes.iter().map(|s| s.frames.len()).sum();
    if count == 0 {
        return Err(Error::Invalid("cursor has no images".into()));
    }
    let mut total = FILE_HEADER as usize + 12 * count;
    for s in sizes {
        if s.width == 0 || s.height == 0 || s.width > MAX_DIM || s.height > MAX_DIM {
            return Err(Error::Invalid(format!(
                "cursor image {}x{}",
                s.width, s.height
            )));
        }
        total += s.frames.len() * (IMAGE_HEADER as usize + 4 * (s.width * s.height) as usize);
    }
    let offset_err = || Error::Limit("cursor file too large".into());
    u32::try_from(total).map_err(|_| offset_err())?;

    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(MAGIC);
    put(&mut out, FILE_HEADER);
    put(&mut out, FILE_VERSION);
    put(&mut out, count as u32);

    // Table of contents: offsets are known up front because every image has
    // a fixed size.
    let mut pos = FILE_HEADER as usize + 12 * count;
    for s in sizes {
        for _ in &s.frames {
            put(&mut out, IMAGE_TYPE);
            put(&mut out, s.nominal);
            put(&mut out, pos as u32);
            pos += IMAGE_HEADER as usize + 4 * (s.width * s.height) as usize;
        }
    }

    for s in sizes {
        for f in &s.frames {
            if (f.pixmap.width(), f.pixmap.height()) != (s.width, s.height) {
                return Err(Error::Invalid(
                    "frame size differs within one cursor size".into(),
                ));
            }
            for v in [
                IMAGE_HEADER,
                IMAGE_TYPE,
                s.nominal,
                IMAGE_VERSION,
                s.width,
                s.height,
                s.xhot,
                s.yhot,
                f.delay_ms,
            ] {
                put(&mut out, v);
            }
            // Premultiplied RGBA bytes -> premultiplied ARGB u32 LE = bytes B, G, R, A.
            for px in f.pixmap.data().as_chunks::<4>().0 {
                out.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
            }
        }
    }
    debug_assert_eq!(out.len(), total);
    Ok(out)
}

fn put(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

/// One image read back from a file.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub nominal: u32,
    pub width: u32,
    pub height: u32,
    pub xhot: u32,
    pub yhot: u32,
    pub delay_ms: u32,
    /// Premultiplied ARGB.
    pub pixels: Vec<u32>,
}

/// Parse an Xcursor file (bounds-checked; used for tests and `doctor`).
pub fn decode(data: &[u8]) -> Result<Vec<Image>> {
    let bad = || Error::Invalid("not a valid Xcursor file".into());
    let u32_at = |off: usize| -> Result<u32> {
        let b = data.get(off..off + 4).ok_or_else(bad)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    if data.get(..4) != Some(MAGIC.as_slice()) {
        return Err(bad());
    }
    let header = u32_at(4)? as usize;
    let ntoc = u32_at(12)? as usize;
    if ntoc > 65_536 {
        return Err(bad());
    }
    let mut images = Vec::new();
    for i in 0..ntoc {
        let toc = header + i * 12;
        if u32_at(toc)? != IMAGE_TYPE {
            continue;
        }
        let pos = u32_at(toc + 8)? as usize;
        let (w, h) = (u32_at(pos + 16)?, u32_at(pos + 20)?);
        if w > MAX_DIM || h > MAX_DIM {
            return Err(bad());
        }
        let start = pos + u32_at(pos)? as usize;
        let len = (w * h) as usize * 4;
        let bytes = data.get(start..start + len).ok_or_else(bad)?;
        images.push(Image {
            nominal: u32_at(pos + 8)?,
            width: w,
            height: h,
            xhot: u32_at(pos + 24)?,
            yhot: u32_at(pos + 28)?,
            delay_ms: u32_at(pos + 32)?,
            pixels: bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|&b| u32::from_le_bytes(b))
                .collect(),
        });
    }
    Ok(images)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::{Frame, Pixmap};

    fn cursor(nominal: u32, w: u32, h: u32, frames: &[([u8; 4], u32)]) -> SizedCursor {
        SizedCursor {
            nominal,
            width: w,
            height: h,
            xhot: 1,
            yhot: h - 1,
            frames: frames
                .iter()
                .map(|(rgba, delay_ms)| {
                    let mut p = Pixmap::new(w, h).expect("pixmap");
                    for px in p.data_mut().as_chunks_mut::<4>().0 {
                        px.copy_from_slice(rgba);
                    }
                    Frame {
                        pixmap: p,
                        delay_ms: *delay_ms,
                    }
                })
                .collect(),
        }
    }

    #[test]
    fn round_trip() {
        let sizes = [
            cursor(
                24,
                19,
                24,
                &[([255, 0, 0, 255], 67), ([0, 0, 128, 128], 67)],
            ),
            cursor(
                48,
                38,
                48,
                &[([255, 0, 0, 255], 67), ([0, 0, 128, 128], 67)],
            ),
        ];
        let bytes = encode(&sizes).expect("encode");
        let images = decode(&bytes).expect("decode");
        assert_eq!(images.len(), 4);
        assert_eq!(
            images
                .iter()
                .map(|i| (i.nominal, i.width, i.height))
                .collect::<Vec<_>>(),
            vec![(24, 19, 24), (24, 19, 24), (48, 38, 48), (48, 38, 48)]
        );
        assert!(images.iter().all(|i| i.delay_ms == 67));
        assert_eq!((images[0].xhot, images[0].yhot), (1, 23));
        assert_eq!(images[0].pixels[0], 0xFFFF_0000, "opaque red");
        assert_eq!(
            images[1].pixels[0], 0x8000_0080,
            "half-transparent blue, premultiplied"
        );
    }

    #[test]
    fn matches_the_documented_layout() {
        let bytes = encode(&[cursor(32, 1, 1, &[([1, 2, 3, 255], 0)])]).expect("encode");
        let words: Vec<u32> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&b| u32::from_le_bytes(b))
            .collect();
        assert_eq!(&bytes[..4], b"Xcur");
        assert_eq!(
            &words[1..],
            &[
                16,
                0x10000,
                1,
                IMAGE_TYPE,
                32,
                28,
                36,
                IMAGE_TYPE,
                32,
                1,
                1,
                1,
                1,
                0,
                0,
                0xFF01_0203
            ]
        );
    }

    #[test]
    fn rejects_bad_input() {
        assert!(encode(&[]).is_err());
        let mut mismatched = cursor(24, 2, 2, &[([0; 4], 0)]);
        mismatched.width = 3;
        assert!(encode(&[mismatched]).is_err());
        assert!(decode(b"Xcur").is_err());
        let good = encode(&[cursor(24, 2, 2, &[([0; 4], 0)])]).expect("encode");
        for cut in 0..good.len() {
            let _ = decode(&good[..cut]);
        }
        assert!(decode(&good[..good.len() - 1]).is_err());
    }
}
