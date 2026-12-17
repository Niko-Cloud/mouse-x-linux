//! mousex-core: everything except the command line.
//!
//! Workshop skins are files written by strangers, so every parser in this crate
//! treats its input as hostile: bounded sizes, no panics on bad data, and no
//! `unsafe` outside the libavif wrapper.
#![deny(unsafe_code)]

pub mod actions;
pub mod apply;
pub mod builtin;
pub mod catalog;
pub mod convert;
pub mod custom;
pub mod decode;
pub mod doctor;
pub mod error;
pub mod limits;
pub mod meta;
pub mod model;
pub mod niri;
pub mod paths;
mod proto;
pub mod render;
pub mod state;
pub mod steam;
pub mod theme;
pub mod update;
pub mod xcursor;

pub use catalog::{Catalog, Entry, SkinId};
pub use error::{Error, Result};
pub use model::{PointerData, PointerState, Skin};
