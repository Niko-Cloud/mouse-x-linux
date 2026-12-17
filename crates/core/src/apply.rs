//! Making an installed theme the active cursor, and undoing it.
//!
//! What `apply` changes, each step best effort:
//! 1. `~/.local/share/icons/mousex-active` -> the theme (atomic symlink swap).
//! 2. `~/.icons/default/index.theme` with `Inherits=mousex-active`: the X
//!    server's root cursor (xwayland-satellite) and any app without a theme
//!    setting. Points at the stable name, so it survives skin changes.
//! 3. GSettings `cursor-theme`/`cursor-size` = the per-skin name (a changed
//!    name is what makes GTK reload).
//! 4. systemd user environment `XCURSOR_THEME=mousex-active`, `XCURSOR_SIZE`.
//! 5. Hyprland / Sway / KDE commands when that desktop is running.
//!
//! The values found before the first `apply` are saved in state.json, and
//! `reset` puts them back. External tools run without a shell, with
//! argument lists.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::state::{State, write_atomic};
use crate::theme;

/// Fixed theme name that always points at the current skin.
pub const ACTIVE: &str = "mousex-active";
const GNOME_IFACE: &str = "org.gnome.desktop.interface";
const ICONS_DEFAULT_LIMIT: u64 = 64 * 1024;

/// What is active now.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Applied {
    pub slug: String,
    pub size: u32,
}

/// Settings as they were before our first `apply`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Previous {
    pub gtk_theme: Option<String>,
    pub gtk_size: Option<u32>,
    /// Old `~/.icons/default/index.theme`; `None` = the file did not exist.
    pub icons_default: Option<String>,
    pub icons_default_dir_existed: bool,
    pub env_theme: Option<String>,
    pub env_size: Option<String>,
    pub kde_theme: Option<String>,
}

/// Runs external programs. Tests replace it with a recorder.
pub trait Exec {
    /// Run `prog args...`; Ok(stdout) on exit status 0.
    fn run(&self, prog: &str, args: &[&str]) -> Result<String>;
}

/// The real runner: no shell, inherited environment, stdin closed.
pub struct System;

/// Set by an AppImage's start-up hooks to point GTK and GSettings at the
/// copies inside the image. Helper programs (gsettings, systemctl, niri)
/// are the host's own, so they must not see them: a gsettings reading the
/// bundled schemas could miss or mis-type the desktop's keys.
const BUNDLE_VARS: &[&str] = &[
    "GSETTINGS_SCHEMA_DIR",
    "GTK_PATH",
    "GTK_EXE_PREFIX",
    "GTK_DATA_PREFIX",
    "GDK_PIXBUF_MODULE_FILE",
    "GI_TYPELIB_PATH",
];

/// Inside an AppImage, drop the variables that point GTK at the bundle, so
/// a program started from the app uses the system's own files.
pub fn unbundle(cmd: &mut std::process::Command) {
    if std::env::var_os("APPIMAGE").is_some() {
        for var in BUNDLE_VARS {
            cmd.env_remove(var);
        }
    }
}

impl Exec for System {
    fn run(&self, prog: &str, args: &[&str]) -> Result<String> {
        let mut cmd = std::process::Command::new(prog);
        unbundle(&mut cmd);
        let out = cmd
            .args(args)
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| Error::Other(format!("{prog}: {e}")))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(Error::Other(format!("{prog} failed: {}", err.trim())));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

/// Which desktop integrations to use, from the environment.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Desktop {
    pub niri: bool,
    pub hyprland: bool,
    pub sway: bool,
    pub kde: bool,
}

impl Desktop {
    pub fn detect() -> Self {
        let has = |v: &str| std::env::var_os(v).is_some_and(|s| !s.is_empty());
        let current = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        Desktop {
            niri: has("NIRI_SOCKET"),
            hyprland: has("HYPRLAND_INSTANCE_SIGNATURE"),
            sway: has("SWAYSOCK"),
            kde: current.split(':').any(|d| d.eq_ignore_ascii_case("KDE")),
        }
    }
}

/// Paths `apply` touches. Tests point `home`/`icons` at a temp folder.
#[derive(Clone, Debug)]
pub struct Target {
    pub home: PathBuf,
    pub icons: PathBuf,
    pub state: PathBuf,
    /// Set when niri is running and its config was found.
    pub niri: Option<crate::niri::Niri>,
}

