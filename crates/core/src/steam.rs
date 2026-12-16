//! Finding Steam, the Mouse X install (ownership gate) and Workshop items.
//!
//! We only read what Steam already downloaded. Nothing here touches the network.

use std::path::{Path, PathBuf};

use keyvalues_parser::Value;

use crate::error::{Error, Result};

/// Mouse X's Steam app id.
pub const APP_ID: u32 = 4255580;

/// A verified Mouse X install.
#[derive(Clone, Debug)]
pub struct Install {
    /// The Steam library folder that holds the app.
    pub library: PathBuf,
    /// `pristine/cursorqt_core.exe`: proof of install, and where built-in skins live.
    pub core_exe: PathBuf,
    /// `steamapps/workshop/content/4255580` (may not exist yet).
    pub workshop_dir: PathBuf,
}

/// A downloaded Workshop skin.
#[derive(Clone, Debug)]
pub struct WorkshopItem {
    pub id: u64,
    pub path: PathBuf,
}

/// Steam roots that exist, canonicalized and deduplicated
/// (`~/.steam/steam` is usually a symlink to `~/.local/share/Steam`).
pub fn steam_roots(home: &Path) -> Vec<PathBuf> {
    let candidates = [
        ".local/share/Steam",
        ".steam/steam",
        ".var/app/com.valvesoftware.Steam/.local/share/Steam",
    ];
    let mut roots: Vec<PathBuf> = Vec::new();
    for c in candidates {
        if let Ok(p) = home.join(c).canonicalize()
            && p.join("steamapps").is_dir()
            && !roots.contains(&p)
        {
            roots.push(p);
        }
    }
    roots
}

/// Library folders listed in `steamapps/libraryfolders.vdf`, plus the root itself.
pub fn library_folders(root: &Path) -> Vec<PathBuf> {
    let mut libs = vec![root.to_path_buf()];
    let file = root.join("steamapps/libraryfolders.vdf");
    let Ok(text) = std::fs::read_to_string(&file) else {
        return libs;
    };
    match keyvalues_parser::parse(&text) {
        Ok(vdf) => {
            if let Some(obj) = vdf.value.get_obj() {
                for entries in obj.0.values() {
                    for entry in entries {
                        if let Some(path) = str_field(entry, "path") {
                            let p = PathBuf::from(path);
                            if !libs.contains(&p) {
                                libs.push(p);
                            }
                        }
                    }
                }
            }
        }
        Err(e) => tracing::warn!("cannot parse {}: {e}", file.display()),
    }
    libs
}

fn str_field<'a>(v: &'a Value<'_>, key: &str) -> Option<&'a str> {
    v.get_obj()?.0.get(key)?.first()?.get_str()
}

/// Ownership gate: Steam's manifest must say Mouse X is fully
/// installed, and its core exe must be in the same library. Catalog::discover
/// adds the last check: the exe must hold Mouse X's own built-in skins.
/// Workshop files alone, without the app, are never read.
pub fn find_install(home: &Path) -> Result<Install> {
    let roots = steam_roots(home);
    if roots.is_empty() {
        return Err(Error::Other(
            "Steam not found (looked in ~/.local/share/Steam, ~/.steam/steam and the Flatpak path)"
                .into(),
        ));
    }
    for root in &roots {
        for lib in library_folders(root) {
            if let Some(install) = check_library(&lib) {
                return Ok(install);
            }
        }
    }
    Err(Error::Other(format!(
        "Mouse X (app {APP_ID}) is not installed in any Steam library. \
         Install it through Steam first; this tool only works with your own copy."
    )))
}

fn check_library(lib: &Path) -> Option<Install> {
    let steamapps = lib.join("steamapps");
    let manifest = steamapps.join(format!("appmanifest_{APP_ID}.acf"));
    let text = std::fs::read_to_string(&manifest).ok()?;
    let vdf = keyvalues_parser::parse(&text).ok()?;
    // Steam writes the app id and StateFlags itself; bit 4 is "fully
    // installed" (also set while an update downloads).
    let appid = str_field(&vdf.value, "appid").and_then(|v| v.parse::<u32>().ok());
    let flags = str_field(&vdf.value, "StateFlags").and_then(|v| v.parse::<u32>().ok());
    if appid != Some(APP_ID) || flags.is_none_or(|f| f & 4 == 0) {
        tracing::warn!("{} does not show an installed Mouse X", manifest.display());
        return None;
    }
    let installdir = str_field(&vdf.value, "installdir").unwrap_or("MouseX");
    // installdir is a folder name; refuse anything that could escape steamapps/common.
    if installdir.is_empty() || installdir.contains(['/', '\\']) || installdir.starts_with('.') {
        return None;
    }
    let core_exe = steamapps
        .join("common")
        .join(installdir)
        .join("pristine/cursorqt_core.exe");
    if !is_windows_exe(&core_exe) {
        tracing::warn!(
            "{} exists but {} does not",
            manifest.display(),
            core_exe.display()
        );
        return None;
    }
    Some(Install {
        library: lib.to_path_buf(),
        core_exe,
        workshop_dir: steamapps.join(format!("workshop/content/{APP_ID}")),
    })
}

