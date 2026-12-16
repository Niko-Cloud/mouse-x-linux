//! Desktop Check: the core's read-only doctor as a list, with the one thing
//! to fix next at the top.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use mousex_core::apply::{self, Desktop, Target};
use mousex_core::doctor::{self, Check, Status};

use crate::window::{Win, run_bg};

pub struct DoctorPage {
    pub root: adw::ToolbarView,
    page: adw::PreferencesPage,
    refresh_btn: gtk::Button,
    groups: RefCell<Vec<adw::PreferencesGroup>>,
}

impl DoctorPage {
    pub fn new() -> Self {
        let refresh_btn = gtk::Button::builder()
            .icon_name("view-refresh-symbolic")
            .tooltip_text("Check Again")
            .build();
        let header = adw::HeaderBar::builder()
            .title_widget(&adw::WindowTitle::new("Desktop Check", ""))
            .build();
        header.pack_end(&refresh_btn);
        let page = adw::PreferencesPage::builder()
            .description(
                "What decides your cursor, read without changing anything. X11 apps keep the \
                 old cursor until they restart.",
            )
            .build();
        let root = adw::ToolbarView::new();
        root.add_top_bar(&header);
        root.set_content(Some(&page));
        DoctorPage {
            root,
            page,
            refresh_btn,
            groups: RefCell::default(),
        }
    }

    pub fn connect(&self, win: &Rc<Win>) {
        let weak = win.weak();
        self.refresh_btn.connect_clicked(move |_| {
            if let Some(w) = weak.upgrade() {
                w.doctor_refresh();
            }
        });
    }

    pub fn refresh(&self, win: &Rc<Win>) {
        let weak = win.weak();
        run_bg(
            || -> Result<Vec<Check>, String> {
                let t = Target::from_env().map_err(|e| e.to_string())?;
                Ok(doctor::run(&t, &apply::System, Desktop::detect()))
            },
            move |r| {
                if let Some(w) = weak.upgrade() {
                    w.doctor_show(r);
                }
            },
        );
    }

