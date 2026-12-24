//! `state.json`: what we installed (for `sync`/`remove`) and, later, what we
//! changed when applying (for `reset`). Written atomically.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct State {
    #[serde(default)]
    pub installed: Vec<Installed>,
    /// The theme `apply` made active, if any.
    #[serde(default)]
    pub applied: Option<crate::apply::Applied>,
    /// Settings from before the first `apply`, for `reset`.
    #[serde(default)]
    pub previous: Option<crate::apply::Previous>,
}

/// One theme we built.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Installed {
    /// Theme folder name (`mousex-...`).
    pub slug: String,
    /// Skin id as shown by `list` (`3744248196`, `builtin:Duck`).
    pub skin: String,
    pub title: String,
    pub variant: Option<String>,
    pub sizes: Vec<u32>,
    pub respect_skin_scale: bool,
    pub max_frames: usize,
    /// Animation speed; themes built before this option existed played at 1.0.
    #[serde(default = "normal_speed")]
    pub speed: f32,
    /// blake3 of the source skin bytes, to detect Workshop updates.
    pub source_hash: String,
}

fn normal_speed() -> f32 {
    1.0
}

impl State {
    pub fn path(state_dir: &Path) -> PathBuf {
        state_dir.join("state.json")
    }

    /// Missing file = empty state. A corrupt file is an error rather than
    /// silently forgetting what we installed.
    pub fn load(state_dir: &Path) -> Result<Self> {
        let path = Self::path(state_dir);
        match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| Error::Other(format!("{}: {e}", path.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
            Err(e) => Err(Error::io(path, e)),
        }
    }

    pub fn save(&self, state_dir: &Path) -> Result<()> {
        let json = serde_json::to_vec_pretty(self).map_err(|e| Error::Other(e.to_string()))?;
        write_atomic(&Self::path(state_dir), &json)
    }

    /// Insert or replace the record for `slug`.
    pub fn record(&mut self, item: Installed) {
        self.installed.retain(|i| i.slug != item.slug);
        self.installed.push(item);
        self.installed.sort_by(|a, b| a.slug.cmp(&b.slug));
    }
}

/// Write via a temp file in the same folder + rename, so readers see either
/// the old or the new content, never half a file.
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    let dir = path
        .parent()
        .ok_or_else(|| Error::Other(format!("{} has no parent", path.display())))?;
    std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, e))?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| Error::io(dir, e))?;
    tmp.write_all(data).map_err(|e| Error::io(path, e))?;
    tmp.as_file().sync_all().map_err(|e| Error::io(path, e))?;
    tmp.persist(path).map_err(|e| Error::io(path, e.error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(slug: &str) -> Installed {
        Installed {
            slug: slug.into(),
            skin: "1".into(),
            title: "t".into(),
            variant: None,
            sizes: vec![24],
            respect_skin_scale: false,
            max_frames: 256,
            speed: 1.0,
            source_hash: "h".into(),
        }
    }

    #[test]
    fn save_load_record() {
        let dir = tempfile::tempdir().expect("tmp");
        assert!(State::load(dir.path()).expect("empty").installed.is_empty());
        let mut s = State::default();
        s.record(item("mousex-b"));
        s.record(item("mousex-a"));
        s.record(item("mousex-b"));
        s.save(dir.path()).expect("save");
        let back = State::load(dir.path()).expect("load");
        assert_eq!(
            back.installed
                .iter()
                .map(|i| i.slug.as_str())
                .collect::<Vec<_>>(),
            vec!["mousex-a", "mousex-b"]
        );
        // A state.json from before the speed option still loads.
        std::fs::write(
            State::path(dir.path()),
            br#"{"installed":[{"slug":"mousex-a","skin":"1","title":"t","variant":null,"sizes":[24],"respect_skin_scale":false,"max_frames":256,"source_hash":"h"}]}"#,
        )
        .expect("old state");
        assert_eq!(
            State::load(dir.path()).expect("old").installed[0].speed,
            1.0
        );

        std::fs::write(State::path(dir.path()), b"{oops").expect("corrupt");
        assert!(State::load(dir.path()).is_err());
    }
}
