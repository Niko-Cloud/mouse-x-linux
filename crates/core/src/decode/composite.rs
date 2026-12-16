//! Composite pointers: layers flattened into one animation.
//!
//! Geometry (inferred from Chunky):
//! - canvas = the largest layer image,
//! - each layer is scaled by `scale`, and its `anchor` point is placed at
//!   `pos x canvas`,
//! - layers are drawn bottom to top with their blend mode and opacity.
//!
//! Tint: the layer is painted with the tint colour using the tint blend
//! mode, but only where the layer has pixels (alpha >= threshold).
//!
//! Timing: the longest layer animation sets the loop length. Shorter
//! animations repeat inside it, and an output frame starts wherever any
//! layer changes frame.

use resvg::tiny_skia::{self, FilterQuality, PixmapPaint, Transform};

use super::{Animation, Frame, PixelBudget, Pixmap, check_size};
use crate::error::{Error, Result};
use crate::limits;
use crate::model::{BlendMode, Layer};

struct Decoded<'a> {
    layer: &'a Layer,
    anim: Animation,
    /// Start time of each frame, and the total loop length (ms).
    starts: Vec<u32>,
    total: u32,
}

/// Flatten layers. `decode` turns a layer's pointer into an animation
/// (supplied by the caller so nested pointer types reuse one dispatcher).
pub fn flatten(
    layers: &[Layer],
    smooth: bool,
    decode: &dyn Fn(&crate::model::Pointer) -> Result<Animation>,
) -> Result<Animation> {
    let mut decoded = Vec::new();
    for layer in layers.iter().filter(|l| !l.hidden && l.opacity > 0.0) {
        let anim = decode(&layer.pointer)?;
        let mut starts = Vec::with_capacity(anim.frames.len());
        let mut t: u32 = 0;
        for f in &anim.frames {
            starts.push(t);
            t = t.saturating_add(f.delay_ms);
        }
        decoded.push(Decoded {
            layer,
            anim,
            starts,
            total: t,
        });
    }
    if decoded.is_empty() {
        return Err(Error::Invalid("composite has no visible layers".into()));
    }

    let cw = decoded.iter().map(|d| d.anim.width()).max().unwrap_or(1);
    let ch = decoded.iter().map(|d| d.anim.height()).max().unwrap_or(1);
    check_size(cw, ch)?;

    // Timeline: every moment some layer changes frame, within the longest loop.
    let period = decoded.iter().map(|d| d.total).max().unwrap_or(0);
    let mut times: Vec<u32> = vec![0];
    if period > 0 {
        for d in decoded
            .iter()
            .filter(|d| d.total > 0 && d.anim.frames.len() > 1)
        {
            let mut base = 0;
            while base < period && times.len() <= limits::MAX_FRAMES * 4 {
                times.extend(d.starts.iter().map(|s| base + s).filter(|t| *t < period));
                base += d.total;
            }
        }
    }
    times.sort_unstable();
    times.dedup();
    times.truncate(limits::MAX_FRAMES);

    let mut budget = PixelBudget::new();
    let mut frames = Vec::with_capacity(times.len());
    for (i, &t) in times.iter().enumerate() {
        budget.take(cw, ch)?;
        let end = times.get(i + 1).copied().unwrap_or(period);
        let mut canvas = Pixmap::new(cw, ch).ok_or_else(|| Error::Invalid("bad canvas".into()))?;
        for d in &decoded {
            let frame = frame_at(d, t);
            draw_layer(&mut canvas, d.layer, frame, smooth)?;
        }
        frames.push(Frame {
            pixmap: canvas,
            delay_ms: end.saturating_sub(t),
        });
    }
    Ok(Animation { frames })
}

fn frame_at<'a>(d: &'a Decoded<'_>, t: u32) -> &'a Pixmap {
    let t = if d.total > 0 { t % d.total } else { 0 };
    let i = d.starts.partition_point(|s| *s <= t).saturating_sub(1);
    &d.anim.frames[i].pixmap
}

fn draw_layer(canvas: &mut Pixmap, layer: &Layer, src: &Pixmap, smooth: bool) -> Result<()> {
    let tinted;
    let src = match layer.tint {
        Some(rgb) => {
            tinted = tint(src, rgb, layer.tint_mode, layer.tint_alpha_threshold)?;
            &tinted
        }
        None => src,
    };
    let s = layer.scale;
    let x = layer.pos.0 * canvas.width() as f32 - layer.anchor.0 * src.width() as f32 * s;
    let y = layer.pos.1 * canvas.height() as f32 - layer.anchor.1 * src.height() as f32 * s;
    let paint = PixmapPaint {
        opacity: layer.opacity,
        blend_mode: blend(layer.mode),
        quality: if smooth {
            FilterQuality::Bicubic
        } else {
            FilterQuality::Nearest
        },
    };
    canvas.draw_pixmap(
        0,
        0,
        src.as_ref(),
        &paint,
        Transform::from_row(s, 0.0, 0.0, s, x, y),
        None,
    );
    Ok(())
}

