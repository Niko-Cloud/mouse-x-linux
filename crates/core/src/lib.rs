//! mousex-core: everything except the command line.
//!
//! Workshop skins are files written by strangers, so every parser in this crate
//! treats its input as hostile: bounded sizes, no panics on bad data, and no
//! `unsafe` outside the libavif wrapper.
#![deny(unsafe_code)]

pub mod error;
pub mod limits;
pub mod model;
mod proto;

pub use error::{Error, Result};
pub use model::{PointerData, PointerState, Skin};
