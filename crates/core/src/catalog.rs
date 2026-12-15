//! The list of skins the user owns, and turning a user's `<skin>` argument
//! into one of them.

use std::fmt;
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::model::Skin;
use crate::steam::{self, Install};

/// Stable identity of a skin, used in the state file and on the command line.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SkinId {
    Workshop(u64),
}

impl fmt::Display for SkinId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SkinId::Workshop(id) => write!(f, "{id}"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub id: SkinId,
    pub path: PathBuf,
    /// Name stored inside the skin file (may be empty).
    pub name: String,
}

impl Entry {
    /// Best human name we have.
    pub fn display_name(&self) -> String {
        if self.name.trim().is_empty() {
            self.id.to_string()
        } else {
            self.name.clone()
        }
    }

    pub fn load(&self) -> Result<Skin> {
        Skin::load(&self.path)
    }

    /// Raw skin bytes (size-limited), for hashing and parsing.
    pub fn read_bytes(&self) -> Result<Vec<u8>> {
        crate::error::read_limited(&self.path, crate::limits::MAX_SKIN_BYTES)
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
                    path: item.path,
                    name,
                }
            })
            .collect();
        Ok(Catalog { install, entries })
    }

    /// Resolve a `<skin>` argument: Workshop id, then exact name
    /// (case-insensitive), then a unique substring of a name.
    pub fn find(&self, query: &str) -> Result<&Entry> {
        let q = query.trim();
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
                    path: PathBuf::new(),
                    name: (*n).into(),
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
    }
}