impl Target {
    /// The real locations for the current user. niri is included only when
    /// it is the running compositor and its config was found.
    pub fn from_env() -> Result<Self> {
        let dirs = crate::actions::Dirs::from_env()?;
        let home = crate::paths::home_dir()?;
        let niri = if Desktop::detect().niri {
            crate::niri::Niri::locate(&home, &dirs.state).ok()
        } else {
            None
        };
        Ok(Target {
            home,
            icons: dirs.icons,
            state: dirs.state,
            niri,
        })
    }

    fn icons_default(&self) -> PathBuf {
        self.home.join(".icons/default/index.theme")
    }
}

/// Make `slug` the active cursor at `size`. Returns notes for the user.
pub fn apply(
    t: &Target,
    exec: &dyn Exec,
    desk: Desktop,
    slug: &str,
    size: u32,
) -> Result<Vec<String>> {
    if !theme::is_our_slug(slug) || slug == ACTIVE || !t.icons.join(slug).is_dir() {
        return Err(Error::Other(format!(
            "{slug} is not an installed mousex theme"
        )));
    }
    let mut state = State::load(&t.state)?;
    if state.previous.is_none() {
        state.previous = Some(capture(t, exec, desk));
    }
    let mut notes = Vec::new();

    point_active_link(&t.icons, slug)?;
    let default_file = "[Icon Theme]\nName=Default\nInherits=mousex-active\n";
    if let Err(e) = write_atomic(&t.icons_default(), default_file.as_bytes()) {
        notes.push(format!("~/.icons/default not updated: {e}"));
    }

    let size_s = size.to_string();
    let steps: Vec<(&str, Vec<&str>)> = {
        let mut s = vec![
            ("gsettings", vec!["set", GNOME_IFACE, "cursor-theme", slug]),
            (
                "gsettings",
                vec!["set", GNOME_IFACE, "cursor-size", &size_s],
            ),
        ];
        if desk.hyprland {
            s.push(("hyprctl", vec!["setcursor", slug, &size_s]));
        }
        if desk.sway {
            s.push(("swaymsg", vec!["seat", "*", "xcursor_theme", slug, &size_s]));
        }
        if desk.kde {
            s.push(("plasma-apply-cursortheme", vec![slug]));
        }
        s
    };
    for (prog, args) in &steps {
        if let Err(e) = exec.run(prog, args) {
            notes.push(e.to_string());
        }
    }
    if let Some(niri) = &t.niri {
        match niri.update(slug, size) {
            Ok(true) => {}
            Ok(false) => notes.push(
                "niri: run `mousex-linux niri apply` once to let niri use mousex themes".into(),
            ),
            Err(e) => notes.push(format!("niri: {e}")),
        }
    }
    let env_theme = format!("XCURSOR_THEME={ACTIVE}");
    let env_size = format!("XCURSOR_SIZE={size}");
    if let Err(e) = exec.run(
        "systemctl",
        &["--user", "set-environment", &env_theme, &env_size],
    ) {
        notes.push(e.to_string());
    }

    state.applied = Some(Applied {
        slug: slug.to_string(),
        size,
    });
    state.save(&t.state)?;
    notes.push(
        "X11 apps (and xwayland-satellite) pick up the new cursor when they restart; \
         log out and in once after the first apply."
            .into(),
    );
    Ok(notes)
}

