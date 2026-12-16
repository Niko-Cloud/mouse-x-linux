//! niri: the opt-in config integration. Every change is shown before it is
//! made, backed up, and checked with `niri validate` by the core.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use mousex_core::actions::Dirs;
use mousex_core::apply::{self, Applied, Desktop};
use mousex_core::niri::{self, Niri};
use mousex_core::paths;
use mousex_core::state::State;

use crate::window::{Win, run_bg};

/// Everything the page shows, read off the main thread.
pub struct Info {
    niri: Result<Niri, String>,
    running: bool,
    enabled: bool,
    planned: Option<String>,
    backups: Vec<String>,
    applied: Option<Applied>,
}

fn read_info() -> Info {
    let state_dir = Dirs::from_env().map(|d| d.state);
    let niri = match (paths::home_dir(), &state_dir) {
        (Ok(home), Ok(dir)) => Niri::locate(&home, dir).map_err(|e| e.to_string()),
        (Err(e), _) => Err(e.to_string()),
        (_, Err(e)) => Err(e.to_string()),
    };
    let applied = state_dir
        .ok()
        .and_then(|d| State::load(&d).ok())
        .and_then(|s| s.applied);
    let (enabled, planned, backups) = match &niri {
        Ok(n) => (
            n.enabled(),
            n.planned_change().ok().flatten(),
            n.list_backups(),
        ),
        Err(_) => (false, None, Vec::new()),
    };
    Info {
        niri,
        running: Desktop::detect().niri,
        enabled,
        planned,
        backups,
        applied,
    }
}

pub struct NiriPage {
    pub root: adw::ToolbarView,
    page: adw::PreferencesPage,
    groups: RefCell<Vec<adw::PreferencesGroup>>,
}

impl NiriPage {
    pub fn new() -> Self {
        let header = adw::HeaderBar::builder()
            .title_widget(&adw::WindowTitle::new("niri", ""))
            .build();
        let page = adw::PreferencesPage::builder()
            .description(
                "niri reads its cursor from config.kdl, which is yours. mousex-linux changes it \
                 only when you ask here, backs it up first and checks the result with niri \
                 validate. Nothing is saved if the check fails.",
            )
            .build();
        let root = adw::ToolbarView::new();
        root.add_top_bar(&header);
        root.set_content(Some(&page));
        NiriPage {
            root,
            page,
            groups: RefCell::default(),
        }
    }

    pub fn refresh(&self, win: &Rc<Win>) {
        let weak = win.weak();
        run_bg(read_info, move |info| {
            if let Some(w) = weak.upgrade() {
                w.niri_show(info);
            }
        });
    }

    pub fn show(&self, win: &Rc<Win>, info: Info) {
        for g in self.groups.borrow_mut().drain(..) {
            self.page.remove(&g);
        }
        let mut groups = Vec::new();
        let niri = match info.niri {
            Ok(n) => n,
            Err(e) => {
                let g = adw::PreferencesGroup::builder()
                    .title("Cursor in niri")
                    .build();
                g.add(
                    &adw::ActionRow::builder()
                        .title("niri config not found")
                        .subtitle(if info.running {
                            e
                        } else {
                            "niri isn't running. On other desktops, Apply already sets your \
                             cursor; nothing to do here."
                                .to_string()
                        })
                        .build(),
                );
                self.page.add(&g);
                *self.groups.borrow_mut() = vec![g];
                return;
            }
        };

        // Status and the one action that fits it.
        let g = adw::PreferencesGroup::builder()
            .title("Cursor in niri")
            .build();
        let status = adw::ActionRow::builder()
            .title(if info.enabled {
                "Uses your mousex cursor"
            } else {
                "Not set up"
            })
            .subtitle(match (&info.applied, info.enabled) {
                (_, true) => "Every Apply switches niri's cursor live.".to_string(),
                (Some(_), false) => {
                    "niri hands its own cursor setting to every app it starts, so X11 apps like Steam keep the old cursor until you set this up.".into()
                }
                (None, false) => "Apply a skin first; niri needs a theme to point at.".into(),
            })
            .build();
        let button = if info.enabled {
            let b = gtk::Button::builder()
                .label("Remove")
                .valign(gtk::Align::Center)
                .css_classes(["destructive-action"])
                .build();
            let (weak, n) = (win.weak(), niri.clone());
            b.connect_clicked(move |_| {
                if let Some(w) = weak.upgrade() {
                    confirm_remove(&w, n.clone());
                }
            });
            b
        } else {
            let b = gtk::Button::builder()
                .label("Set Up")
                .valign(gtk::Align::Center)
                .sensitive(info.applied.is_some())
                .css_classes(["suggested-action"])
                .build();
            let (weak, n, planned, applied) = (
                win.weak(),
                niri.clone(),
                info.planned.clone().unwrap_or_default(),
                info.applied.clone(),
            );
            b.connect_clicked(move |_| {
                if let (Some(w), Some(a)) = (weak.upgrade(), applied.clone()) {
                    confirm_enable(&w, n.clone(), &planned, a);
                }
            });
            b
        };
        status.add_suffix(&button);
        g.add(&status);
        g.add(
            &adw::ActionRow::builder()
                .title("Config file")
                .subtitle(niri.config.display().to_string())
                .subtitle_selectable(true)
                .build(),
        );
        groups.push(g);

        // Backups, newest first.
        let b = adw::PreferencesGroup::builder()
            .title("Config Backups")
            .description("A copy of config.kdl is saved before every change; the last 10 are kept.")
            .build();
        if info.backups.is_empty() {
            b.add(&adw::ActionRow::builder().title("No backups yet").build());
        }
        for name in &info.backups {
            let row = adw::ActionRow::builder()
                .title(backup_date(name))
                .subtitle(name)
                .build();
            let restore = gtk::Button::builder()
                .label("Restore")
                .valign(gtk::Align::Center)
                .build();
            let (weak, n, name) = (win.weak(), niri.clone(), name.clone());
            restore.connect_clicked(move |_| {
                if let Some(w) = weak.upgrade() {
                    confirm_restore(&w, n.clone(), name.clone());
                }
            });
            row.add_suffix(&restore);
            b.add(&row);
        }
        groups.push(b);

        // The manual route.
        if let Some(a) = &info.applied {
            let s = adw::PreferencesGroup::builder()
                .title("Prefer to Edit It Yourself?")
                .description("Paste this into config.kdl instead; it never changes on Apply.")
                .build();
            let text = niri::snippet(&a.slug, a.size);
            let label = gtk::Label::builder()
                .label(text.trim_end())
                .xalign(0.0)
                .selectable(true)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .css_classes(["snippet", "monospace"])
                .build();
            let copy = gtk::Button::builder()
                .icon_name("edit-copy-symbolic")
                .tooltip_text("Copy")
                .valign(gtk::Align::Start)
                .css_classes(["flat"])
                .build();
            let weak = win.weak();
            copy.connect_clicked(move |btn| {
                btn.clipboard().set_text(&text);
                if let Some(w) = weak.upgrade() {
                    w.toast("Copied");
                }
            });
            let row = gtk::Box::builder()
                .spacing(12)
                .css_classes(["card", "snippet-box"])
                .build();
            label.set_hexpand(true);
            row.append(&label);
            row.append(&copy);
            s.add(&row);
            groups.push(s);
        }
        for g in &groups {
            self.page.add(g);
        }
        *self.groups.borrow_mut() = groups;
    }
}

