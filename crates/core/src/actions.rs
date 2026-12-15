//! High-level operations shared by the CLI and the (future) GUI.

use std::path::PathBuf;

use crate::catalog::Entry;
use crate::convert::{self, Options};
use crate::error::Result;
use crate::model::Skin;
use crate::state::{Installed, State};
use crate::theme;

/// Where an operation reads and writes. Tests point these at temp folders.
#[derive(Clone, Debug)]
pub struct Dirs {
    pub icons: PathBuf,
    pub state: PathBuf,
}

impl Dirs {
    pub fn from_env() -> Result<Self> {
        Ok(Dirs {
            icons: crate::paths::icons_dir()?,
            state: crate::paths::state_dir()?,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct BuildRequest {
    pub variant: Option<String>,
    pub options: Options,
}

#[derive(Debug)]
pub struct BuildReport {
    pub installed: Installed,
    pub path: PathBuf,
    pub notes: Vec<String>,
}

/// Convert a skin and install it as a theme, then record it in state.json.
pub fn build(dirs: &Dirs, entry: &Entry, req: &BuildRequest) -> Result<BuildReport> {
    let bytes = entry.read_bytes()?;
    let source_hash = blake3::hash(&bytes).to_hex().to_string();
    let skin = Skin::parse(&bytes)?;
    let variant = skin.variant(req.variant.as_deref())?;
    let out = convert::convert(&skin, variant, &req.options)?;

    let title = entry.display_name();
    let skin_id = entry.id.to_string();
    let slug = theme::slug(&title, &skin_id);
    let path = theme::install(
        &dirs.icons,
        &slug,
        &title,
        &source_label(entry),
        &out.cursors,
    )?;

    let installed = Installed {
        slug,
        skin: skin_id,
        title,
        variant: req.variant.clone(),
        sizes: req.options.sizes.clone(),
        respect_skin_scale: req.options.respect_skin_scale,
        max_frames: req.options.max_frames,
        source_hash,
    };
    let mut state = State::load(&dirs.state)?;
    state.record(installed.clone());
    state.save(&dirs.state)?;
    Ok(BuildReport {
        installed,
        path,
        notes: out.notes,
    })
}

fn source_label(entry: &Entry) -> String {
    format!("Mouse X skin {}", entry.id)
}
