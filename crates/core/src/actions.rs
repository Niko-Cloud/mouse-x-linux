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
    let mut state = State::load(&dirs.state)?;
    // One theme per skin: keep the folder name it already has, so a title
    // that appears later (or changes) does not leave a second copy behind.
    let slug = state
        .installed
        .iter()
        .find(|i| i.skin == skin_id)
        .map(|i| i.slug.clone())
        .unwrap_or_else(|| theme::slug(&title, &skin_id));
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
        speed: req.options.speed,
        source_hash,
    };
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

/// Result of `sync` for one installed theme.
#[derive(Debug)]
pub enum SyncResult {
    UpToDate,
    Rebuilt(Vec<String>),
    SourceMissing,
    Failed(String),
}

/// Rebuild installed themes whose source skin changed (or whose folder is
/// gone), with the options they were built with.
pub fn sync(dirs: &Dirs, catalog: &crate::Catalog) -> Result<Vec<(Installed, SyncResult)>> {
    let state = State::load(&dirs.state)?;
    let mut out = Vec::new();
    for item in state.installed {
        let Some(entry) = catalog
            .entries
            .iter()
            .find(|e| e.id.to_string() == item.skin)
        else {
            out.push((item, SyncResult::SourceMissing));
            continue;
        };
        let result = match entry.read_bytes() {
            Err(e) => SyncResult::Failed(e.to_string()),
            Ok(bytes) => {
                let unchanged = blake3::hash(&bytes).to_hex().as_str() == item.source_hash;
                if unchanged && dirs.icons.join(&item.slug).is_dir() {
                    SyncResult::UpToDate
                } else {
                    let req = BuildRequest {
                        variant: item.variant.clone(),
                        options: Options {
                            sizes: item.sizes.clone(),
                            max_frames: item.max_frames,
                            respect_skin_scale: item.respect_skin_scale,
                            speed: item.speed,
                        },
                    };
                    match build(dirs, entry, &req) {
                        Ok(r) => SyncResult::Rebuilt(r.notes),
                        Err(e) => SyncResult::Failed(e.to_string()),
                    }
                }
            }
        };
        out.push((item, result));
    }
    Ok(out)
}

/// Delete installed themes (by skin id or slug, or all). The active theme
/// is refused: run `reset` first so nothing points at a missing folder.
pub fn remove(dirs: &Dirs, which: Option<&str>) -> Result<Vec<String>> {
    let mut state = State::load(&dirs.state)?;
    let active = state.applied.as_ref().map(|a| a.slug.clone());
    let targets: Vec<Installed> = state
        .installed
        .iter()
        .filter(|i| which.is_none_or(|w| i.skin.eq_ignore_ascii_case(w) || i.slug == w))
        .cloned()
        .collect();
    if targets.is_empty() {
        return Err(crate::Error::Other(match which {
            Some(w) => format!("{w:?} is not installed"),
            None => "nothing installed".into(),
        }));
    }
    let mut removed = Vec::new();
    for t in targets {
        if active.as_deref() == Some(t.slug.as_str()) {
            return Err(crate::Error::Other(format!(
                "{} is the active cursor; run `mousex-linux reset` first",
                t.slug
            )));
        }
        theme::uninstall(&dirs.icons, &t.slug)?;
        state.installed.retain(|i| i.slug != t.slug);
        state.save(&dirs.state)?;
        removed.push(t.slug);
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{Catalog, Entry, SkinId, Source};
    use crate::steam::Install;
    use prost::Message;
    use std::sync::Arc;

    fn png() -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(8, 8, image::Rgba([1, 2, 3, 255]));
        let mut out = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .expect("png");
        out
    }

    fn entry(bytes: Vec<u8>, title: &str) -> Entry {
        Entry {
            id: SkinId::Workshop(5),
            source: Source::Memory(Arc::new(bytes)),
            name: String::new(),
            title: Some(title.into()),
        }
    }

    fn skin_bytes(width_tag: u8) -> Vec<u8> {
        let mut raw = crate::model::tests::skin_with(vec![(
            "ARROW",
            crate::model::tests::img_pointer(png()),
        )]);
        raw.description = format!("v{width_tag}");
        raw.encode_to_vec()
    }

    #[test]
    fn build_sync_remove() {
        let tmp = tempfile::tempdir().expect("tmp");
        let dirs = Dirs {
            icons: tmp.path().join("icons"),
            state: tmp.path().join("state"),
        };
        let req = BuildRequest {
            options: Options {
                sizes: vec![24],
                ..Options::default()
            },
            ..BuildRequest::default()
        };
        let first = build(&dirs, &entry(skin_bytes(1), "Old Title"), &req).expect("build");
        assert_eq!(first.installed.slug, "mousex-old-title-5");

        // A new title later must not create a second theme.
        let again = build(&dirs, &entry(skin_bytes(1), "New Title"), &req).expect("rebuild");
        assert_eq!(again.installed.slug, "mousex-old-title-5");

        let mut catalog = Catalog {
            install: Install {
                library: PathBuf::new(),
                core_exe: PathBuf::new(),
                workshop_dir: PathBuf::new(),
            },
            entries: vec![entry(skin_bytes(1), "New Title")],
        };
        let r = sync(&dirs, &catalog).expect("sync");
        assert!(matches!(r[0].1, SyncResult::UpToDate));

        catalog.entries[0] = entry(skin_bytes(2), "New Title"); // author updated the skin
        let r = sync(&dirs, &catalog).expect("sync");
        assert!(matches!(r[0].1, SyncResult::Rebuilt(_)));
        let r = sync(&dirs, &catalog).expect("sync");
        assert!(matches!(r[0].1, SyncResult::UpToDate), "hash recorded");

        catalog.entries.clear();
        assert!(matches!(
            sync(&dirs, &catalog).expect("sync")[0].1,
            SyncResult::SourceMissing
        ));

        // The active theme cannot be removed.
        let mut state = State::load(&dirs.state).expect("state");
        state.applied = Some(crate::apply::Applied {
            slug: "mousex-old-title-5".into(),
            size: 24,
        });
        state.save(&dirs.state).expect("save");
        assert!(remove(&dirs, Some("5")).is_err());
        state.applied = None;
        state.save(&dirs.state).expect("save");
        assert_eq!(
            remove(&dirs, Some("5")).expect("remove"),
            vec!["mousex-old-title-5"]
        );
        assert!(!dirs.icons.join("mousex-old-title-5").exists());
        assert!(remove(&dirs, None).is_err(), "nothing left");
    }
}
