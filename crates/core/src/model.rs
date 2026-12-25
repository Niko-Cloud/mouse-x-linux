//! Typed skin model. The rest of the crate never touches raw protobuf.
//!
//! `Skin::parse` turns `.curskin` bytes into this model and does all the
//! format quirks in one place:
//! - pointer states and reactive keys arrive as strings and become enums,
//! - composite and reactive pointers keep their data in side fields,
//! - user-props are resolved to their default values right here, so the
//!   decoders only ever see plain numbers and colors,
//! - nesting depth and layer counts are checked (limits.rs).

use std::collections::BTreeMap;
use std::fmt;

use prost::Message;

use crate::error::{Error, Result};
use crate::limits;
use crate::proto;

/// The 16 cursor states Mouse X knows, in the editor's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PointerState {
    Arrow,
    IBeam,
    Wait,
    Busy,
    Cross,
    UpArrow,
    SizeAll,
    SizeVertical,
    SizeHorizontal,
    SizeFDiagonal,
    SizeBDiagonal,
    SplitVertical,
    SplitHorizontal,
    PointingHand,
    Forbidden,
    WhatsThis,
}

impl PointerState {
    pub const ALL: [PointerState; 16] = [
        Self::Arrow,
        Self::IBeam,
        Self::Wait,
        Self::Busy,
        Self::Cross,
        Self::UpArrow,
        Self::SizeAll,
        Self::SizeVertical,
        Self::SizeHorizontal,
        Self::SizeFDiagonal,
        Self::SizeBDiagonal,
        Self::SplitVertical,
        Self::SplitHorizontal,
        Self::PointingHand,
        Self::Forbidden,
        Self::WhatsThis,
    ];

    /// The key used in `.curskin` files.
    pub fn key(self) -> &'static str {
        match self {
            Self::Arrow => "ARROW",
            Self::IBeam => "IBEAM",
            Self::Wait => "WAIT",
            Self::Busy => "BUSY",
            Self::Cross => "CROSS",
            Self::UpArrow => "UPARROW",
            Self::SizeAll => "SIZE_ALL",
            Self::SizeVertical => "SIZE_VERTICAL",
            Self::SizeHorizontal => "SIZE_HORIZONTAL",
            Self::SizeFDiagonal => "SIZE_FDIAGONAL",
            Self::SizeBDiagonal => "SIZE_BDIAGONAL",
            Self::SplitVertical => "SPLIT_VERTICAL",
            Self::SplitHorizontal => "SPLIT_HORIZONTAL",
            Self::PointingHand => "POINTING_HAND",
            Self::Forbidden => "FORBIDDEN",
            Self::WhatsThis => "WHATSTHIS",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.key() == key)
    }
}

impl fmt::Display for PointerState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.key())
    }
}

/// Blend modes, same order as Mouse X's `CompositionMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BlendMode {
    #[default]
    Normal,
    Add,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
}

impl BlendMode {
    fn from_proto(v: i32) -> Self {
        use proto::CompositionMode as C;
        match C::try_from(v).unwrap_or(C::Normal) {
            C::Normal => Self::Normal,
            C::Add => Self::Add,
            C::Multiply => Self::Multiply,
            C::Screen => Self::Screen,
            C::Overlay => Self::Overlay,
            C::Darken => Self::Darken,
            C::Lighten => Self::Lighten,
            C::ColorDodge => Self::ColorDodge,
            C::ColorBurn => Self::ColorBurn,
            C::HardLight => Self::HardLight,
            C::SoftLight => Self::SoftLight,
            C::Difference => Self::Difference,
        }
    }
}

/// Which point of a layer sits at the layer's `pos`. Stored as fractions of
/// the layer size: (0, 0) = top left, (0.5, 0.5) = center, (1, 1) = bottom right.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor(pub f32, pub f32);

