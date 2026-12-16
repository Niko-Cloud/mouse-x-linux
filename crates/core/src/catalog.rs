//! The list of skins the user owns, and turning a user's `<skin>` argument
//! into one of them.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::error::{Error, Result};
use crate::model::Skin;
use crate::steam::{self, Install};

/// Stable identity of a skin, used in the state file and on the command line.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SkinId {
    Workshop(u64),
    /// File name in the exe's /skins/ folder, e.g. "Duck".
    Builtin(String),
}

impl fmt::Display for SkinId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SkinId::Workshop(id) => write!(f, "{id}"),
            SkinId::Builtin(name) => write!(f, "builtin:{name}"),
        }
    }
}

/// Where an entry's bytes come from.
#[derive(Clone, Debug)]
pub enum Source {
    File(PathBuf),
    /// Built-in skins only ever live in memory.
    Memory(Arc<Vec<u8>>),
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub id: SkinId,
    pub source: Source,
    /// Name stored inside the skin file (may be empty).
    pub name: String,
    /// Workshop title from Steam, when known.
    pub title: Option<String>,
}

impl Entry {
    /// Best human name we have.
    pub fn display_name(&self) -> String {
        if let Some(t) = &self.title {
            return t.clone();
        }
        if self.name.trim().is_empty() {
            self.id.to_string()
        } else {
            self.name.clone()
        }
    }

    pub fn load(&self) -> Result<Skin> {
        Skin::parse(&self.read_bytes()?)
    }

    /// Raw skin bytes (size-limited), for hashing and parsing.
    pub fn read_bytes(&self) -> Result<Vec<u8>> {
        match &self.source {
            Source::File(path) => crate::error::read_limited(path, crate::limits::MAX_SKIN_BYTES),
            Source::Memory(bytes) => Ok(bytes.as_ref().clone()),
        }
    }
}

pub struct Catalog {
    pub install: Install,
    pub entries: Vec<Entry>,
}

impl Catalog {
    /// Find Mouse X and list its Workshop skins. Skins that fail to parse are
    /// still listed (with an empty name) so the user can see and `info` them.
    pub fn discover(home: &Path) -> Result<Self> {
        let install = steam::find_install(home)?;
        let entries = steam::workshop_items(&install)
            .into_iter()
            .map(|item| {
                let name = match Skin::load(&item.path) {
                    Ok(skin) => skin.name,
                    Err(e) => {
                        tracing::warn!("workshop item {}: {e}", item.id);
                        String::new()
                    }
                };
                Entry {
                    id: SkinId::Workshop(item.id),
                    source: Source::File(item.path),
                    name,
                    title: None,
                }
            })
            .collect::<Vec<_>>();
        let mut catalog = Catalog { install, entries };
        catalog.add_builtins()?;
        Ok(catalog)
    }

    /// Built-in skins from the user's own exe. They are also the proof that
    /// the exe really is Mouse X: without them nothing is listed, Workshop
    /// skins included, so Workshop files alone cannot be used.
    fn add_builtins(&mut self) -> Result<()> {
        let exe =
            crate::error::read_limited(&self.install.core_exe, crate::builtin::MAX_EXE_BYTES)?;
        let files = crate::builtin::extract(&exe).map_err(|e| {
            tracing::warn!("{e}");
            Error::Other(format!(
                "{} does not look like Mouse X. Install or verify Mouse X through Steam \
                 (Properties > Installed Files > Verify); this tool only works with your own \
                 copy.",
                self.install.core_exe.display()
            ))
        })?;
        for f in files {
            let name = Skin::parse(&f.bytes).map(|s| s.name).unwrap_or_default();
            self.entries.push(Entry {
                id: SkinId::Builtin(f.name),
                source: Source::Memory(Arc::new(f.bytes)),
                name,
                title: None,
            });
        }
        Ok(())
    }

    /// Workshop ids in the catalog.
    pub fn workshop_ids(&self) -> Vec<u64> {
        self.entries
            .iter()
            .filter_map(|e| match e.id {
                SkinId::Workshop(id) => Some(id),
                SkinId::Builtin(_) => None,
            })
            .collect()
    }

