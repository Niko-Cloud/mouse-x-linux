//! Skin variant -> encoded Xcursor files, one per pointer state.
//!
//! Each pointer is decoded once and then fitted to every requested size
//! (SVG is re-rendered per size instead). Pointers are independent, so they
//! are converted in parallel.

use std::collections::BTreeMap;

use rayon::prelude::*;

use crate::decode::{self, Animation, Svg};
use crate::error::{Error, Result};
use crate::limits;
use crate::model::{Pointer, PointerData, PointerState, Skin, Variant};
use crate::render::{self, SizedCursor};
use crate::xcursor;

pub const DEFAULT_SIZES: &[u32] = &[24, 32, 48, 64, 96];

/// Sizes offered for the active cursor. Bigger than 96 suits character
/// skins drawn small inside their image. niri rejects xcursor-size above
/// 255, so 192 is the top.
pub const SIZE_CHOICES: &[u32] = &[24, 32, 40, 48, 64, 80, 96, 128, 160, 192];

/// Animation speeds offered in the app. Any value in `SPEED_RANGE` works.
pub const SPEED_CHOICES: &[f32] = &[0.25, 0.5, 0.75, 1.0, 1.5, 2.0];
pub const SPEED_RANGE: std::ops::RangeInclusive<f32> = 0.25..=4.0;

#[derive(Clone, Debug)]
pub struct Options {
    /// Nominal sizes to generate.
    pub sizes: Vec<u32>,
    /// Frame cap after merging duplicates.
    pub max_frames: usize,
    /// Multiply sizes by the skin's `global_scale` and the pointer's `scale`.
    /// Off by default: the formula is inferred, and it makes some skins
    /// (Ducky, global_scale 3) far larger than the size the user asked for.
    pub respect_skin_scale: bool,
    /// Animation playback speed: 0.5 plays at half speed, 2.0 at double.
    pub speed: f32,
}

impl Options {
    /// Make sure `size` is generated: the cursor library never scales a
    /// theme up, so an active size missing from the theme would fall back
    /// to the largest one present.
    pub fn with_size(mut self, size: u32) -> Self {
        if !self.sizes.contains(&size) {
            self.sizes.push(size);
        }
        self
    }
}

impl Default for Options {
    fn default() -> Self {
        Options {
            sizes: DEFAULT_SIZES.to_vec(),
            max_frames: limits::MAX_FRAMES,
            respect_skin_scale: false,
            speed: 1.0,
        }
    }
}

#[derive(Debug, Default)]
pub struct Output {
    /// Encoded Xcursor file per state the skin provides.
    pub cursors: BTreeMap<PointerState, Vec<u8>>,
    /// Things the user should know (skipped states, dropped events).
    pub notes: Vec<String>,
}

/// Convert every pointer of a variant. Pointers that fail are skipped with a
/// note; the conversion fails only if no pointer at all could be converted.
pub fn convert(skin: &Skin, variant: &Variant, opts: &Options) -> Result<Output> {
    if variant.drawn_by_code() {
        return Err(Error::Unsupported(
            "this skin is procedural: Mouse X draws it with code while it runs, \
             so there are no images to convert"
                .into(),
        ));
    }
    let sizes = clean_sizes(&opts.sizes)?;
    if !SPEED_RANGE.contains(&opts.speed) {
        return Err(Error::Other(format!(
            "speed {} is out of range (allowed: {} to {})",
            opts.speed,
            SPEED_RANGE.start(),
            SPEED_RANGE.end()
        )));
    }
    let results: Vec<(PointerState, Result<Vec<u8>>, Vec<String>)> = variant
        .pointers
        .par_iter()
        .map(|(&state, pointer)| {
            let mut notes = Vec::new();
            let r = convert_pointer(skin, pointer, &sizes, opts, &mut notes);
            (state, r, notes)
        })
        .collect();

    let mut out = Output::default();
    for (state, result, notes) in results {
        out.notes
            .extend(notes.into_iter().map(|n| format!("{state}: {n}")));
        match result {
            Ok(bytes) => {
                out.cursors.insert(state, bytes);
            }
            Err(e) => out.notes.push(format!("{state}: skipped ({e})")),
        }
    }
    if out.cursors.is_empty() {
        return Err(Error::Unsupported(format!(
            "no pointer of \"{}\" could be converted ({})",
            variant.name,
            out.notes.join("; ")
        )));
    }
    Ok(out)
}