impl Anchor {
    fn from_proto(v: i32) -> Self {
        use proto::AnchorPoint as A;
        match A::try_from(v).unwrap_or(A::TopLeft) {
            A::TopLeft => Anchor(0.0, 0.0),
            A::Top => Anchor(0.5, 0.0),
            A::TopRight => Anchor(1.0, 0.0),
            A::Left => Anchor(0.0, 0.5),
            A::Center => Anchor(0.5, 0.5),
            A::Right => Anchor(1.0, 0.5),
            A::BottomLeft => Anchor(0.0, 1.0),
            A::Bottom => Anchor(0.5, 1.0),
            A::BottomRight => Anchor(1.0, 1.0),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Skin {
    pub name: String,
    pub author: String,
    pub description: String,
    /// `padlock`: the author does not allow remixing. We only ever produce a
    /// personal-use theme, never raw assets.
    pub locked: bool,
    /// false = pixel art, scale with nearest neighbour.
    pub anti_aliasing: bool,
    /// Skin-wide scale factor (1.0 when unset).
    pub global_scale: f32,
    pub variants: Vec<Variant>,
}

#[derive(Clone, Debug)]
pub struct Variant {
    pub name: String,
    pub pointers: BTreeMap<PointerState, Pointer>,
}

impl Variant {
    /// Every pointer is procedural: Mouse X draws it with code while it
    /// runs, so there is no image to convert.
    pub fn drawn_by_code(&self) -> bool {
        !self.pointers.is_empty()
            && self
                .pointers
                .values()
                .all(|p| matches!(p.data, PointerData::Procedural))
    }
}

#[derive(Clone, Debug)]
pub struct Pointer {
    /// Normalized 0..1, relative to the image.
    pub hotspot: (f32, f32),
    /// Per-pointer scale factor (1.0 when unset).
    pub scale: f32,
    pub data: PointerData,
}

#[derive(Clone, Debug)]
pub enum PointerData {
    /// A still image, normally PNG.
    Image(Vec<u8>),
    Gif(Vec<u8>),
    Avif(Vec<u8>),
    Svg(String),
    Composite(Vec<Layer>),
    Reactive(Reactive),
    Procedural,
    Invalid,
}

impl PointerData {
    /// Short type name for listings.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Image(_) => "image",
            Self::Gif(_) => "gif",
            Self::Avif(_) => "avif",
            Self::Svg(_) => "svg",
            Self::Composite(_) => "composite",
            Self::Reactive(_) => "reactive",
            Self::Procedural => "procedural",
            Self::Invalid => "invalid",
        }
    }
}

/// One composite layer, with user-props already resolved to values.
#[derive(Clone, Debug)]
pub struct Layer {
    pub name: String,
    pub pointer: Box<Pointer>,
    /// Normalized position of the anchor on the canvas.
    pub pos: (f32, f32),
    /// 1.0 = original size.
    pub scale: f32,
    /// 0.0..=1.0
    pub opacity: f32,
    /// Linear RGB 0..1, `None` = no tint.
    pub tint: Option<[f32; 3]>,
    pub tint_mode: BlendMode,
    /// Pixels with alpha (0..255) below this are left untinted.
    pub tint_alpha_threshold: f32,
    pub mode: BlendMode,
    pub anchor: Anchor,
    pub hidden: bool,
}

/// Reactive pointer: Xcursor cannot react to input, so we only keep the idle loop.
#[derive(Clone, Debug)]
pub struct Reactive {
    pub idle_loop: Option<Box<Pointer>>,
    /// Names of events we cannot express (click, move directions).
    pub dropped_events: Vec<String>,
}

impl Skin {
    /// Parse `.curskin` bytes. The caller is responsible for the file size limit.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let bytes = proto::drop_mismatched_fields(bytes);
        let raw = proto::CursorSkin::decode(&*bytes)
            .map_err(|e| Error::Invalid(format!("not a .curskin file: {e}")))?;
        Self::from_proto(raw)
    }

    pub fn load(path: &std::path::Path) -> Result<Self> {
        let bytes = crate::error::read_limited(path, limits::MAX_SKIN_BYTES)?;
        Self::parse(&bytes)
    }

    fn from_proto(raw: proto::CursorSkin) -> Result<Self> {
        let props = raw.user_properties.map(|p| p.props).unwrap_or_default();
        let mut variants = Vec::with_capacity(raw.variants.len());
        for v in raw.variants {
            let mut pointers = BTreeMap::new();
            for (key, p) in v.pointers {
                match PointerState::from_key(&key) {
                    Some(state) => {
                        pointers.insert(state, convert_pointer(p, &props, 0)?);
                    }
                    None => tracing::debug!("skipping unknown pointer state {key:?}"),
                }
            }
            variants.push(Variant {
                name: v.name,
                pointers,
            });
        }
        if variants.is_empty() {
            return Err(Error::Invalid("skin has no variants".into()));
        }
        Ok(Skin {
            name: raw.name,
            author: raw.author,
            description: raw.description,
            locked: raw.padlock,
            anti_aliasing: raw.anti_aliasing,
            global_scale: or_one(raw.global_scale),
            variants,
        })
    }