/// Paint `rgb` over the layer with `mode`, keeping the layer's own alpha.
/// Pixels with alpha below `threshold` (0..255) keep their original colour.
fn tint(src: &Pixmap, rgb: [f32; 3], mode: BlendMode, threshold: f32) -> Result<Pixmap> {
    let mut out = src.clone();
    let mut paint = tiny_skia::Paint::default();
    paint.set_color(
        tiny_skia::Color::from_rgba(rgb[0], rgb[1], rgb[2], 1.0)
            .ok_or_else(|| Error::Invalid("bad tint colour".into()))?,
    );
    paint.blend_mode = blend(mode);
    let rect = tiny_skia::Rect::from_xywh(0.0, 0.0, src.width() as f32, src.height() as f32)
        .ok_or_else(|| Error::Invalid("bad layer size".into()))?;
    out.fill_rect(rect, &paint, Transform::identity(), None);
    // Keep only where the source has pixels.
    let mask = PixmapPaint {
        blend_mode: tiny_skia::BlendMode::DestinationIn,
        ..Default::default()
    };
    out.draw_pixmap(0, 0, src.as_ref(), &mask, Transform::identity(), None);
    // Below the alpha threshold, the original pixel wins.
    for (o, s) in out.pixels_mut().iter_mut().zip(src.pixels()) {
        if f32::from(s.alpha()) < threshold {
            *o = *s;
        }
    }
    Ok(out)
}

fn blend(mode: BlendMode) -> tiny_skia::BlendMode {
    use tiny_skia::BlendMode as T;
    match mode {
        BlendMode::Normal => T::SourceOver,
        BlendMode::Add => T::Plus,
        BlendMode::Multiply => T::Multiply,
        BlendMode::Screen => T::Screen,
        BlendMode::Overlay => T::Overlay,
        BlendMode::Darken => T::Darken,
        BlendMode::Lighten => T::Lighten,
        BlendMode::ColorDodge => T::ColorDodge,
        BlendMode::ColorBurn => T::ColorBurn,
        BlendMode::HardLight => T::HardLight,
        BlendMode::SoftLight => T::SoftLight,
        BlendMode::Difference => T::Difference,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Anchor, Pointer, PointerData};

    fn solid(w: u32, h: u32, rgba: [u8; 4], delay_ms: u32) -> Frame {
        let mut p = Pixmap::new(w, h).expect("pixmap");
        for px in p.data_mut().as_chunks_mut::<4>().0 {
            px.copy_from_slice(&rgba);
        }
        Frame {
            pixmap: p,
            delay_ms,
        }
    }

    /// The layer's pointer data carries an index into `anims`.
    fn layer(idx: u8) -> Layer {
        Layer {
            name: String::new(),
            pointer: Box::new(Pointer {
                hotspot: (0.0, 0.0),
                scale: 1.0,
                data: PointerData::Image(vec![idx]),
            }),
            pos: (0.5, 0.5),
            scale: 1.0,
            opacity: 1.0,
            tint: None,
            tint_mode: BlendMode::Multiply,
            tint_alpha_threshold: 1.0,
            mode: BlendMode::Normal,
            anchor: Anchor(0.5, 0.5),
            hidden: false,
        }
    }

    fn run(layers: &[Layer], anims: Vec<Animation>) -> Animation {
        let decode = move |p: &Pointer| match &p.data {
            PointerData::Image(b) => Ok(anims[b[0] as usize].clone()),
            _ => unreachable!(),
        };
        flatten(layers, true, &decode).expect("flatten")
    }

    #[test]
    fn centered_layers_on_largest_canvas() {
        let big = Animation {
            frames: vec![solid(4, 4, [0, 0, 255, 255], 0)],
        };
        let small = Animation {
            frames: vec![solid(2, 2, [255, 0, 0, 255], 0)],
        };
        let out = run(&[layer(0), layer(1)], vec![big, small]);
        assert_eq!((out.width(), out.height(), out.frames.len()), (4, 4, 1));
        let p = &out.frames[0].pixmap;
        assert_eq!(
            p.pixel(0, 0).expect("px").blue(),
            255,
            "corner shows the big layer"
        );
        assert_eq!(
            p.pixel(1, 1).expect("px").red(),
            255,
            "center shows the small layer on top"
        );
    }

    #[test]
    fn multiply_tint_respects_alpha() {
        let mut white = solid(2, 1, [255, 255, 255, 255], 0);
        white.pixmap.data_mut()[4..].copy_from_slice(&[0, 0, 0, 0]); // one transparent pixel
        let mut l = layer(0);
        l.tint = Some([1.0, 0.5, 0.0]);
        let out = run(
            &[l],
            vec![Animation {
                frames: vec![white],
            }],
        );
        let p = &out.frames[0].pixmap;
        let px = p.pixel(0, 0).expect("px");
        assert_eq!(
            (px.red(), px.green(), px.blue(), px.alpha()),
            (255, 128, 0, 255)
        );
        assert_eq!(
            p.pixel(1, 0).expect("px").alpha(),
            0,
            "transparent stays transparent"
        );
    }

    #[test]
    fn hidden_and_invisible_layers_are_skipped() {
        let a = Animation {
            frames: vec![solid(2, 2, [9, 9, 9, 255], 0)],
        };
        let mut hidden = layer(0);
        hidden.hidden = true;
        let decode = |_: &Pointer| Ok(a.clone());
        assert!(flatten(&[hidden], true, &decode).is_err());
    }

    #[test]
    fn animated_layers_merge_timelines() {
        // Layer A: 2 frames x 100 ms. Layer B: 3 frames x 50 ms (loops within 200 ms).
        let a = Animation {
            frames: vec![
                solid(2, 2, [1, 0, 0, 255], 100),
                solid(2, 2, [2, 0, 0, 255], 100),
            ],
        };
        let b = Animation {
            frames: (0..3).map(|i| solid(1, 1, [0, i, 0, 255], 50)).collect(),
        };
        let out = run(&[layer(0), layer(1)], vec![a, b]);
        let delays: Vec<u32> = out.frames.iter().map(|f| f.delay_ms).collect();
        assert_eq!(
            delays.iter().sum::<u32>(),
            200,
            "one loop of the longest layer"
        );
        assert_eq!(delays, vec![50, 50, 50, 50], "changes at 0, 50, 100, 150");
    }
}
