//! Xcursor theme layout: cursor names, fallbacks, slugs and atomic install.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::model::PointerState;

/// Prefix of every theme we install. Nothing outside `mousex-*` is ever touched.
pub const PREFIX: &str = "mousex-";

/// State -> (file name, aliases). File names are CSS cursor names; aliases
/// cover the legacy X11 names that X11 apps still request (`left_ptr`,
/// `xterm`, `hand2`, ...).
pub const NAMES: &[(PointerState, &str, &[&str])] = &[
    (
        PointerState::Arrow,
        "default",
        &[
            "left_ptr",
            "arrow",
            "top_left_arrow",
            "context-menu",
            "copy",
            "alias",
            "dnd-none",
        ],
    ),
    (
        PointerState::IBeam,
        "text",
        &["xterm", "ibeam", "vertical-text"],
    ),
    (PointerState::Wait, "wait", &["watch"]),
    (
        PointerState::Busy,
        "progress",
        &["left_ptr_watch", "half-busy"],
    ),
    (
        PointerState::Cross,
        "crosshair",
        &["cross", "tcross", "cell", "zoom-in", "zoom-out"],
    ),
    (PointerState::UpArrow, "up-arrow", &["center_ptr"]),
    (
        PointerState::PointingHand,
        "pointer",
        &["hand1", "hand2", "pointing_hand", "grab", "openhand"],
    ),
    (
        PointerState::Forbidden,
        "not-allowed",
        &["no-drop", "forbidden", "crossed_circle", "circle"],
    ),
    (
        PointerState::WhatsThis,
        "help",
        &["question_arrow", "whats_this", "left_ptr_help"],
    ),
    (
        PointerState::SizeAll,
        "move",
        &[
            "all-scroll",
            "fleur",
            "size_all",
            "grabbing",
            "closedhand",
            "dnd-move",
        ],
    ),
    (
        PointerState::SizeVertical,
        "ns-resize",
        &[
            "n-resize",
            "s-resize",
            "sb_v_double_arrow",
            "size_ver",
            "v_double_arrow",
            "top_side",
            "bottom_side",
        ],
    ),
    (
        PointerState::SizeHorizontal,
        "ew-resize",
        &[
            "e-resize",
            "w-resize",
            "sb_h_double_arrow",
            "size_hor",
            "h_double_arrow",
            "left_side",
            "right_side",
        ],
    ),
    // Mouse X's diagonals are the reverse of Qt's: its built-in skins and
    // Workshop skins draw SIZE_FDIAGONAL as "/" and SIZE_BDIAGONAL as "\".
    (
        PointerState::SizeBDiagonal,
        "nwse-resize",
        &[
            "nw-resize",
            "se-resize",
            "size_fdiag",
            "bottom_right_corner",
            "top_left_corner",
        ],
    ),
    (
        PointerState::SizeFDiagonal,
        "nesw-resize",
        &[
            "ne-resize",
            "sw-resize",
            "size_bdiag",
            "bottom_left_corner",
            "top_right_corner",
        ],
    ),
    (PointerState::SplitVertical, "row-resize", &["split_v"]),
    (PointerState::SplitHorizontal, "col-resize", &["split_h"]),
];

/// The state to draw for `state` when the skin does not have it.
fn fallback(state: PointerState) -> PointerState {
    use PointerState::*;
    match state {
        Busy => Wait,
        SplitVertical => SizeVertical,
        SplitHorizontal => SizeHorizontal,
        _ => Arrow,
    }
}

/// Follow the fallback chain until a state the skin has. `None` only when
/// the skin has nothing usable at all.
pub fn resolve<T>(have: &BTreeMap<PointerState, T>, state: PointerState) -> Option<PointerState> {
    let mut s = state;
    for _ in 0..4 {
        if have.contains_key(&s) {
            return Some(s);
        }
        s = fallback(s);
    }
    have.keys().next().copied()
}

pub fn file_name(state: PointerState) -> &'static str {
    NAMES
        .iter()
        .find(|(s, _, _)| *s == state)
        .map(|(_, f, _)| *f)
        .unwrap_or("default")
}

/// Theme folder name: `mousex-` + lowercase ASCII letters, digits and dashes.
/// It can never contain a path separator or `..`, so a skin name cannot
/// steer where we write.
pub fn slug(name: &str, id: &str) -> String {
    let mut s = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            s.push(c);
        } else if !s.ends_with('-') && !s.is_empty() {
            s.push('-');
        }
        if s.len() >= 40 {
            break;
        }
    }
    let s = s.trim_end_matches('-');
    let id: String = id.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    if s.is_empty() || s == id.to_lowercase() {
        format!("{PREFIX}{}", id.to_lowercase())
    } else {
        format!("{PREFIX}{s}-{}", id.to_lowercase())
    }
}