    /// Pick a variant by exact name (case-insensitive) or index.
    pub fn variant(&self, which: Option<&str>) -> Result<&Variant> {
        let Some(which) = which else {
            return Ok(&self.variants[0]);
        };
        if let Some(v) = self
            .variants
            .iter()
            .find(|v| v.name.eq_ignore_ascii_case(which))
        {
            return Ok(v);
        }
        if let Ok(i) = which.parse::<usize>()
            && let Some(v) = self.variants.get(i)
        {
            return Ok(v);
        }
        let names: Vec<_> = self.variants.iter().map(|v| v.name.as_str()).collect();
        Err(Error::Other(format!(
            "no variant {which:?}; available: {}",
            names.join(", ")
        )))
    }
}

/// proto3 floats default to 0 when unset; treat 0 (and junk) as "1".
fn or_one(v: f32) -> f32 {
    if v.is_finite() && v > 0.0 { v } else { 1.0 }
}

fn convert_pointer(p: proto::Pointer, props: &[proto::UserProp], depth: u32) -> Result<Pointer> {
    if depth > limits::MAX_DEPTH {
        return Err(Error::Limit("pointers nested too deeply".into()));
    }
    let hotspot = p
        .hotspot_pos
        .map(|h| (clamp01(h.x), clamp01(h.y)))
        .unwrap_or((0.0, 0.0));
    use proto::PointerDataType as T;
    let data = match T::try_from(p.r#type).unwrap_or(T::Invalid) {
        T::Img => PointerData::Image(p.data),
        T::Gif => PointerData::Gif(p.data),
        T::Avif => PointerData::Avif(p.data),
        T::Svg => PointerData::Svg(
            String::from_utf8(p.data).map_err(|_| Error::Invalid("SVG is not UTF-8".into()))?,
        ),
        T::Composite => {
            let layers = p.data_composite.map(|c| c.layers).unwrap_or_default();
            if layers.len() > limits::MAX_LAYERS {
                return Err(Error::Limit(format!("{} layers", layers.len())));
            }
            let mut out = Vec::with_capacity(layers.len());
            for l in layers {
                if let Some(layer) = convert_layer(l, props, depth)? {
                    out.push(layer);
                }
            }
            PointerData::Composite(out)
        }
        T::Reactive => convert_reactive(p.data_reactive.unwrap_or_default(), props, depth)?,
        T::ProceduralBouncyball => PointerData::Procedural,
        T::Invalid => PointerData::Invalid,
    };
    Ok(Pointer {
        hotspot,
        scale: or_one(p.scale),
        data,
    })
}

fn convert_layer(
    l: proto::CompositePointerLayer,
    props: &[proto::UserProp],
    depth: u32,
) -> Result<Option<Layer>> {
    let Some(data) = l.data else {
        return Ok(None);
    };
    let pointer = Box::new(convert_pointer(data, props, depth + 1)?);

    let scale_pct = find_prop(props, &l.scale_userprop)
        .and_then(prop_number)
        .unwrap_or(l.scale);
    let opacity_pct = find_prop(props, &l.opacity_userprop)
        .and_then(prop_number)
        .unwrap_or(l.opacity);
    let hidden = find_prop(props, &l.hidden_userprop)
        .and_then(|p| p.checkbox.as_ref().map(|c| c.default_value))
        .unwrap_or(l.hidden);

    let tint = match find_prop(props, &l.tint_userprop).and_then(prop_color) {
        Some(c) => Some(c),
        None => l.tint.and_then(|t| {
            let rgb = [t.x, t.y, t.z];
            // An all-zero tint is the proto3 "unset" value, not "paint it black".
            if rgb.iter().all(|c| *c == 0.0) {
                return None;
            }
            // Accept both 0..1 and 0..255 encodings.
            let div = if rgb.iter().any(|c| *c > 1.0) {
                255.0
            } else {
                1.0
            };
            Some(rgb.map(|c| clamp01(c / div)))
        }),
    };

    Ok(Some(Layer {
        name: l.layer_name,
        pointer,
        pos: l.pos.map(|p| (p.x, p.y)).unwrap_or((0.5, 0.5)),
        scale: pct(scale_pct, 100.0).clamp(0.01, 16.0),
        opacity: clamp01(pct(opacity_pct, 100.0)),
        tint,
        tint_mode: BlendMode::from_proto(l.tint_composition_mode),
        tint_alpha_threshold: l.tint_alpha_threshold.clamp(0.0, 255.0),
        mode: BlendMode::from_proto(l.composition_mode),
        anchor: Anchor::from_proto(l.anchor_point),
        hidden,
    }))
}