    pub fn show(
        &self,
        win: &Rc<Win>,
        checks: Result<Vec<Check>, String>,
        titles: &HashMap<String, String>,
    ) -> Option<(&'static str, &'static str)> {
        for g in self.groups.borrow_mut().drain(..) {
            self.page.remove(&g);
        }
        let checks = match checks {
            Ok(c) => c,
            Err(e) => vec![Check {
                status: Status::Fail,
                label: "Setup".into(),
                detail: e,
            }],
        };
        let next = checks
            .iter()
            .find(|c| c.status == Status::Fail)
            .or_else(|| checks.iter().find(|c| c.status == Status::Warn));

        let first = adw::PreferencesGroup::builder().title("Next Step").build();
        match next {
            Some(c) => first.add(&row(win, c, titles)),
            None => first.add(
                &adw::ActionRow::builder()
                    .title("Everything is set up")
                    .subtitle("Nothing needs your attention.")
                    .build(),
            ),
        }
        let all = adw::PreferencesGroup::builder().title("All Checks").build();
        for c in &checks {
            all.add(&row(win, c, titles));
        }
        self.page.add(&first);
        self.page.add(&all);
        *self.groups.borrow_mut() = vec![first, all];

        match next.map(|c| &c.status) {
            Some(Status::Fail) => Some(("dialog-error-symbolic", "error")),
            Some(Status::Warn) => Some(("dialog-warning-symbolic", "warning")),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
enum Fix {
    OpenWearing,
}

/// The core's checks are worded for the terminal; say the same thing in
/// the app's own words, and offer the button that fixes it.
fn words(
    c: &Check,
    titles: &HashMap<String, String>,
) -> (String, String, Option<(&'static str, Fix)>) {
    let detail = c.detail.clone();
    let failing = matches!(c.status, Status::Fail | Status::Warn);
    match c.label.as_str() {
        "mousex-active" if failing => (
            "Active theme link".into(),
            "Missing or out of date. Apply your skin again to fix it.".into(),
            Some(("Open Skin", Fix::OpenWearing)),
        ),
        "mousex-active" => ("Active theme link".into(), detail, None),
        "Applied" if detail.starts_with("nothing") => (
            "Applied".into(),
            "Nothing yet. Open a card and press Apply.".into(),
            None,
        ),
        "Applied" => {
            let named = titles
                .iter()
                .find(|(slug, _)| detail.starts_with(slug.as_str()))
                .map(|(slug, t)| detail.replacen(slug.as_str(), t, 1));
            ("Applied".into(), named.unwrap_or(detail), None)
        }
        "niri" if failing && detail.contains("niri apply") => (
            "niri".into(),
            "Not using your skin yet, so Steam and other X11 apps keep the old cursor. \
             Apply your skin again to fix it."
                .into(),
            Some(("Open Skin", Fix::OpenWearing)),
        ),
        "Steam" if c.status == Status::Ok => ("Steam".into(), "Found".into(), None),
        "Session" => {
            let (kind, desk) = detail.split_once(", ").unwrap_or((detail.as_str(), ""));
            let kind = match kind {
                "wayland" => "Wayland",
                "x11" => "X11",
                other => other,
            };
            let text = if desk.is_empty() || desk == "other" {
                kind.to_string()
            } else {
                format!("{kind}, {desk}")
            };
            ("Session".into(), text, None)
        }
        "GSettings cursor-theme" => ("Desktop cursor setting".into(), detail, None),
        "~/.icons/default" => ("X11 default cursor".into(), detail, None),
        "XCURSOR_THEME" => ("Cursor in this session".into(), detail, None),
        slug if titles.contains_key(slug) => {
            let text = if failing {
                "Theme folder missing or broken. Sync rebuilds it.".to_string()
            } else {
                theme_summary(&detail)
            };
            (titles[slug].clone(), text, None)
        }
        _ => (c.label.clone(), detail, None),
    }
}

/// "sizes [24, 32, 48, 64, 96], 8 frame(s)" -> "24 to 96 px, 8 frames".
fn theme_summary(detail: &str) -> String {
    let Some((sizes, rest)) = detail
        .strip_prefix("sizes [")
        .and_then(|d| d.split_once("], "))
    else {
        return detail.to_string();
    };
    let nums: Vec<&str> = sizes.split(", ").collect();
    let range = match (nums.first(), nums.last()) {
        (Some(a), Some(b)) if a != b => format!("{a} to {b} px"),
        (Some(a), _) => format!("{a} px"),
        _ => String::new(),
    };
    let frames = rest.trim_end_matches(" frame(s)");
    let frames = if frames == "1" {
        "1 frame".to_string()
    } else {
        format!("{frames} frames")
    };
    format!("{range}, {frames}")
}

fn row(win: &Rc<Win>, c: &Check, titles: &HashMap<String, String>) -> adw::ActionRow {
    let (icon, class, word) = match c.status {
        Status::Ok => ("object-select-symbolic", "success", "OK"),
        Status::Warn => ("dialog-warning-symbolic", "warning", "Warning"),
        Status::Fail => ("dialog-error-symbolic", "error", "Problem"),
        Status::Info => ("dialog-information-symbolic", "dim-label", "Info"),
    };
    let (title, subtitle, fix) = words(c, titles);
    let row = adw::ActionRow::builder()
        .title(&title)
        .subtitle(&subtitle)
        .subtitle_selectable(true)
        .build();
    let img = gtk::Image::builder()
        .icon_name(icon)
        .css_classes([class])
        .tooltip_text(word)
        .build();
    img.update_property(&[gtk::accessible::Property::Label(word)]);
    row.add_prefix(&img);
    if let Some((label, fix)) = fix {
        let b = gtk::Button::builder()
            .label(label)
            .valign(gtk::Align::Center)
            .build();
        let weak = win.weak();
        b.connect_clicked(move |_| {
            let Some(w) = weak.upgrade() else { return };
            match fix {
                Fix::OpenWearing => w.open_wearing(),
            }
        });
        row.add_suffix(&b);
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_summary_reads_like_prose() {
        assert_eq!(
            theme_summary("sizes [24, 32, 48, 64, 96], 8 frame(s)"),
            "24 to 96 px, 8 frames"
        );
        assert_eq!(theme_summary("sizes [32], 1 frame(s)"), "32 px, 1 frame");
        assert_eq!(theme_summary("other"), "other");
    }
}
