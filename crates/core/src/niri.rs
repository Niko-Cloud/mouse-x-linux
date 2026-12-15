//! Opt-in niri integration. Never runs unless the user asks.
//!
//! Strategy: we own one file, `mousex.kdl`, next to the real
//! `config.kdl`, holding only a `cursor {}` block. `config.kdl` gets exactly
//! two lines appended:
//!
//! ```kdl
//! // added by mousex-linux
//! include "mousex.kdl"
//! ```
//!
//! A later include overrides earlier `cursor` blocks, so the user's own nodes
//! are never edited. Every change to `config.kdl` is backed up first,
//! checked with `niri validate`, and written atomically. niri reloads it live.

use std::path::{Path, PathBuf};

use crate::apply::Exec;
use crate::error::{Error, Result};
use crate::state::write_atomic;

pub const OUR_FILE: &str = "mousex.kdl";
const MARKER: &str = "// added by mousex-linux";
const INCLUDE: &str = "include \"mousex.kdl\"";
const KEEP_BACKUPS: usize = 10;
const CONFIG_LIMIT: u64 = 4 * 1024 * 1024;

/// Location of the niri config and our backups.
#[derive(Clone, Debug)]
pub struct Niri {
    /// The real config.kdl (symlinks resolved, so dotfile managers keep working).
    pub config: PathBuf,
    pub backups: PathBuf,
}