fn convert_reactive(
    r: proto::ReactivePointer,
    props: &[proto::UserProp],
    depth: u32,
) -> Result<PointerData> {
    let mut idle_loop = None;
    let mut dropped_events = Vec::new();
    for (event, seq) in r.events {
        if !matches!(event.as_str(), "EVT_IDLE" | "1") {
            dropped_events.push(event);
            continue;
        }
        for (stage, p) in seq.stages {
            if matches!(stage.as_str(), "STAGE_LOOP" | "2") {
                idle_loop = Some(Box::new(convert_pointer(p, props, depth + 1)?));
            }
        }
    }
    Ok(PointerData::Reactive(Reactive {
        idle_loop,
        dropped_events,
    }))
}

/// User-props are referenced by `key`, but some built-in skins leave the key
/// empty and only set a title ("Color" for the reference "color").
fn find_prop<'a>(props: &'a [proto::UserProp], name: &str) -> Option<&'a proto::UserProp> {
    if name.is_empty() {
        return None;
    }
    props
        .iter()
        .find(|p| p.key == name)
        .or_else(|| props.iter().find(|p| p.title.eq_ignore_ascii_case(name)))
}

fn prop_number(p: &proto::UserProp) -> Option<f32> {
    p.slider
        .as_ref()
        .map(|s| s.default_value)
        .or_else(|| p.spinbox.as_ref().map(|s| s.default_value as f32))
}

fn prop_color(p: &proto::UserProp) -> Option<[f32; 3]> {
    parse_color(&p.color.as_ref()?.default_value)
}

/// `#rrggbb` or Qt's `#aarrggbb` (alpha ignored) into 0..1 floats.
pub fn parse_color(s: &str) -> Option<[f32; 3]> {
    let hex = s.strip_prefix('#')?;
    if !hex.is_ascii() {
        return None;
    }
    let rgb = match hex.len() {
        6 => hex,
        8 => &hex[2..],
        _ => return None,
    };
    let v = u32::from_str_radix(rgb, 16).ok()?;
    Some([
        ((v >> 16) & 0xff) as f32 / 255.0,
        ((v >> 8) & 0xff) as f32 / 255.0,
        (v & 0xff) as f32 / 255.0,
    ])
}

/// Percent field to fraction, with proto3 "unset = 0" read as `default`.
fn pct(v: f32, default: f32) -> f32 {
    let v = if v.is_finite() && v != 0.0 {
        v
    } else {
        default
    };
    v / 100.0
}