/// Put back what `apply` changed. Safe to run when nothing is applied.
pub fn reset(t: &Target, exec: &dyn Exec, desk: Desktop) -> Result<Vec<String>> {
    let mut state = State::load(&t.state)?;
    let Some(prev) = state.previous.take() else {
        return Ok(vec!["nothing to reset".into()]);
    };
    let mut notes = Vec::new();
    let mut run = |prog: &str, args: &[&str]| {
        if let Err(e) = exec.run(prog, args) {
            notes.push(e.to_string());
        }
    };

    match &prev.gtk_theme {
        Some(v) => run("gsettings", &["set", GNOME_IFACE, "cursor-theme", v]),
        None => run("gsettings", &["reset", GNOME_IFACE, "cursor-theme"]),
    }
    match prev.gtk_size {
        Some(v) => run(
            "gsettings",
            &["set", GNOME_IFACE, "cursor-size", &v.to_string()],
        ),
        None => run("gsettings", &["reset", GNOME_IFACE, "cursor-size"]),
    }
    let mut set_env = Vec::new();
    let mut unset_env = Vec::new();
    for (key, val) in [
        ("XCURSOR_THEME", &prev.env_theme),
        ("XCURSOR_SIZE", &prev.env_size),
    ] {
        match val {
            Some(v) => set_env.push(format!("{key}={v}")),
            None => unset_env.push(key.to_string()),
        }
    }
    if !set_env.is_empty() {
        let mut args = vec!["--user", "set-environment"];
        args.extend(set_env.iter().map(String::as_str));
        run("systemctl", &args);
    }
    if !unset_env.is_empty() {
        let mut args = vec!["--user", "unset-environment"];
        args.extend(unset_env.iter().map(String::as_str));
        run("systemctl", &args);
    }
    let old_theme = prev.gtk_theme.clone().unwrap_or_else(|| "default".into());
    let old_size = prev.gtk_size.unwrap_or(24).to_string();
    if desk.hyprland {
        run("hyprctl", &["setcursor", &old_theme, &old_size]);
    }
    if desk.sway {
        run(
            "swaymsg",
            &["seat", "*", "xcursor_theme", &old_theme, &old_size],
        );
    }
    if desk.kde
        && let Some(k) = &prev.kde_theme
    {
        run("plasma-apply-cursortheme", &[k]);
    }

    if let Some(niri) = &t.niri
        && niri.enabled()
    {
        match niri.restore(exec, None) {
            Ok(n) => notes.extend(n.into_iter().map(|n| format!("niri: {n}"))),
            Err(e) => notes.push(format!("niri: {e}")),
        }
    }

    let file = t.icons_default();
    match &prev.icons_default {
        Some(text) => write_atomic(&file, text.as_bytes())?,
        None => {
            let _ = std::fs::remove_file(&file);
            if !prev.icons_default_dir_existed
                && let Some(dir) = file.parent()
            {
                let _ = std::fs::remove_dir(dir); // only succeeds if empty
                if let Some(icons) = dir.parent() {
                    let _ = std::fs::remove_dir(icons);
                }
            }
        }
    }
    let link = t.icons.join(ACTIVE);
    if std::fs::symlink_metadata(&link).is_ok_and(|m| m.file_type().is_symlink()) {
        std::fs::remove_file(&link).map_err(|e| Error::io(&link, e))?;
    }

    state.applied = None;
    state.save(&t.state)?;
    Ok(notes)
}

/// Read the current settings so `reset` can restore them.
fn capture(t: &Target, exec: &dyn Exec, desk: Desktop) -> Previous {
    let gs = |key: &str| {
        exec.run("gsettings", &["get", GNOME_IFACE, key])
            .ok()
            .map(|s| s.trim().trim_matches('\'').to_string())
            .filter(|s| !s.is_empty())
    };
    let env = exec
        .run("systemctl", &["--user", "show-environment"])
        .unwrap_or_default();
    let env_var = |key: &str| {
        env.lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
            .map(str::to_string)
    };
    let file = t.icons_default();
    let kde_theme = if desk.kde {
        ["kreadconfig6", "kreadconfig5"].iter().find_map(|prog| {
            exec.run(
                prog,
                &[
                    "--file",
                    "kcminputrc",
                    "--group",
                    "Mouse",
                    "--key",
                    "cursorTheme",
                ],
            )
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        })
    } else {
        None
    };
    Previous {
        gtk_theme: gs("cursor-theme"),
        gtk_size: gs("cursor-size").and_then(|s| s.parse().ok()),
        icons_default: crate::error::read_limited(&file, ICONS_DEFAULT_LIMIT)
            .ok()
            .map(|b| String::from_utf8_lossy(&b).into_owned()),
        icons_default_dir_existed: file.parent().is_some_and(Path::exists),
        env_theme: env_var("XCURSOR_THEME"),
        env_size: env_var("XCURSOR_SIZE"),
        kde_theme,
    }
}

