//! Fitting decoded frames to Xcursor nominal sizes.
//!
//! Rules:
//! - the longer side of the image becomes the target size, aspect kept;
//! - every frame of one nominal size has the same width and height (niri
//!   drops frames that differ);
//! - hotspots are scaled with the image and clamped inside it.

use resvg::tiny_skia::{FilterQuality, PixmapPaint, Transform};

use crate::decode::{Animation, Frame, Pixmap};
use crate::error::{Error, Result};

/// One nominal size of one cursor, ready to be written.
#[derive(Clone, Debug)]
pub struct SizedCursor {
    pub nominal: u32,
    pub width: u32,
    pub height: u32,
    pub xhot: u32,
    pub yhot: u32,
    pub frames: Vec<Frame>,
}

/// Image size whose longer side is `longest`, keeping the aspect ratio.
pub fn fit_dims(width: u32, height: u32, longest: u32) -> (u32, u32) {
    let s = longest as f64 / width.max(height) as f64;
    let w = ((width as f64 * s).round() as u32).max(1);
    let h = ((height as f64 * s).round() as u32).max(1);
    (w, h)
}

/// Normalized hotspot (0..1) to a pixel inside a `width` x `height` image.
pub fn hotspot_px(hot: (f32, f32), width: u32, height: u32) -> (u32, u32) {
    let px = |v: f32, size: u32| -> u32 {
        let v = if v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            0.0
        };
        ((v * size as f32).round() as u32).min(size - 1)
    };
    (px(hot.0, width), px(hot.1, height))
}

/// Scale a frame to exactly `w` x `h`. `smooth = false` keeps pixel art crisp.
///
/// tiny-skia samples without mipmaps, so a big downscale (a 250 px PNG to
/// 24 px) would alias badly. We halve with bilinear filtering until the
/// remaining step is at most 2x, then do the last step with bicubic.
pub fn scale(src: &Pixmap, w: u32, h: u32, smooth: bool) -> Result<Pixmap> {
    if (src.width(), src.height()) == (w, h) {
        return Ok(src.clone());
    }
    let mut cur = std::borrow::Cow::Borrowed(src);
    if smooth {
        while cur.width() >= w * 4 && cur.height() >= h * 4 {
            let next = draw_scaled(
                &cur,
                cur.width() / 2,
                cur.height() / 2,
                FilterQuality::Bilinear,
            )?;
            cur = std::borrow::Cow::Owned(next);
        }
    }
    let quality = if smooth {
        FilterQuality::Bicubic
    } else {
        FilterQuality::Nearest
    };
    draw_scaled(&cur, w, h, quality)
}

fn draw_scaled(src: &Pixmap, w: u32, h: u32, quality: FilterQuality) -> Result<Pixmap> {
    let mut out = Pixmap::new(w, h).ok_or_else(|| Error::Invalid("bad target size".into()))?;
    let sx = w as f32 / src.width() as f32;
    let sy = h as f32 / src.height() as f32;
    let paint = PixmapPaint {
        quality,
        ..Default::default()
    };
    out.draw_pixmap(
        0,
        0,
        src.as_ref(),
        &paint,
        Transform::from_scale(sx, sy),
        None,
    );
    Ok(out)
}