/// A regular file that starts like a Windows program ("MZ").
fn is_windows_exe(path: &Path) -> bool {
    use std::io::Read;
    let mut magic = [0u8; 2];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut magic))
        .is_ok()
        && path.is_file()
        && &magic == b"MZ"
}

/// Workshop items with a `skin.curskin`, sorted by id. Non-numeric folders are ignored.
pub fn workshop_items(install: &Install) -> Vec<WorkshopItem> {
    let Ok(dir) = std::fs::read_dir(&install.workshop_dir) else {
        return Vec::new();
    };
    let mut items: Vec<WorkshopItem> = dir
        .flatten()
        .filter_map(|e| {
            let id = e.file_name().to_str()?.parse::<u64>().ok()?;
            let path = e.path().join("skin.curskin");
            path.is_file().then_some(WorkshopItem { id, path })
        })
        .collect();
    items.sort_by_key(|i| i.id);
    items
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fs;

    const MANIFEST: &str = "\"AppState\"\n{\n \"appid\" \"4255580\"\n \"StateFlags\" \"4\"\n \"installdir\" \"MouseX\"\n}\n";

    /// Builds `home/.local/share/Steam` with a second library holding Mouse X.
    pub fn fake_steam(home: &Path) -> PathBuf {
        let root = home.join(".local/share/Steam");
        let lib2 = home.join("games");
        fs::create_dir_all(root.join("steamapps")).expect("mkdir");
        fs::write(
            root.join("steamapps/libraryfolders.vdf"),
            format!(
                "\"libraryfolders\"\n{{\n \"0\" {{ \"path\" \"{}\" }}\n \"1\" {{ \"path\" \"{}\" }}\n}}\n",
                root.display(),
                lib2.display()
            ),
        )
        .expect("write vdf");
        let apps = lib2.join("steamapps");
        fs::create_dir_all(apps.join("common/MouseX/pristine")).expect("mkdir");
        fs::write(apps.join(format!("appmanifest_{APP_ID}.acf")), MANIFEST).expect("write acf");
        fs::write(
            apps.join("common/MouseX/pristine/cursorqt_core.exe"),
            crate::builtin::tests::fake_exe(b"SKIN"),
        )
        .expect("exe");
        let ws = apps.join(format!("workshop/content/{APP_ID}"));
        for id in ["222", "111", "not-a-number"] {
            fs::create_dir_all(ws.join(id)).expect("mkdir");
            fs::write(ws.join(id).join("skin.curskin"), b"").expect("skin");
        }
        fs::create_dir_all(ws.join("333")).expect("empty item");
        lib2
    }

    #[test]
    fn finds_install_in_second_library() {
        let home = tempfile::tempdir().expect("tmp");
        let lib2 = fake_steam(home.path());
        let install = find_install(home.path()).expect("install");
        assert_eq!(install.library, lib2);
        let ids: Vec<u64> = workshop_items(&install).iter().map(|i| i.id).collect();
        assert_eq!(
            ids,
            vec![111, 222],
            "sorted, numeric, with skin.curskin only"
        );
    }

    #[test]
    fn no_steam_or_no_app_is_an_error() {
        let home = tempfile::tempdir().expect("tmp");
        assert!(find_install(home.path()).is_err());
        fs::create_dir_all(home.path().join(".local/share/Steam/steamapps")).expect("mkdir");
        let err = find_install(home.path()).expect_err("no app");
        assert!(err.to_string().contains("not installed"));
    }

    #[test]
    fn workshop_files_without_a_real_install_are_refused() {
        let home = tempfile::tempdir().expect("tmp");
        let lib2 = fake_steam(home.path());
        let acf = lib2.join(format!("steamapps/appmanifest_{APP_ID}.acf"));
        let exe = lib2.join("steamapps/common/MouseX/pristine/cursorqt_core.exe");
        for bad in [
            MANIFEST.replace("4255580", "480"),
            MANIFEST.replace(" \"StateFlags\" \"4\"\n", ""),
            MANIFEST.replace("\"4\"", "\"2\""),
        ] {
            fs::write(&acf, &bad).expect("write");
            assert!(find_install(home.path()).is_err(), "{bad}");
        }
        fs::write(&acf, MANIFEST).expect("write");
        fs::write(&exe, b"not a program").expect("write");
        assert!(find_install(home.path()).is_err(), "exe must be a program");
        // A program, but not Mouse X: the catalog refuses it, Workshop included.
        fs::write(&exe, b"MZ fake").expect("write");
        assert!(find_install(home.path()).is_ok());
        let Err(err) = crate::Catalog::discover(home.path()) else {
            panic!("a program that is not Mouse X must be refused");
        };
        assert!(
            err.to_string().contains("does not look like Mouse X"),
            "{err}"
        );
    }

    #[test]
    fn rejects_path_like_installdir() {
        let home = tempfile::tempdir().expect("tmp");
        let lib2 = fake_steam(home.path());
        fs::write(
            lib2.join(format!("steamapps/appmanifest_{APP_ID}.acf")),
            "\"AppState\" { \"installdir\" \"../../etc\" }",
        )
        .expect("write");
        assert!(find_install(home.path()).is_err());
    }
}