/// Swap `icons/mousex-active` to point at `slug`: build the new link under a
/// temp name, then rename it over the old one (atomic).
fn point_active_link(icons: &Path, slug: &str) -> Result<()> {
    let link = icons.join(ACTIVE);
    if let Ok(m) = std::fs::symlink_metadata(&link)
        && !m.file_type().is_symlink()
    {
        return Err(Error::Other(format!(
            "{} exists and is not our link; remove it first",
            link.display()
        )));
    }
    let tmp = icons.join(format!(".{ACTIVE}.tmp-{}", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    std::os::unix::fs::symlink(slug, &tmp).map_err(|e| Error::io(&tmp, e))?;
    std::fs::rename(&tmp, &link).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        Error::io(&link, e)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Pretends to be gsettings/systemctl and records every call.
    #[derive(Default)]
    struct Fake {
        calls: RefCell<Vec<String>>,
    }

    impl Exec for Fake {
        fn run(&self, prog: &str, args: &[&str]) -> Result<String> {
            let line = format!("{prog} {}", args.join(" "));
            self.calls.borrow_mut().push(line.clone());
            Ok(match line.as_str() {
                "gsettings get org.gnome.desktop.interface cursor-theme" => "'capitaine'\n".into(),
                "gsettings get org.gnome.desktop.interface cursor-size" => "24\n".into(),
                "systemctl --user show-environment" => "HOME=/h\nXCURSOR_THEME=capitaine\n".into(),
                _ => String::new(),
            })
        }
    }

    fn target() -> (tempfile::TempDir, Target) {
        let dir = tempfile::tempdir().expect("tmp");
        let t = Target {
            home: dir.path().to_path_buf(),
            icons: dir.path().join(".local/share/icons"),
            state: dir.path().join(".local/state/mousex-linux"),
            niri: None,
        };
        for slug in ["mousex-a-1", "mousex-b-2"] {
            std::fs::create_dir_all(t.icons.join(slug)).expect("theme");
        }
        (dir, t)
    }

    #[test]
    fn apply_then_reset_restores_everything() {
        let (_dir, t) = target();
        let fake = Fake::default();
        let desk = Desktop {
            hyprland: true,
            ..Desktop::default()
        };

        apply(&t, &fake, desk, "mousex-a-1", 32).expect("apply");
        apply(&t, &fake, desk, "mousex-b-2", 48).expect("apply again");
        assert_eq!(
            std::fs::read_link(t.icons.join(ACTIVE)).expect("link"),
            PathBuf::from("mousex-b-2")
        );
        let def = std::fs::read_to_string(t.icons_default()).expect("default");
        assert!(def.contains("Inherits=mousex-active"));
        let calls = fake.calls.borrow().clone();
        assert!(
            calls.contains(
                &"gsettings set org.gnome.desktop.interface cursor-theme mousex-b-2".into()
            )
        );
        assert!(calls.contains(&"hyprctl setcursor mousex-b-2 48".into()));
        assert!(calls.contains(
            &"systemctl --user set-environment XCURSOR_THEME=mousex-active XCURSOR_SIZE=48".into()
        ));
        assert_eq!(
            calls
                .iter()
                .filter(|c| c.starts_with("gsettings get"))
                .count(),
            2,
            "previous values are captured once, before the first apply"
        );

        fake.calls.borrow_mut().clear();
        reset(&t, &fake, desk).expect("reset");
        let calls = fake.calls.borrow().clone();
        assert!(
            calls.contains(
                &"gsettings set org.gnome.desktop.interface cursor-theme capitaine".into()
            )
        );
        assert!(calls.contains(&"gsettings set org.gnome.desktop.interface cursor-size 24".into()));
        assert!(calls.contains(&"systemctl --user set-environment XCURSOR_THEME=capitaine".into()));
        assert!(calls.contains(&"systemctl --user unset-environment XCURSOR_SIZE".into()));
        assert!(calls.contains(&"hyprctl setcursor capitaine 24".into()));
        assert!(
            !t.home.join(".icons").exists(),
            "folders we created are gone"
        );
        assert!(std::fs::symlink_metadata(t.icons.join(ACTIVE)).is_err());
        let state = State::load(&t.state).expect("state");
        assert!(state.applied.is_none() && state.previous.is_none());
        assert_eq!(
            reset(&t, &fake, desk).expect("again"),
            vec!["nothing to reset"]
        );
    }

    #[test]
    fn reset_restores_an_existing_default_theme_file() {
        let (_dir, t) = target();
        let original = "[Icon Theme]\nInherits=Breeze\n";
        std::fs::create_dir_all(t.home.join(".icons/default")).expect("mkdir");
        std::fs::write(t.icons_default(), original).expect("write");
        apply(&t, &Fake::default(), Desktop::default(), "mousex-a-1", 24).expect("apply");
        reset(&t, &Fake::default(), Desktop::default()).expect("reset");
        assert_eq!(
            std::fs::read_to_string(t.icons_default()).expect("read"),
            original
        );
    }

    #[test]
    fn refuses_unknown_or_foreign_themes() {
        let (_dir, t) = target();
        let fake = Fake::default();
        for slug in ["Adwaita", "mousex-missing-9", ACTIVE, "../mousex-a-1"] {
            assert!(
                apply(&t, &fake, Desktop::default(), slug, 24).is_err(),
                "{slug}"
            );
        }
        // A real folder named mousex-active is never replaced.
        std::fs::create_dir_all(t.icons.join(ACTIVE)).expect("mkdir");
        assert!(apply(&t, &fake, Desktop::default(), "mousex-a-1", 24).is_err());
    }
}