fn clamp01(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn img_pointer(bytes: Vec<u8>) -> proto::Pointer {
        proto::Pointer {
            data: bytes,
            r#type: proto::PointerDataType::Img as i32,
            hotspot_pos: Some(proto::Vector2 { x: 0.25, y: 0.5 }),
            ..Default::default()
        }
    }

    pub fn skin_with(pointers: Vec<(&str, proto::Pointer)>) -> proto::CursorSkin {
        proto::CursorSkin {
            name: "Test".into(),
            variants: vec![proto::Variant {
                name: "Default".into(),
                pointers: pointers
                    .into_iter()
                    .map(|(k, p)| (k.to_string(), p))
                    .collect(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn roundtrip(raw: proto::CursorSkin) -> Skin {
        Skin::parse(&raw.encode_to_vec()).expect("parse")
    }

    #[test]
    fn states_round_trip_through_keys() {
        for s in PointerState::ALL {
            assert_eq!(PointerState::from_key(s.key()), Some(s));
        }
    }

    #[test]
    fn simple_image_skin() {
        let skin = roundtrip(skin_with(vec![
            ("ARROW", img_pointer(vec![1, 2, 3])),
            ("NOT_A_STATE", img_pointer(vec![])),
        ]));
        let v = skin.variant(None).expect("variant");
        assert_eq!(v.pointers.len(), 1);
        let p = &v.pointers[&PointerState::Arrow];
        assert_eq!(p.hotspot, (0.25, 0.5));
        assert_eq!(p.scale, 1.0, "unset scale reads as 1");
        assert_eq!(skin.global_scale, 1.0);
        assert!(matches!(&p.data, PointerData::Image(b) if b == &[1, 2, 3]));
    }

    #[test]
    fn variant_lookup_by_name_and_index() {
        let mut raw = skin_with(vec![]);
        raw.variants.push(proto::Variant {
            name: "Dark".into(),
            ..Default::default()
        });
        let skin = roundtrip(raw);
        assert_eq!(skin.variant(Some("dark")).expect("by name").name, "Dark");
        assert_eq!(skin.variant(Some("1")).expect("by index").name, "Dark");
        assert!(skin.variant(Some("nope")).is_err());
    }

    #[test]
    fn composite_resolves_userprops_by_title() {
        // Shaped like the built-in Chunky skin: tint comes from a prop with an empty key.
        let layer = proto::CompositePointerLayer {
            layer_name: "Base".into(),
            data: Some(img_pointer(vec![9])),
            scale: 100.0,
            opacity: 50.0,
            tint: Some(proto::Vector3::default()),
            tint_composition_mode: proto::CompositionMode::Multiply as i32,
            anchor_point: proto::AnchorPoint::Center as i32,
            tint_userprop: "color".into(),
            ..Default::default()
        };
        let mut raw = skin_with(vec![(
            "ARROW",
            proto::Pointer {
                r#type: proto::PointerDataType::Composite as i32,
                data_composite: Some(proto::CompositePointer {
                    layers: vec![layer],
                }),
                ..Default::default()
            },
        )]);
        raw.user_properties = Some(proto::UserProps {
            props: vec![proto::UserProp {
                title: "Color".into(),
                color: Some(proto::UserPropColor {
                    default_value: "#ff8000".into(),
                }),
                ..Default::default()
            }],
        });
        let skin = roundtrip(raw);
        let PointerData::Composite(layers) = &skin.variants[0].pointers[&PointerState::Arrow].data
        else {
            panic!("expected composite");
        };
        let l = &layers[0];
        assert_eq!(l.tint, Some([1.0, 128.0 / 255.0, 0.0]));
        assert_eq!(l.tint_mode, BlendMode::Multiply);
        assert_eq!(l.anchor, Anchor(0.5, 0.5));
        assert_eq!(l.scale, 1.0);
        assert_eq!(l.opacity, 0.5);
    }

    #[test]
    fn reactive_keeps_idle_loop_by_name_or_number() {
        for (evt, stage) in [("EVT_IDLE", "STAGE_LOOP"), ("1", "2")] {
            let mut idle = proto::ReactivePointerSequence::default();
            idle.stages.insert(stage.into(), img_pointer(vec![7]));
            let mut r = proto::ReactivePointer::default();
            r.events.insert(evt.into(), idle);
            r.events.insert(
                "EVT_MOUSEBUTTON".into(),
                proto::ReactivePointerSequence::default(),
            );
            let skin = roundtrip(skin_with(vec![(
                "ARROW",
                proto::Pointer {
                    r#type: proto::PointerDataType::Reactive as i32,
                    data_reactive: Some(r),
                    ..Default::default()
                },
            )]));
            let PointerData::Reactive(r) = &skin.variants[0].pointers[&PointerState::Arrow].data
            else {
                panic!("expected reactive");
            };
            assert!(r.idle_loop.is_some());
            assert_eq!(r.dropped_events, vec!["EVT_MOUSEBUTTON".to_string()]);
        }
    }

    #[test]
    fn rejects_garbage_and_deep_nesting() {
        assert!(Skin::parse(b"\xff\xff\xff\xff").is_err());
        assert!(Skin::parse(&proto::CursorSkin::default().encode_to_vec()).is_err());

        // Composite inside composite, deeper than MAX_DEPTH.
        let mut p = img_pointer(vec![]);
        for _ in 0..=limits::MAX_DEPTH + 1 {
            p = proto::Pointer {
                r#type: proto::PointerDataType::Composite as i32,
                data_composite: Some(proto::CompositePointer {
                    layers: vec![proto::CompositePointerLayer {
                        data: Some(p),
                        ..Default::default()
                    }],
                }),
                ..Default::default()
            };
        }
        let raw = skin_with(vec![("ARROW", p)]);
        assert!(matches!(
            Skin::parse(&raw.encode_to_vec()),
            Err(Error::Limit(_))
        ));
    }

    #[test]
    fn tolerates_stray_field_with_wrong_wire_type() {
        // Shaped like the built-in Duck skin: field 7 appears as the float
        // global_scale AND as a varint left over from an older schema.
        let mut bytes = skin_with(vec![("ARROW", img_pointer(vec![1]))]).encode_to_vec();
        bytes.extend_from_slice(&[0x3d, 0, 0, 0x40, 0x40]); // 7: fixed32 3.0
        bytes.extend_from_slice(&[0x38, 0x08]); // 7: varint 8
        let skin = Skin::parse(&bytes).expect("parse");
        assert_eq!(skin.global_scale, 3.0);
    }

    #[test]
    fn colors() {
        assert_eq!(parse_color("#ffffff"), Some([1.0, 1.0, 1.0]));
        assert_eq!(parse_color("#80000000"), Some([0.0, 0.0, 0.0]));
        assert_eq!(parse_color("red"), None);
        assert_eq!(parse_color("#zzzzzz"), None);
        assert_eq!(
            parse_color("#a\u{20ac}bcdefg"),
            None,
            "non-ASCII must not panic"
        );
    }
}
