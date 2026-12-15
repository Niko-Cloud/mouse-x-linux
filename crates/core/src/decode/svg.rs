//! SVG pointers, rendered with resvg at each output size so they stay sharp.
//!
//! Hardening: usvg is built without fonts and without raster
//! image support, and the `href` string resolver is replaced so an SVG can
//! never make us read a file from disk (the default resolver would read any
//! path it is given).

use resvg::tiny_skia::Transform;
use resvg::usvg;

use super::{Animation, Pixmap, check_size};
use crate::error::{Error, Result};
use crate::limits;

/// Parsed SVG, reusable for several output sizes.
pub struct Svg {
    tree: usvg::Tree,
}

impl Svg {
    pub fn parse(text: &str) -> Result<Self> {
        if text.len() > limits::MAX_SVG_BYTES {
            return Err(Error::Limit(format!("SVG is {} bytes", text.len())));
        }
        let options = usvg::Options {
            resources_dir: None,
            ..Default::default()
        };
        let resolvers = usvg::Resolvers {
            image_href: usvg::ImageHrefResolver {
                resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
                resolve_string: Box::new(|href, _, _| {
                    tracing::debug!("SVG references external file {href:?}; ignored");
                    None
                }),
            },
        };
        let tree = usvg::Tree::from_str(text, &options, &resolvers)
            .map_err(|e| Error::Invalid(format!("SVG: {e}")))?;
        Ok(Svg { tree })
    }

    /// Intrinsic size in CSS pixels.
    pub fn size(&self) -> (f32, f32) {
        let s = self.tree.size();
        (s.width(), s.height())
    }

    /// Render so the longer side is `longest` pixels, keeping the aspect ratio.
    pub fn render(&self, longest: u32) -> Result<Animation> {
        let (w, h) = self.size();
        let scale = longest as f32 / w.max(h);
        let pw = ((w * scale).round() as u32).max(1);
        let ph = ((h * scale).round() as u32).max(1);
        check_size(pw, ph)?;
        let mut pixmap =
            Pixmap::new(pw, ph).ok_or_else(|| Error::Invalid("bad SVG size".into()))?;
        resvg::render(
            &self.tree,
            Transform::from_scale(scale, scale),
            &mut pixmap.as_mut(),
        );
        Ok(Animation::still(pixmap))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SQUARE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10">
        <rect width="10" height="10" fill="#ff0000"/></svg>"##;

    #[test]
    fn renders_at_requested_size() {
        let svg = Svg::parse(SQUARE).expect("parse");
        assert_eq!(svg.size(), (20.0, 10.0));
        for longest in [24, 48, 96] {
            let a = svg.render(longest).expect("render");
            assert_eq!((a.width(), a.height()), (longest, longest / 2));
            let px = a.frames[0].pixmap.pixel(1, 1).expect("pixel");
            assert_eq!((px.red(), px.alpha()), (255, 255), "left half is red");
            let px = a.frames[0].pixmap.pixel(longest - 1, 1).expect("pixel");
            assert_eq!(px.alpha(), 0, "right half is empty");
        }
    }

    #[test]
    fn never_reads_local_files() {
        // A nested SVG file on disk. The default usvg resolver would load and
        // draw it (red); ours must ignore it.
        let dir = tempfile::tempdir().expect("tmp");
        let inner = dir.path().join("inner.svg");
        std::fs::write(&inner, SQUARE).expect("write");
        let text = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="8" height="8">
               <image width="8" height="8" xlink:href="{}"/></svg>"#,
            inner.display()
        );
        let a = Svg::parse(&text).expect("parse").render(8).expect("render");
        assert!(
            a.frames[0].pixmap.pixels().iter().all(|p| p.alpha() == 0),
            "external file must not be drawn"
        );
    }

    #[test]
    fn rejects_bad_input() {
        assert!(Svg::parse("not svg").is_err());
        assert!(Svg::parse(&"x".repeat(limits::MAX_SVG_BYTES + 1)).is_err());
        let svg = Svg::parse(SQUARE).expect("parse");
        assert!(svg.render(limits::MAX_IMAGE_SIDE + 1).is_err());
    }
}