impl Niri {
    /// `$NIRI_CONFIG`, else `$XDG_CONFIG_HOME/niri/config.kdl`, else `~/.config/niri/config.kdl`.
    pub fn locate(home: &Path, state_dir: &Path) -> Result<Self> {
        let config = match std::env::var_os("NIRI_CONFIG").map(PathBuf::from) {
            Some(p) if p.is_absolute() => p,
            _ => match std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from) {
                Some(p) if p.is_absolute() => p.join("niri/config.kdl"),
                _ => home.join(".config/niri/config.kdl"),
            },
        };
        let config = config.canonicalize().map_err(|e| Error::io(&config, e))?;
        Ok(Niri {
            config,
            backups: state_dir.join("niri-backups"),
        })
    }

    fn dir(&self) -> &Path {
        self.config.parent().unwrap_or(Path::new("/"))
    }

    pub fn our_file(&self) -> PathBuf {
        self.dir().join(OUR_FILE)
    }

    fn read_config(&self) -> Result<String> {
        let bytes = crate::error::read_limited(&self.config, CONFIG_LIMIT)?;
        String::from_utf8(bytes).map_err(|_| Error::Other("config.kdl is not UTF-8".into()))
    }

    /// True once `niri apply` has added our include line.
    pub fn enabled(&self) -> bool {
        self.read_config().is_ok_and(|t| has_include(&t))
    }

    /// The lines `niri apply` adds, for showing to the user.
    pub fn planned_change(&self) -> Result<Option<String>> {
        let text = self.read_config()?;
        Ok((!has_include(&text)).then(|| format!("{MARKER}\n{INCLUDE}")))
    }

    /// Write `mousex.kdl` and, if missing, the include line in config.kdl.
    pub fn enable(&self, exec: &dyn Exec, theme: &str, size: u32) -> Result<Vec<String>> {
        self.write_our_file(theme, size)?;
        let text = self.read_config()?;
        if has_include(&text) {
            return Ok(vec![
                "niri already includes mousex.kdl; updated the cursor".into(),
            ]);
        }
        let backup = self.backup(&text)?;
        let mut new = text;
        if !new.is_empty() && !new.ends_with('\n') {
            new.push('\n');
        }
        new.push_str(&format!("\n{MARKER}\n{INCLUDE}\n"));
        self.replace_config(exec, &new)?;
        Ok(vec![format!("backup saved to {}", backup.display())])
    }

    /// Point `mousex.kdl` at another theme. Only when enabled; niri reloads it.
    pub fn update(&self, theme: &str, size: u32) -> Result<bool> {
        if !self.enabled() {
            return Ok(false);
        }
        self.write_our_file(theme, size)?;
        Ok(true)
    }

    /// Undo `enable`: restore a named backup, or remove our two lines.
    /// Deletes `mousex.kdl` either way.
    pub fn restore(&self, exec: &dyn Exec, backup: Option<&str>) -> Result<Vec<String>> {
        let new = match backup {
            Some(name) => {
                let path = self.backup_path(name)?;
                let bytes = crate::error::read_limited(&path, CONFIG_LIMIT)?;
                String::from_utf8(bytes).map_err(|_| Error::Other("backup is not UTF-8".into()))?
            }
            None => remove_include(&self.read_config()?),
        };
        // Validate before deleting our file: the restored config must not
        // still need it (a backup taken after enabling would).
        if has_include(&new) {
            self.replace_config(exec, &new)?;
            return Ok(vec![
                "restored backup still includes mousex.kdl; kept it".into(),
            ]);
        }
        self.replace_config(exec, &new)?;
        let _ = std::fs::remove_file(self.our_file());
        Ok(vec![format!("{} restored", self.config.display())])
    }

    /// Backups, newest first.
    pub fn list_backups(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.backups)
            .map(|d| {
                d.flatten()
                    .filter_map(|e| e.file_name().into_string().ok())
                    .filter(|n| is_backup_name(n))
                    .collect()
            })
            .unwrap_or_default();
        names.sort_unstable_by(|a, b| b.cmp(a));
        names
    }

    fn backup_path(&self, name: &str) -> Result<PathBuf> {
        if !is_backup_name(name) {
            return Err(Error::Other(format!(
                "{name:?} is not a backup name (see `niri backups`)"
            )));
        }
        Ok(self.backups.join(name))
    }

    fn backup(&self, text: &str) -> Result<PathBuf> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let path = self.backups.join(format!("config.kdl.{stamp:015}"));
        write_atomic(&path, text.as_bytes())?;
        for old in self.list_backups().into_iter().skip(KEEP_BACKUPS) {
            let _ = std::fs::remove_file(self.backups.join(old));
        }
        Ok(path)
    }

    fn write_our_file(&self, theme: &str, size: u32) -> Result<()> {
        if !crate::theme::is_our_slug(theme) {
            return Err(Error::Other(format!("refusing theme name {theme:?}")));
        }
        write_atomic(&self.our_file(), snippet(theme, size).as_bytes())
    }

    /// Validate `text` with `niri validate` from a temp file next to the
    /// config (so relative includes resolve), then rename it into place.
    fn replace_config(&self, exec: &dyn Exec, text: &str) -> Result<()> {
        use std::io::Write;
        let mut tmp = tempfile::Builder::new()
            .prefix(".config.kdl.mousex-")
            .tempfile_in(self.dir())
            .map_err(|e| Error::io(self.dir(), e))?;
        tmp.write_all(text.as_bytes())
            .and_then(|()| tmp.as_file().sync_all())
            .map_err(|e| Error::io(tmp.path(), e))?;
        if let Ok(meta) = std::fs::metadata(&self.config) {
            let _ = std::fs::set_permissions(tmp.path(), meta.permissions());
        }
        let tmp_str = tmp
            .path()
            .to_str()
            .ok_or_else(|| Error::Other("config path is not UTF-8".into()))?;
        exec.run("niri", &["validate", "-c", tmp_str])
            .map_err(|e| {
                Error::Other(format!(
                    "niri rejected the new config, nothing changed: {e}"
                ))
            })?;
        tmp.persist(&self.config)
            .map_err(|e| Error::io(&self.config, e.error))?;
        Ok(())
    }
}

/// The `cursor {}` block we write.
pub fn snippet(theme: &str, size: u32) -> String {
    format!(
        "// Written by mousex-linux. Remove with `mousex-linux niri restore`.\ncursor {{\n    xcursor-theme \"{theme}\"\n    xcursor-size {size}\n}}\n"
    )
}

fn has_include(text: &str) -> bool {
    text.lines().any(|l| l.trim() == INCLUDE)
}

