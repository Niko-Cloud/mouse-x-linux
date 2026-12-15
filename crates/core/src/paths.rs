//! Where things live. Everything is derived from `$HOME` and the XDG variables,
//! and every path must be absolute (a relative XDG value is ignored, as the
//! XDG spec requires).

use std::path::PathBuf;

use crate::error::{Error, Result};

pub fn home_dir() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| Error::Other("$HOME is not set to an absolute path".into()))
}