    /// Fill in Workshop titles. With `online`, refresh the cache from the
    /// Steam Web API when it is stale; a network failure only logs a warning.
    pub fn load_titles(&mut self, cache_dir: &Path, online: bool) {
        let mut cache = crate::meta::Cache::load(cache_dir);
        let ids = self.workshop_ids();
        if online && cache.needs_refresh(&ids) {
            match cache.refresh(&ids) {
                Ok(()) => {
                    if let Err(e) = cache.save(cache_dir) {
                        tracing::warn!("cannot save title cache: {e}");
                    }
                }
                Err(e) => tracing::warn!("{e}; using cached titles"),
            }
        }
        for e in &mut self.entries {
            if let SkinId::Workshop(id) = e.id {
                e.title = cache.title(id).map(str::to_string);
            }
        }
    }

    /// Resolve a `<skin>` argument: Workshop id, then exact name
    /// (case-insensitive), then a unique substring of a name.
    pub fn find(&self, query: &str) -> Result<&Entry> {
        let q = query.trim();
        if let Some(name) = q.strip_prefix("builtin:") {
            return self
                .entries
                .iter()
                .find(|e| matches!(&e.id, SkinId::Builtin(n) if n.eq_ignore_ascii_case(name)))
                .ok_or_else(|| Error::Other(format!("no built-in skin {name:?}")));
        }
        if let Ok(id) = q.parse::<u64>() {
            return self
                .entries
                .iter()
                .find(|e| e.id == SkinId::Workshop(id))
                .ok_or_else(|| {
                    Error::Other(format!(
                        "Workshop item {id} is not downloaded. Subscribe to it in Steam first."
                    ))
                });
        }
        let lower = q.to_lowercase();
        if let Some(e) = self
            .entries
            .iter()
            .find(|e| e.display_name().to_lowercase() == lower)
        {
            return Ok(e);
        }
        let matches: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|e| e.display_name().to_lowercase().contains(&lower))
            .collect();
        match matches.as_slice() {
            [one] => Ok(one),
            [] => Err(Error::Other(format!(
                "no skin matches {q:?}; run `mousex-linux list`"
            ))),
            many => Err(Error::Other(format!(
                "{q:?} matches {} skins: {}. Use the id instead.",
                many.len(),
                many.iter()
                    .map(|e| format!("{} ({})", e.display_name(), e.id))
                    .collect::<Vec<_>>()
                    .join(", ")
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog(names: &[(u64, &str)]) -> Catalog {
        Catalog {
            install: Install {
                library: PathBuf::new(),
                core_exe: PathBuf::new(),
                workshop_dir: PathBuf::new(),
            },
            entries: names
                .iter()
                .map(|(id, n)| Entry {
                    id: SkinId::Workshop(*id),
                    source: Source::File(PathBuf::new()),
                    name: (*n).into(),
                    title: None,
                })
                .collect(),
        }
    }

    #[test]
    fn find_by_id_name_and_substring() {
        let c = catalog(&[(1, "Hatsune Miku good"), (2, "Miku Cursor"), (3, "")]);
        assert_eq!(c.find("2").expect("id").id, SkinId::Workshop(2));
        assert_eq!(
            c.find("miku cursor").expect("exact").id,
            SkinId::Workshop(2)
        );
        assert_eq!(c.find("good").expect("substring").id, SkinId::Workshop(1));
        assert!(c.find("miku").is_err(), "ambiguous");
        assert!(c.find("nothing").is_err());
        assert!(c.find("99").is_err());
        assert_eq!(c.find("3").expect("unnamed by id").display_name(), "3");

        let mut c = c;
        c.entries.push(Entry {
            id: SkinId::Builtin("Duck".into()),
            source: Source::Memory(Arc::new(Vec::new())),
            name: "Ducky".into(),
            title: None,
        });
        assert_eq!(c.find("builtin:duck").expect("builtin").name, "Ducky");
        assert_eq!(
            c.find("ducky").expect("by name").id.to_string(),
            "builtin:Duck"
        );
        assert!(c.find("builtin:nope").is_err());
    }
}