fn clean_sizes(sizes: &[u32]) -> Result<Vec<u32>> {
    let mut s: Vec<u32> = sizes
        .iter()
        .copied()
        .filter(|n| (8..=256).contains(n))
        .collect();
    s.sort_unstable();
    s.dedup();
    if s.is_empty() {
        return Err(Error::Other("no valid sizes (allowed: 8 to 256)".into()));
    }
    Ok(s)
}

/// Decoded form of a pointer: a bitmap animation, or an SVG to render per size.
enum Source {
    Raster(Animation),
    Vector(Box<Svg>),
}

fn convert_pointer(
    skin: &Skin,
    pointer: &Pointer,
    sizes: &[u32],
    opts: &Options,
    notes: &mut Vec<String>,
) -> Result<Vec<u8>> {
    let (source, hotspot) = prepare(skin, pointer, opts.max_frames, opts.speed, notes)?;
    let factor = if opts.respect_skin_scale {
        skin.global_scale * pointer.scale
    } else {
        1.0
    };
    let smooth = skin.anti_aliasing;

    let mut sized: Vec<SizedCursor> = Vec::with_capacity(sizes.len());
    for &nominal in sizes {
        let longest = ((nominal as f32 * factor).round() as u32)
            .clamp(1, (nominal * 4).min(limits::MAX_IMAGE_SIDE));
        let cursor = match &source {
            Source::Raster(anim) => render::fit(anim, longest, hotspot, smooth)?,
            Source::Vector(svg) => render::fit(&svg.render(longest)?, longest, hotspot, smooth)?,
        };
        sized.push(SizedCursor { nominal, ..cursor });
    }
    xcursor::encode(&sized)
}

/// Resolve reactive pointers to their idle loop and decode the image once.
/// Top-level SVG stays vector so every size is rendered sharp.
fn prepare(
    skin: &Skin,
    pointer: &Pointer,
    max_frames: usize,
    speed: f32,
    notes: &mut Vec<String>,
) -> Result<(Source, (f32, f32))> {
    let data_ptr = match &pointer.data {
        PointerData::Reactive(r) => {
            if !r.dropped_events.is_empty() {
                notes.push(format!(
                    "reactive events not supported, idle animation only ({})",
                    r.dropped_events.join(", ")
                ));
            }
            r.idle_loop
                .as_deref()
                .ok_or_else(|| Error::Unsupported("reactive pointer without idle loop".into()))?
        }
        _ => pointer,
    };
    let source = match &data_ptr.data {
        PointerData::Svg(text) => Source::Vector(Box::new(Svg::parse(text)?)),
        _ => Source::Raster(render::retime(
            render::tidy(
                decode::decode_pointer(data_ptr, skin.anti_aliasing, 1)?,
                max_frames,
            ),
            speed,
        )),
    };
    // A reactive pointer keeps the outer pointer's hotspot.
    Ok((source, pointer.hotspot))
}

