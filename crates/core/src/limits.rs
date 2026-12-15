//! Hard limits for untrusted skin data.
//!
//! They are generous for real cursors (the Mouse X editor caps uploads at
//! 256 x 256) and small enough that a hostile file cannot exhaust memory.

/// Largest `.curskin` file we read.
pub const MAX_SKIN_BYTES: u64 = 64 * 1024 * 1024;
/// Largest width or height of any decoded image or SVG canvas.
pub const MAX_IMAGE_SIDE: u32 = 1024;
/// Most animation frames kept per pointer (before `--max-frames`).
pub const MAX_FRAMES: usize = 256;
/// Most decoded pixels per pointer, all frames together (128 MiB of RGBA).
pub const MAX_PIXELS_PER_POINTER: u64 = 32 * 1024 * 1024;
/// Most layers in one composite pointer.
pub const MAX_LAYERS: usize = 32;
/// How deep composite/reactive pointers may nest inside each other.
pub const MAX_DEPTH: u32 = 4;
/// Largest SVG document we parse.
pub const MAX_SVG_BYTES: usize = 4 * 1024 * 1024;