/// True for names `slug()` can produce. Checked again before deleting anything.
pub fn is_our_slug(name: &str) -> bool {
    name.len() > PREFIX.len()
        && name.starts_with(PREFIX)
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Keep `index.theme` values on one line and free of control characters.
fn ini_value(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .trim()
        .to_string()
}

/// Write a theme to `<icons>/<slug>/`, replacing any previous version.
///
/// The theme is built in a hidden temp folder next to the destination and
/// renamed into place, so a compositor never reads a half-written theme.
/// `cursors` holds the encoded Xcursor file for each state the skin has.
pub fn install(
    icons_dir: &Path,
    slug: &str,
    title: &str,
    source: &str,
    cursors: &BTreeMap<PointerState, Vec<u8>>,
) -> Result<PathBuf> {
    if !is_our_slug(slug) {
        return Err(Error::Other(format!("refusing theme name {slug:?}")));
    }
    if cursors.is_empty() {
        return Err(Error::Other("no cursors to install".into()));
    }
    std::fs::create_dir_all(icons_dir).map_err(|e| Error::io(icons_dir, e))?;
    let dest = icons_dir.join(slug);
    let tmp = icons_dir.join(format!(".{slug}.tmp-{}", std::process::id()));
    let old = icons_dir.join(format!(".{slug}.old-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);

    let result = write_theme(&tmp, title, source, cursors).and_then(|()| {
        if dest.exists() {
            std::fs::rename(&dest, &old).map_err(|e| Error::io(&dest, e))?;
        }
        std::fs::rename(&tmp, &dest).map_err(|e| Error::io(&dest, e))
    });
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&tmp);
        if old.exists() && !dest.exists() {
            let _ = std::fs::rename(&old, &dest);
        }
    }
    let _ = std::fs::remove_dir_all(&old);
    result.map(|()| dest)
}

fn write_theme(
    dir: &Path,
    title: &str,
    source: &str,
    cursors: &BTreeMap<PointerState, Vec<u8>>,
) -> Result<()> {
    let cursor_dir = dir.join("cursors");
    std::fs::create_dir_all(&cursor_dir).map_err(|e| Error::io(&cursor_dir, e))?;

    let index = format!(
        "[Icon Theme]\nName=Mouse X: {}\nComment=Converted by mousex-linux from {} for personal use only. Do not redistribute.\nInherits=Adwaita\n",
        ini_value(title),
        ini_value(source),
    );
    write(&dir.join("index.theme"), index.as_bytes())?;

    for &(state, file, aliases) in NAMES {
        let Some(have) = resolve(cursors, state) else {
            continue;
        };
        let path = cursor_dir.join(file);
        if have == state {
            write(&path, &cursors[&state])?;
        } else {
            symlink(file_name(have), &path)?;
        }
        for alias in aliases {
            symlink(file, &cursor_dir.join(alias))?;
        }
    }
    Ok(())
}

fn write(path: &Path, data: &[u8]) -> Result<()> {
    std::fs::write(path, data).map_err(|e| Error::io(path, e))
}

fn symlink(target: &str, link: &Path) -> Result<()> {
    std::os::unix::fs::symlink(target, link).map_err(|e| Error::io(link, e))
}

/// Delete an installed theme. Only folders named like our slugs are removed.
pub fn uninstall(icons_dir: &Path, slug: &str) -> Result<()> {
    if !is_our_slug(slug) {
        return Err(Error::Other(format!("refusing to delete {slug:?}")));
    }
    let dir = icons_dir.join(slug);
    // symlink_metadata: never follow a link out of the icons folder.
    match std::fs::symlink_metadata(&dir) {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(&dir).map_err(|e| Error::io(&dir, e)),
        Ok(_) => std::fs::remove_file(&dir).map_err(|e| Error::io(&dir, e)),
        Err(_) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// Every cursor name a toolkit may ask for (CSS cursor names from MDN
    /// plus the common X11 legacy names).
    const REQUESTED: &[&str] = &[
        "default",
        "context-menu",
        "help",
        "pointer",
        "progress",
        "wait",
        "cell",
        "crosshair",
        "text",
        "vertical-text",
        "alias",
        "copy",
        "move",
        "no-drop",
        "not-allowed",
        "grab",
        "grabbing",
        "all-scroll",
        "col-resize",
        "row-resize",
        "n-resize",
        "e-resize",
        "s-resize",
        "w-resize",
        "ne-resize",
        "nw-resize",
        "se-resize",
        "sw-resize",
        "ew-resize",
        "ns-resize",
        "nesw-resize",
        "nwse-resize",
        "zoom-in",
        "zoom-out",
        "left_ptr",
        "xterm",
        "hand1",
        "hand2",
        "watch",
        "left_ptr_watch",
        "fleur",
        "crossed_circle",
        "question_arrow",
        "sb_h_double_arrow",
        "sb_v_double_arrow",
        "top_left_corner",
        "bottom_right_corner",
        "top_right_corner",
        "bottom_left_corner",
        "top_side",
        "bottom_side",
        "left_side",
        "right_side",
    ];

    #[test]
    fn every_requested_name_is_provided_once() {
        let mut seen = BTreeSet::new();
        for (_, file, aliases) in NAMES {
            assert!(seen.insert(*file), "{file} listed twice");
            for a in *aliases {
                assert!(seen.insert(*a), "{a} listed twice");
            }
        }
        for name in REQUESTED {
            assert!(seen.contains(name), "{name} is not provided");
        }
        assert_eq!(
            NAMES.len(),
            PointerState::ALL.len(),
            "every state has a file"
        );
    }

    #[test]
    fn diagonals_match_the_art() {
        assert_eq!(file_name(PointerState::SizeFDiagonal), "nesw-resize");
        assert_eq!(file_name(PointerState::SizeBDiagonal), "nwse-resize");
    }

    #[test]
    fn fallbacks() {
        let have: BTreeMap<_, ()> = [(PointerState::Arrow, ()), (PointerState::Wait, ())].into();
        assert_eq!(resolve(&have, PointerState::Busy), Some(PointerState::Wait));
        assert_eq!(
            resolve(&have, PointerState::SplitVertical),
            Some(PointerState::Arrow)
        );
        assert_eq!(
            resolve(&have, PointerState::Arrow),
            Some(PointerState::Arrow)
        );
        let only_hand: BTreeMap<_, ()> = [(PointerState::PointingHand, ())].into();
        assert_eq!(
            resolve(&only_hand, PointerState::IBeam),
            Some(PointerState::PointingHand)
        );
        assert_eq!(
            resolve(&BTreeMap::<_, ()>::new(), PointerState::Arrow),
            None
        );
    }

    #[test]
    fn slugs_are_safe() {
        assert_eq!(
            slug("Hatsune Miku good", "3744248196"),
            "mousex-hatsune-miku-good-3744248196"
        );
        assert_eq!(slug("../../etc/passwd", "1"), "mousex-etc-passwd-1");
        assert_eq!(slug("", "42"), "mousex-42");
        assert_eq!(
            slug("42", "42"),
            "mousex-42",
            "unnamed skins do not repeat the id"
        );
        assert_eq!(
            slug("Clair Obscur: Expedition 33 - Lune (static)", "9"),
            "mousex-clair-obscur-expedition-33-lune-static-9"
        );
        assert_eq!(slug("初音ミク", "builtin:Duck"), "mousex-builtinduck");
        for s in ["mousex-a-1", "mousex-builtinduck"] {
            assert!(is_our_slug(s));
        }
        for s in [
            "mousex-",
            "Adwaita",
            "mousex-../x",
            "mousex-A",
            "mousex-a/b",
        ] {
            assert!(!is_our_slug(s), "{s}");
        }
    }

    #[test]
    fn install_writes_files_links_and_index() {
        let icons = tempfile::tempdir().expect("tmp");
        let mut cursors = BTreeMap::new();
        cursors.insert(PointerState::Arrow, b"arrow".to_vec());
        cursors.insert(PointerState::Wait, b"wait".to_vec());
        let dest = install(
            icons.path(),
            "mousex-t-1",
            "T\nInherits=evil",
            "Workshop 1",
            &cursors,
        )
        .expect("install");

        let read = |n: &str| std::fs::read(dest.join("cursors").join(n)).expect(n);
        assert_eq!(read("default"), b"arrow");
        assert_eq!(read("left_ptr"), b"arrow");
        assert_eq!(read("progress"), b"wait", "Busy falls back to Wait");
        assert_eq!(read("left_ptr_watch"), b"wait");
        assert_eq!(read("hand2"), b"arrow", "missing hand falls back to Arrow");
        let link = std::fs::read_link(dest.join("cursors/hand2")).expect("link");
        assert_eq!(link, PathBuf::from("pointer"), "links are relative");

        let index = std::fs::read_to_string(dest.join("index.theme")).expect("index");
        assert!(index.contains("Name=Mouse X: T Inherits=evil\n"), "{index}");
        assert_eq!(index.matches("Inherits=").count(), 2, "no injected line");

        // Reinstall replaces the old theme and leaves no temp folders behind.
        cursors.remove(&PointerState::Wait);
        install(icons.path(), "mousex-t-1", "T", "Workshop 1", &cursors).expect("reinstall");
        assert_eq!(read("progress"), b"arrow");
        let names: Vec<_> = std::fs::read_dir(icons.path())
            .expect("ls")
            .map(|e| e.expect("entry").file_name())
            .collect();
        assert_eq!(names, vec!["mousex-t-1"]);

        uninstall(icons.path(), "mousex-t-1").expect("uninstall");
        assert!(!dest.exists());
        assert!(install(icons.path(), "../evil", "x", "x", &cursors).is_err());
        assert!(uninstall(icons.path(), "Adwaita").is_err());
    }
}