/// `config.kdl.<ms since epoch>` as a local date.
fn backup_date(name: &str) -> String {
    name.rsplit('.')
        .next()
        .and_then(|ms| ms.parse::<i64>().ok())
        .and_then(|ms| glib::DateTime::from_unix_local(ms / 1000).ok())
        .and_then(|d| d.format("%e %B %Y, %H:%M").ok())
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| name.to_string())
}

fn ask(
    win: &Rc<Win>,
    heading: &str,
    body: &str,
    detail: Option<&str>,
    yes: &str,
    appearance: adw::ResponseAppearance,
    then: impl Fn() + 'static,
) {
    let d = adw::AlertDialog::new(Some(heading), Some(body));
    if let Some(text) = detail {
        d.set_extra_child(Some(
            &gtk::Label::builder()
                .label(text)
                .xalign(0.0)
                .selectable(true)
                .css_classes(["snippet", "monospace", "card"])
                .build(),
        ));
    }
    d.add_responses(&[("cancel", "Cancel"), ("yes", yes)]);
    d.set_response_appearance("yes", appearance);
    d.set_default_response(Some("cancel"));
    d.set_close_response("cancel");
    d.connect_response(Some("yes"), move |_, _| then());
    d.present(Some(&win.window));
}

/// Run a niri change in the background, then toast and refresh.
fn change(
    win: &Rc<Win>,
    done: &'static str,
    failed: &'static str,
    work: impl FnOnce() -> mousex_core::Result<Vec<String>> + Send + 'static,
) {
    let weak = win.weak();
    run_bg(work, move |r| {
        let Some(w) = weak.upgrade() else { return };
        match r {
            Ok(_) => {
                w.toast(done);
                w.refresh_state();
            }
            Err(e) => w.error(failed, &e.to_string()),
        }
    });
}

fn confirm_enable(win: &Rc<Win>, n: Niri, planned: &str, a: Applied) {
    let body = format!(
        "Adds these lines to {} and writes mousex.kdl next to it:",
        n.config.display()
    );
    let weak = win.weak();
    ask(
        win,
        "Let niri use mousex cursors?",
        &body,
        Some(planned),
        "Set Up",
        adw::ResponseAppearance::Suggested,
        move || {
            let Some(w) = weak.upgrade() else { return };
            let (n, a) = (n.clone(), a.clone());
            change(
                &w,
                "niri now uses your mousex cursor. Restart Steam and other X11 apps to see it.",
                "niri config not changed",
                move || n.enable(&apply::System, &a.slug, a.size),
            );
        },
    );
}

fn confirm_remove(win: &Rc<Win>, n: Niri) {
    let weak = win.weak();
    ask(
        win,
        "Remove mousex from your niri config?",
        "Removes the two lines mousex-linux added and deletes mousex.kdl. niri goes back to the \
         cursor set in your own config.",
        None,
        "Remove",
        adw::ResponseAppearance::Destructive,
        move || {
            let Some(w) = weak.upgrade() else { return };
            let n = n.clone();
            change(
                &w,
                "Removed from niri config",
                "niri config not changed",
                move || n.restore(&apply::System, None),
            );
        },
    );
}

fn confirm_restore(win: &Rc<Win>, n: Niri, name: String) {
    let body = format!(
        "Replaces config.kdl with the copy saved {}. Anything you changed in it after that is \
         lost.",
        backup_date(&name)
    );
    let weak = win.weak();
    ask(
        win,
        "Restore this backup?",
        &body,
        None,
        "Restore",
        adw::ResponseAppearance::Destructive,
        move || {
            let Some(w) = weak.upgrade() else { return };
            let (n, name) = (n.clone(), name.clone());
            change(
                &w,
                "Backup restored",
                "niri config not changed",
                move || n.restore(&apply::System, Some(&name)),
            );
        },
    );
}
