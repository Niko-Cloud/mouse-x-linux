//! mousex-core: everything except the command line.
//!
//! Workshop skins are files written by strangers, so every parser in this crate
//! treats its input as hostile: bounded sizes, no panics on bad data, and no
//! `unsafe` outside the libavif wrapper.
#![deny(unsafe_code)]