/// Render one pointer with its longer side at `longest` px, exactly as the
/// converter would (same decoders, limits and frame tidying). For previews.
pub fn preview(skin: &Skin, pointer: &Pointer, longest: u32) -> Result<SizedCursor> {
    let longest = longest.clamp(1, limits::MAX_IMAGE_SIDE);
    let (source, hotspot) = prepare(skin, pointer, limits::MAX_FRAMES, 1.0, &mut Vec::new())?;
    let smooth = skin.anti_aliasing;
    match &source {
        Source::Raster(anim) => render::fit(anim, longest, hotspot, smooth),
        Source::Vector(svg) => render::fit(&svg.render(longest)?, longest, hotspot, smooth),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Skin;
    use crate::proto;
    use prost::Message;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([200, 10, 10, 255]));
        let mut out = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .expect("png");
        out
    }

    fn skin(pointers: Vec<(&str, proto::Pointer)>) -> Skin {
        let raw = crate::model::tests::skin_with(pointers);
        Skin::parse(&raw.encode_to_vec()).expect("skin")
    }

    #[test]
    fn with_size_adds_a_missing_size_once() {
        let o = Options::default()
            .with_size(128)
            .with_size(128)
            .with_size(24);
        assert_eq!(o.sizes, vec![24, 32, 48, 64, 96, 128]);
        assert!(SIZE_CHOICES.iter().all(|&s| s <= 255), "niri limit");
    }

    #[test]
    fn converts_all_sizes_and_skips_bad_pointers() {
        let s = skin(vec![
            ("ARROW", crate::model::tests::img_pointer(png(200, 250))),
            ("IBEAM", crate::model::tests::img_pointer(b"junk".to_vec())),
            (
                "WAIT",
                proto::Pointer {
                    r#type: proto::PointerDataType::ProceduralBouncyball as i32,
                    ..Default::default()
                },
            ),
        ]);
        let out = convert(&s, &s.variants[0], &Options::default()).expect("convert");
        assert_eq!(
            out.cursors.keys().copied().collect::<Vec<_>>(),
            vec![PointerState::Arrow]
        );
        assert_eq!(out.notes.len(), 2, "{:?}", out.notes);

        let p = preview(&s, &s.variants[0].pointers[&PointerState::Arrow], 64).expect("preview");
        assert_eq!(
            (p.width, p.height),
            (51, 64),
            "longer side fitted, aspect kept"
        );
        assert!(preview(&s, &s.variants[0].pointers[&PointerState::Wait], 64).is_err());

        let images = xcursor::decode(&out.cursors[&PointerState::Arrow]).expect("xcursor");
        let got: Vec<_> = images
            .iter()
            .map(|i| (i.nominal, i.width, i.height, i.xhot, i.yhot))
            .collect();
        assert_eq!(
            got,
            vec![
                (24, 19, 24, 5, 12),
                (32, 26, 32, 7, 16),
                (48, 38, 48, 10, 24),
                (64, 51, 64, 13, 32),
                (96, 77, 96, 19, 48)
            ]
        );
    }

    #[test]
    fn skin_scale_is_opt_in_and_capped() {
        let mut raw = crate::model::tests::skin_with(vec![(
            "ARROW",
            crate::model::tests::img_pointer(png(16, 16)),
        )]);
        raw.global_scale = 3.0;
        let s = Skin::parse(&raw.encode_to_vec()).expect("skin");
        let one = |respect| {
            let opts = Options {
                sizes: vec![32],
                respect_skin_scale: respect,
                ..Options::default()
            };
            let out = convert(&s, &s.variants[0], &opts).expect("convert");
            xcursor::decode(&out.cursors[&PointerState::Arrow]).expect("x")[0].width
        };
        assert_eq!(one(false), 32);
        assert_eq!(one(true), 96);
    }

    #[test]
    fn procedural_skin_says_why() {
        let procedural = || proto::Pointer {
            r#type: proto::PointerDataType::ProceduralBouncyball as i32,
            ..Default::default()
        };
        let s = skin(vec![("ARROW", procedural()), ("WAIT", procedural())]);
        assert!(s.variants[0].drawn_by_code());
        let e = convert(&s, &s.variants[0], &Options::default()).expect_err("procedural");
        assert!(e.to_string().contains("procedural"), "{e}");
        let mixed = skin(vec![
            ("ARROW", crate::model::tests::img_pointer(png(4, 4))),
            ("WAIT", procedural()),
        ]);
        assert!(!mixed.variants[0].drawn_by_code());
    }

    #[test]
    fn nothing_convertible_is_an_error() {
        let s = skin(vec![("ARROW", crate::model::tests::img_pointer(vec![]))]);
        assert!(convert(&s, &s.variants[0], &Options::default()).is_err());
        let s = skin(vec![("ARROW", crate::model::tests::img_pointer(png(4, 4)))]);
        let opts = Options {
            sizes: vec![1, 9999],
            ..Options::default()
        };
        assert!(convert(&s, &s.variants[0], &opts).is_err(), "no valid size");
        let opts = Options {
            speed: 10.0,
            ..Options::default()
        };
        assert!(
            convert(&s, &s.variants[0], &opts).is_err(),
            "speed out of range"
        );
    }
}
