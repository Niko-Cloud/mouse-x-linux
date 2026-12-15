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

/// `$XDG_<VAR>` if set and absolute, else `$HOME/<fallback>`.
fn xdg(var: &str, fallback: &str) -> Result<PathBuf> {
    match std::env::var_os(var).map(PathBuf::from) {
        Some(p) if p.is_absolute() => Ok(p),
        _ => Ok(home_dir()?.join(fallback)),
    }
}

/// `~/.local/share/icons`: where user cursor themes live.
pub fn icons_dir() -> Result<PathBuf> {
    Ok(xdg("XDG_DATA_HOME", ".local/share")?.join("icons"))
}

/// `~/.local/state/mousex-linux`: state.json and backups.
pub fn state_dir() -> Result<PathBuf> {
    Ok(xdg("XDG_STATE_HOME", ".local/state")?.join("mousex-linux"))
}

/// `~/.cache/mousex-linux`: Workshop title cache.
pub fn cache_dir() -> Result<PathBuf> {
    Ok(xdg("XDG_CACHE_HOME", ".cache")?.join("mousex-linux"))
}
