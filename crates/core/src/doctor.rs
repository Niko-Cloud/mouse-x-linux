//! `doctor`: a read-only checklist of everything that affects the cursor.
//! It never changes anything.

use std::path::Path;

use crate::apply::{ACTIVE, Desktop, Exec, Target};
use crate::state::State;

#[derive(Debug, PartialEq)]
pub enum Status {
    Ok,
    Warn,
    Fail,
    Info,
}

#[derive(Debug)]
pub struct Check {
    pub status: Status,
    pub label: String,
    pub detail: String,
}

fn check(status: Status, label: &str, detail: impl Into<String>) -> Check {
    Check {
        status,
        label: label.into(),
        detail: detail.into(),
    }
}

pub fn run(t: &Target, exec: &dyn Exec, desk: Desktop) -> Vec<Check> {
    let mut out = Vec::new();

    // Steam and Mouse X
    let roots = crate::steam::steam_roots(&t.home);
    out.push(if roots.is_empty() {
        check(Status::Fail, "Steam", "not found")
    } else {
        check(Status::Ok, "Steam", format!("{} root(s)", roots.len()))
    });
    match crate::Catalog::discover(&t.home) {
        Ok(c) => {
            out.push(check(
                Status::Ok,
                "Mouse X",
                c.install.library.display().to_string(),
            ));
            let workshop = c.workshop_ids().len();
            let builtin = c.entries.len() - workshop;
            out.push(check(
                if workshop > 0 {
                    Status::Ok
                } else {
                    Status::Warn
                },
                "Skins",
                format!("{workshop} Workshop, {builtin} built-in"),
            ));
        }
        Err(e) => out.push(check(Status::Fail, "Mouse X", e.to_string())),
    }

    // Session
    let session = std::env::var("XDG_SESSION_TYPE").unwrap_or_else(|_| "unknown".into());
    let mut desks = Vec::new();
    for (on, name) in [
        (desk.niri, "niri"),
        (desk.hyprland, "Hyprland"),
        (desk.sway, "Sway"),
        (desk.kde, "KDE"),
    ] {
        if on {
            desks.push(name);
        }
    }
    let desks = if desks.is_empty() {
        "other".to_string()
    } else {
        desks.join(", ")
    };
    out.push(check(
        Status::Info,
        "Session",
        format!("{session}, {desks}"),
    ));

    // What we applied
    let state = State::load(&t.state).unwrap_or_default();
    out.push(check(
        Status::Info,
        "Installed themes",
        state.installed.len().to_string(),
    ));
    for i in &state.installed {
        out.push(theme_check(&t.icons.join(&i.slug), &i.slug));
    }
    match &state.applied {
        None => out.push(check(
            Status::Info,
            "Applied",
            "nothing (run `apply <skin>`)",
        )),
        Some(a) => {
            out.push(check(
                Status::Ok,
                "Applied",
                format!("{} at size {}", a.slug, a.size),
            ));
            let link = std::fs::read_link(t.icons.join(ACTIVE)).ok();
            out.push(if link.as_deref() == Some(Path::new(&a.slug)) {
                check(Status::Ok, ACTIVE, format!("-> {}", a.slug))
            } else {
                check(Status::Fail, ACTIVE, "missing or stale; run `apply` again")
            });
        }
    }

    // What the desktop uses
    let gtk = exec
        .run(
            "gsettings",
            &["get", "org.gnome.desktop.interface", "cursor-theme"],
        )
        .map(|s| s.trim().trim_matches('\'').to_string());
    out.push(match gtk {
        Ok(v) if v.starts_with("mousex-") => check(Status::Ok, "GSettings cursor-theme", v),
        Ok(v) => check(Status::Info, "GSettings cursor-theme", v),
        Err(_) => check(
            Status::Info,
            "GSettings cursor-theme",
            "gsettings not available",
        ),
    });
    let default_theme = std::fs::read_to_string(t.home.join(".icons/default/index.theme"))
        .ok()
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("Inherits=").map(|v| v.trim().to_string()))
        });
    out.push(match default_theme {
        Some(v) if v == ACTIVE => check(Status::Ok, "~/.icons/default", format!("Inherits={v}")),
        Some(v) => check(Status::Info, "~/.icons/default", format!("Inherits={v}")),
        None => check(
            Status::Info,
            "~/.icons/default",
            "not set (X11 apps use the system default)",
        ),
    });
    let env_theme = std::env::var("XCURSOR_THEME").unwrap_or_default();
    out.push(if state.applied.is_some() && env_theme != ACTIVE && !env_theme.starts_with("mousex-") {
        check(
            Status::Warn,
            "XCURSOR_THEME",
            format!(
                "{env_theme:?} in this shell; X11 apps started from it keep the old cursor until you log out and in"
            ),
        )
    } else {
        check(Status::Info, "XCURSOR_THEME", env_theme)
    });

    if desk.niri {
        out.push(match &t.niri {
            Some(n) if n.enabled() => check(Status::Ok, "niri", "includes mousex.kdl"),
            Some(_) => check(
                Status::Warn,
                "niri",
                "not using mousex themes; run `mousex-linux niri apply` (opt-in)",
            ),
            None => check(Status::Warn, "niri", "config.kdl not found"),
        });
    }
    out
}

fn theme_check(dir: &Path, slug: &str) -> Check {
    let file = dir.join("cursors/default");
    match crate::error::read_limited(&file, 256 * 1024 * 1024)
        .ok()
        .and_then(|b| crate::xcursor::decode(&b).ok())
    {
        Some(images) if !images.is_empty() => {
            let mut sizes: Vec<u32> = images.iter().map(|i| i.nominal).collect();
            sizes.dedup();
            let frames = images.iter().filter(|i| i.nominal == sizes[0]).count();
            check(
                Status::Ok,
                slug,
                format!("sizes {sizes:?}, {frames} frame(s)"),
            )
        }
        _ => check(
            Status::Fail,
            slug,
            "theme folder missing or broken; run `sync`",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoTools;
    impl Exec for NoTools {
        fn run(&self, prog: &str, _: &[&str]) -> crate::Result<String> {
            Err(crate::Error::Other(format!("{prog} missing")))
        }
    }

    #[test]
    fn reports_without_changing_anything() {
        let home = tempfile::tempdir().expect("tmp");
        crate::steam::tests::fake_steam(home.path());
        let t = Target {
            home: home.path().to_path_buf(),
            icons: home.path().join("icons"),
            state: home.path().join("state"),
            niri: None,
        };
        let checks = run(
            &t,
            &NoTools,
            Desktop {
                niri: true,
                ..Desktop::default()
            },
        );
        let get = |l: &str| checks.iter().find(|c| c.label == l).expect(l);
        assert_eq!(get("Steam").status, Status::Ok);
        assert_eq!(get("Mouse X").status, Status::Ok);
        assert_eq!(get("niri").status, Status::Warn);
        assert!(
            get("GSettings cursor-theme")
                .detail
                .contains("not available")
        );
        assert!(
            !t.state.exists() && !t.icons.exists(),
            "doctor wrote nothing"
        );
    }
}