/// Fit an animation to one nominal size.
pub fn fit(
    anim: &Animation,
    nominal: u32,
    hotspot: (f32, f32),
    smooth: bool,
) -> Result<SizedCursor> {
    let (w, h) = fit_dims(anim.width(), anim.height(), nominal);
    let frames = anim
        .frames
        .iter()
        .map(|f| {
            Ok(Frame {
                pixmap: scale(&f.pixmap, w, h, smooth)?,
                delay_ms: f.delay_ms,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let (xhot, yhot) = hotspot_px(hotspot, w, h);
    Ok(SizedCursor {
        nominal,
        width: w,
        height: h,
        xhot,
        yhot,
        frames,
    })
}

/// Clean up an animation before scaling:
/// - consecutive identical frames are merged (their delays added),
/// - more than `max_frames` frames are reduced by merging neighbours evenly,
/// - an animated frame with no delay gets 100 ms (a 0 ms frame would spin).
pub fn tidy(mut anim: Animation, max_frames: usize) -> Animation {
    let max_frames = max_frames.max(1);
    let mut merged: Vec<Frame> = Vec::with_capacity(anim.frames.len());
    for f in anim.frames.drain(..) {
        match merged.last_mut() {
            Some(last) if last.pixmap.data() == f.pixmap.data() => {
                last.delay_ms = last.delay_ms.saturating_add(f.delay_ms);
            }
            _ => merged.push(f),
        }
    }

    if merged.len() > max_frames {
        let n = merged.len();
        let mut reduced: Vec<Frame> = Vec::with_capacity(max_frames);
        for (i, f) in merged.into_iter().enumerate() {
            let bucket = i * max_frames / n;
            if bucket == reduced.len() {
                reduced.push(f);
            } else if let Some(last) = reduced.last_mut() {
                last.delay_ms = last.delay_ms.saturating_add(f.delay_ms);
            }
        }
        merged = reduced;
    }

    if merged.len() > 1 {
        for f in &mut merged {
            if f.delay_ms == 0 {
                f.delay_ms = 100;
            }
        }
    } else if let Some(f) = merged.first_mut() {
        f.delay_ms = 0;
    }
    Animation { frames: merged }
}

/// Shortest frame time after a speed change. Faster frames would only burn
/// CPU in the compositor without looking any smoother.
pub const MIN_DELAY_MS: u32 = 10;

/// Play an animation at `speed` (2.0 = twice as fast) by scaling every
/// frame's delay. A still image is left alone.
pub fn retime(mut anim: Animation, speed: f32) -> Animation {
    if anim.frames.len() < 2 || speed == 1.0 || !speed.is_finite() || speed <= 0.0 {
        return anim;
    }
    for f in &mut anim.frames {
        let ms = (f.delay_ms as f32 / speed).round();
        f.delay_ms = (ms.min(u32::MAX as f32) as u32).max(MIN_DELAY_MS);
    }
    anim
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, v: u8, delay_ms: u32) -> Frame {
        let mut p = Pixmap::new(w, h).expect("pixmap");
        p.fill(resvg::tiny_skia::Color::from_rgba8(v, v, v, 255));
        Frame {
            pixmap: p,
            delay_ms,
        }
    }

    #[test]
    fn dims_keep_aspect() {
        assert_eq!(fit_dims(32, 32, 48), (48, 48));
        assert_eq!(fit_dims(200, 250, 24), (19, 24));
        assert_eq!(fit_dims(250, 200, 24), (24, 19));
        assert_eq!(fit_dims(1000, 1, 24), (24, 1), "never zero");
    }

    #[test]
    fn hotspots_stay_inside() {
        assert_eq!(hotspot_px((0.0, 0.0), 24, 24), (0, 0));
        assert_eq!(hotspot_px((1.0, 1.0), 24, 24), (23, 23));
        assert_eq!(hotspot_px((0.5, 0.25), 19, 24), (10, 6));
        assert_eq!(hotspot_px((f32::NAN, -3.0), 5, 5), (0, 0));
    }

    #[test]
    fn fit_scales_every_frame_to_one_size() {
        let anim = Animation {
            frames: vec![solid(200, 250, 10, 50), solid(200, 250, 20, 50)],
        };
        for smooth in [true, false] {
            let c = fit(&anim, 24, (0.5, 0.5), smooth).expect("fit");
            assert_eq!((c.width, c.height), (19, 24));
            assert!(
                c.frames
                    .iter()
                    .all(|f| (f.pixmap.width(), f.pixmap.height()) == (19, 24))
            );
            assert_eq!((c.xhot, c.yhot), (10, 12));
            // Solid colour must survive scaling (no dark edges from bad filtering).
            let px = c.frames[1].pixmap.pixel(9, 12).expect("pixel");
            assert_eq!((px.red(), px.alpha()), (20, 255));
        }
    }

    #[test]
    fn nearest_keeps_pixel_art_crisp() {
        let mut p = Pixmap::new(2, 1).expect("pixmap");
        p.data_mut()[..4].copy_from_slice(&[255, 0, 0, 255]);
        let big = scale(&p, 8, 4, false).expect("scale");
        let px = big.pixel(3, 2).expect("pixel");
        assert_eq!((px.red(), px.alpha()), (255, 255));
        assert_eq!(big.pixel(4, 2).expect("pixel").alpha(), 0);
    }

    #[test]
    fn tidy_merges_duplicates_and_limits() {
        let anim = Animation {
            frames: vec![solid(2, 2, 1, 10), solid(2, 2, 1, 15), solid(2, 2, 2, 0)],
        };
        let t = tidy(anim, 256);
        assert_eq!(t.frames.len(), 2);
        assert_eq!(t.frames[0].delay_ms, 25);
        assert_eq!(
            t.frames[1].delay_ms, 100,
            "0 ms in an animation becomes 100"
        );

        let anim = Animation {
            frames: (0..10).map(|i| solid(1, 1, i, 10)).collect(),
        };
        let t = tidy(anim, 3);
        assert_eq!(t.frames.len(), 3);
        assert_eq!(
            t.frames.iter().map(|f| f.delay_ms).sum::<u32>(),
            100,
            "total time kept"
        );

        let still = tidy(
            Animation {
                frames: vec![solid(1, 1, 0, 0), solid(1, 1, 0, 70)],
            },
            8,
        );
        assert_eq!((still.frames.len(), still.frames[0].delay_ms), (1, 0));
    }

    #[test]
    fn retime_scales_delays() {
        let anim = || Animation {
            frames: vec![solid(1, 1, 0, 100), solid(1, 1, 1, 15)],
        };
        let delays = |a: Animation| a.frames.iter().map(|f| f.delay_ms).collect::<Vec<_>>();
        assert_eq!(delays(retime(anim(), 0.5)), vec![200, 30], "half speed");
        assert_eq!(
            delays(retime(anim(), 2.0)),
            vec![50, MIN_DELAY_MS],
            "double speed, floored"
        );
        assert_eq!(delays(retime(anim(), 1.0)), vec![100, 15]);
        let still = Animation {
            frames: vec![solid(1, 1, 0, 0)],
        };
        assert_eq!(delays(retime(still, 0.5)), vec![0], "still image untouched");
    }
}