/// Remove our marker and include lines (and the blank line we added before them).
fn remove_include(text: &str) -> String {
    let mut lines: Vec<&str> = text
        .lines()
        .filter(|l| l.trim() != INCLUDE && l.trim() != MARKER)
        .collect();
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    let mut out = lines.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

fn is_backup_name(name: &str) -> bool {
    name.strip_prefix("config.kdl.")
        .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct FakeNiri {
        valid: bool,
        calls: RefCell<u32>,
    }

    impl Exec for FakeNiri {
        fn run(&self, prog: &str, args: &[&str]) -> Result<String> {
            assert_eq!((prog, args[0], args[1]), ("niri", "validate", "-c"));
            *self.calls.borrow_mut() += 1;
            if self.valid {
                Ok(String::new())
            } else {
                Err(Error::Other("bad".into()))
            }
        }
    }

    const ORIGINAL: &str = "include \"cfg/misc.kdl\"\ninput {\n    keyboard { }\n}";

    fn setup() -> (tempfile::TempDir, Niri) {
        let dir = tempfile::tempdir().expect("tmp");
        let cfg = dir.path().join("niri");
        std::fs::create_dir_all(&cfg).expect("mkdir");
        std::fs::write(cfg.join("config.kdl"), ORIGINAL).expect("write");
        let niri = Niri {
            config: cfg.join("config.kdl"),
            backups: dir.path().join("state/niri-backups"),
        };
        (dir, niri)
    }

    fn ok() -> FakeNiri {
        FakeNiri {
            valid: true,
            calls: RefCell::new(0),
        }
    }

    #[test]
    fn enable_is_idempotent_and_restore_removes_our_lines() {
        let (_d, niri) = setup();
        assert!(!niri.enabled());
        assert!(niri.planned_change().expect("plan").is_some());

        niri.enable(&ok(), "mousex-a-1", 32).expect("enable");
        niri.enable(&ok(), "mousex-b-2", 48).expect("enable again");
        let text = std::fs::read_to_string(&niri.config).expect("read");
        assert_eq!(text.matches(INCLUDE).count(), 1, "include added once");
        assert!(text.starts_with(ORIGINAL), "user's lines untouched");
        let ours = std::fs::read_to_string(niri.our_file()).expect("ours");
        assert!(ours.contains("xcursor-theme \"mousex-b-2\"") && ours.contains("xcursor-size 48"));
        assert_eq!(
            niri.list_backups().len(),
            1,
            "second enable needed no backup"
        );

        assert!(niri.update("mousex-a-1", 24).expect("update"));
        niri.restore(&ok(), None).expect("restore");
        let back = std::fs::read_to_string(&niri.config).expect("read");
        assert_eq!(back, format!("{ORIGINAL}\n"));
        assert!(!niri.our_file().exists());
        assert!(
            !niri.update("mousex-a-1", 24).expect("update"),
            "no-op when disabled"
        );
    }

    #[test]
    fn restore_named_backup() {
        let (_d, niri) = setup();
        niri.enable(&ok(), "mousex-a-1", 24).expect("enable");
        let name = niri.list_backups().remove(0);
        niri.restore(&ok(), Some(&name)).expect("restore");
        assert_eq!(
            std::fs::read_to_string(&niri.config).expect("read"),
            ORIGINAL
        );
        assert!(niri.restore(&ok(), Some("../../etc/passwd")).is_err());
    }

    #[test]
    fn invalid_config_is_never_written() {
        let (_d, niri) = setup();
        let bad = FakeNiri {
            valid: false,
            calls: RefCell::new(0),
        };
        assert!(niri.enable(&bad, "mousex-a-1", 24).is_err());
        assert_eq!(*bad.calls.borrow(), 1);
        assert_eq!(
            std::fs::read_to_string(&niri.config).expect("read"),
            ORIGINAL
        );
        let leftovers = std::fs::read_dir(niri.config.parent().expect("dir"))
            .expect("ls")
            .filter(|e| {
                e.as_ref()
                    .is_ok_and(|e| e.file_name().to_string_lossy().starts_with(".config.kdl"))
            })
            .count();
        assert_eq!(leftovers, 0, "temp file cleaned up");
    }

    #[test]
    fn keeps_ten_backups() {
        let (_d, niri) = setup();
        for i in 0..13 {
            std::fs::create_dir_all(&niri.backups).expect("mkdir");
            std::fs::write(niri.backups.join(format!("config.kdl.{i:015}")), "x").expect("w");
        }
        niri.backup("y").expect("backup");
        assert_eq!(niri.list_backups().len(), KEEP_BACKUPS);
    }

    #[test]
    fn remove_include_only_removes_our_lines() {
        let text = "a\n// keep me\ninclude \"other.kdl\"\n\n// added by mousex-linux\ninclude \"mousex.kdl\"\n";
        assert_eq!(
            remove_include(text),
            "a\n// keep me\ninclude \"other.kdl\"\n"
        );
    }
}
