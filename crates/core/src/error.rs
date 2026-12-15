//! One error type for the whole library. Variants are coarse on purpose: callers
//! mostly print them, and the few that need to branch match on the variant.

use std::path::PathBuf;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },

    /// Input that breaks a hard limit (see `limits.rs`). Never retried.
    #[error("refusing input: {0}")]
    Limit(String),

    /// Bytes that are not what they claim to be.
    #[error("invalid skin data: {0}")]
    Invalid(String),

    /// Valid data we deliberately do not handle (procedural skins, JPEG, ...).
    #[error("unsupported: {0}")]
    Unsupported(String),

    #[error("{0}")]
    Other(String),
}

impl Error {
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Error::Io {
            path: path.into(),
            source,
        }
    }
}

/// Read a whole file, refusing anything larger than `max` bytes before reading it.
pub fn read_limited(path: &std::path::Path, max: u64) -> Result<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|e| Error::io(path, e))?;
    let len = file.metadata().map_err(|e| Error::io(path, e))?.len();
    if len > max {
        return Err(Error::Limit(format!(
            "{} is {len} bytes (limit {max})",
            path.display()
        )));
    }
    let mut buf = Vec::with_capacity(len as usize);
    // take() guards against a file that grows while we read it.
    file.take(max)
        .read_to_end(&mut buf)
        .map_err(|e| Error::io(path, e))?;
    Ok(buf)
}
