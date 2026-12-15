//! Raw protobuf types of the `.curskin` format (package `CursorProtoBuf`).
//!
//! Written by hand from the descriptor recovered from Mouse X 1.5.6
//! (readable copy in `proto/cursorskin.proto`).
//! Field numbers and types must match that descriptor exactly. Fields we never
//! read are still listed so the structure is documented, except bytes we do not
//! need (thumbnail background), which prost then skips cheaply.
//!
//! Only `model.rs` touches these types; the rest of the crate uses the typed model.

use std::borrow::Cow;
use std::collections::BTreeMap;

#[derive(Clone, PartialEq, prost::Message)]
pub struct Vector2 {
    #[prost(float, tag = "1")]
    pub x: f32,
    #[prost(float, tag = "2")]
    pub y: f32,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct Vector3 {
    #[prost(float, tag = "1")]
    pub x: f32,
    #[prost(float, tag = "2")]
    pub y: f32,
    #[prost(float, tag = "3")]
    pub z: f32,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct CompositePointerLayer {
    #[prost(string, tag = "1")]
    pub layer_name: String,
    #[prost(message, optional, tag = "2")]
    pub data: Option<Pointer>,
    #[prost(message, optional, tag = "3")]
    pub pos: Option<Vector2>,
    /// Percent (100 = original size).
    #[prost(float, tag = "4")]
    pub scale: f32,
    /// Percent (100 = opaque).
    #[prost(float, tag = "5")]
    pub opacity: f32,
    #[prost(message, optional, tag = "6")]
    pub tint: Option<Vector3>,
    #[prost(enumeration = "CompositionMode", tag = "7")]
    pub tint_composition_mode: i32,
    #[prost(enumeration = "CompositionMode", tag = "8")]
    pub composition_mode: i32,
    #[prost(enumeration = "AnchorPoint", tag = "9")]
    pub anchor_point: i32,
    #[prost(string, tag = "10")]
    pub scale_userprop: String,
    #[prost(string, tag = "11")]
    pub opacity_userprop: String,
    #[prost(string, tag = "12")]
    pub tint_userprop: String,
    #[prost(float, tag = "13")]
    pub tint_alpha_threshold: f32,
    #[prost(bool, tag = "14")]
    pub hidden: bool,
    #[prost(string, tag = "15")]
    pub hidden_userprop: String,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct CompositePointer {
    #[prost(message, repeated, tag = "1")]
    pub layers: Vec<CompositePointerLayer>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct ReactivePointerSequence {
    /// Key: `ReactivePointerStage` name (`"STAGE_LOOP"`) or number as text.
    #[prost(btree_map = "string, message", tag = "1")]
    pub stages: BTreeMap<String, Pointer>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct ReactivePointer {
    /// Key: `ReactivePointerEvent` name (`"EVT_IDLE"`) or number as text.
    #[prost(btree_map = "string, message", tag = "1")]
    pub events: BTreeMap<String, ReactivePointerSequence>,
    #[prost(bool, tag = "2")]
    pub always_restart_animations: bool,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct Pointer {
    /// Image bytes (PNG/GIF/AVIF) or UTF-8 SVG text, depending on `type`.
    #[prost(bytes = "vec", tag = "1")]
    pub data: Vec<u8>,
    #[prost(enumeration = "PointerDataType", tag = "2")]
    pub r#type: i32,
    /// Normalized 0..1 relative to the image.
    #[prost(message, optional, tag = "3")]
    pub hotspot_pos: Option<Vector2>,
    #[prost(float, tag = "4")]
    pub scale: f32,
    #[prost(message, optional, tag = "6")]
    pub data_composite: Option<CompositePointer>,
    #[prost(message, optional, tag = "7")]
    pub data_reactive: Option<ReactivePointer>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct Variant {
    #[prost(string, tag = "1")]
    pub name: String,
    #[prost(string, tag = "2")]
    pub description: String,
    /// Key: pointer state name (`"ARROW"`, `"IBEAM"`, ...).
    #[prost(btree_map = "string, message", tag = "4")]
    pub pointers: BTreeMap<String, Pointer>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct UserPropColor {
    /// `#rrggbb` or `#aarrggbb`.
    #[prost(string, tag = "1")]
    pub default_value: String,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct UserPropSlider {
    #[prost(float, tag = "1")]
    pub default_value: f32,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct UserPropCheckbox {
    #[prost(bool, tag = "1")]
    pub default_value: bool,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct UserPropSpinbox {
    #[prost(int32, tag = "1")]
    pub default_value: i32,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct UserProp {
    #[prost(string, tag = "1")]
    pub title: String,
    #[prost(string, tag = "2")]
    pub key: String,
    #[prost(message, optional, tag = "4")]
    pub color: Option<UserPropColor>,
    #[prost(message, optional, tag = "5")]
    pub slider: Option<UserPropSlider>,
    #[prost(message, optional, tag = "6")]
    pub checkbox: Option<UserPropCheckbox>,
    // 7 = combobox (string values): not used by any layer field.
    #[prost(message, optional, tag = "8")]
    pub spinbox: Option<UserPropSpinbox>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct UserProps {
    #[prost(message, repeated, tag = "1")]
    pub props: Vec<UserProp>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct CursorSkin {
    #[prost(message, repeated, tag = "1")]
    pub variants: Vec<Variant>,
    #[prost(string, tag = "2")]
    pub name: String,
    #[prost(string, tag = "3")]
    pub author: String,
    #[prost(bool, tag = "4")]
    pub padlock: bool,
    #[prost(string, tag = "5")]
    pub description: String,
    #[prost(bool, tag = "6")]
    pub anti_aliasing: bool,
    #[prost(float, tag = "7")]
    pub global_scale: f32,
    #[prost(message, optional, tag = "9")]
    pub user_properties: Option<UserProps>,
    // 10 = thumbnail_config (editor only), skipped.
    #[prost(uint64, tag = "11")]
    pub steamworks_last_publishedfileid: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, prost::Enumeration)]
#[repr(i32)]
pub enum PointerDataType {
    Invalid = 0,
    Img = 1,
    Gif = 2,
    Svg = 3,
    ProceduralBouncyball = 4,
    Avif = 5,
    Composite = 6,
    Reactive = 7,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, prost::Enumeration)]
#[repr(i32)]
pub enum CompositionMode {
    Normal = 0,
    Add = 1,
    Multiply = 2,
    Screen = 3,
    Overlay = 4,
    Darken = 5,
    Lighten = 6,
    ColorDodge = 7,
    ColorBurn = 8,
    HardLight = 9,
    SoftLight = 10,
    Difference = 11,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, prost::Enumeration)]
#[repr(i32)]
pub enum AnchorPoint {
    TopLeft = 0,
    Top = 1,
    TopRight = 2,
    Left = 3,
    Center = 4,
    Right = 5,
    BottomLeft = 6,
    Bottom = 7,
    BottomRight = 8,
}

/// Wire type each top-level `CursorSkin` field must have (0 varint,
/// 2 length-delimited, 5 fixed32).
fn expected_wire_type(field: u64) -> Option<u8> {
    match field {
        1 | 2 | 3 | 5 | 8 | 9 | 10 => Some(2),
        4 | 6 | 11 => Some(0),
        7 => Some(5),
        _ => None,
    }
}

/// Remove top-level fields whose wire type does not match the schema.
///
/// Google's protobuf parser skips such fields as unknown; prost rejects the
/// whole message. The built-in Duck skin has field 7 twice (a float and a
/// stray varint from an older schema), so without this it would not load.
/// Returns the input unchanged (no copy) when nothing needs removing, and
/// also when the bytes are malformed, so prost reports the real error.
pub fn drop_mismatched_fields(bytes: &[u8]) -> Cow<'_, [u8]> {
    let mut keep: Vec<std::ops::Range<usize>> = Vec::new();
    let mut dropped = false;
    let mut pos = 0;
    while pos < bytes.len() {
        let start = pos;
        let Some(key) = read_varint(bytes, &mut pos) else {
            return Cow::Borrowed(bytes);
        };
        let wire = (key & 7) as u8;
        let len = match wire {
            0 => match read_varint(bytes, &mut pos) {
                Some(_) => 0,
                None => return Cow::Borrowed(bytes),
            },
            1 => 8,
            2 => match read_varint(bytes, &mut pos).and_then(|l| usize::try_from(l).ok()) {
                Some(l) => l,
                None => return Cow::Borrowed(bytes),
            },
            5 => 4,
            _ => return Cow::Borrowed(bytes),
        };
        pos = match pos.checked_add(len) {
            Some(end) if end <= bytes.len() => end,
            _ => return Cow::Borrowed(bytes),
        };
        if expected_wire_type(key >> 3).is_some_and(|w| w != wire) {
            dropped = true;
        } else {
            keep.push(start..pos);
        }
    }
    if !dropped {
        return Cow::Borrowed(bytes);
    }
    let mut out = Vec::with_capacity(bytes.len());
    for r in keep {
        out.extend_from_slice(&bytes[r]);
    }
    Cow::Owned(out)
}

fn read_varint(bytes: &[u8], pos: &mut usize) -> Option<u64> {
    let mut v: u64 = 0;
    for shift in (0..64).step_by(7) {
        let b = *bytes.get(*pos)?;
        *pos += 1;
        v |= u64::from(b & 0x7f) << shift;
        if b & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}
