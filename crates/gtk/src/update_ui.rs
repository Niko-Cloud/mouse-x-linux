//! The update button at the bottom of the sidebar, shown only when a newer
//! release exists, and the Check for Updates menu item.
//!
//! An AppImage downloads the new AppImage, checks it against the release's
//! SHA256SUMS and replaces itself. Any other install (system package,
//! tarball, cargo) opens the release page instead: replacing those files
//! is the package manager's job.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::gio;
use mousex_core::update::{self, Release, Version};

use crate::window::{Win, run_bg};

pub struct Updater {
    pub button: gtk::Button,
    release: RefCell<Option<Release>>,
    /// A check or download is running.
    busy: Cell<bool>,
}

/// The version to compare with. Debug builds can pretend to be older
/// (MOUSEX_GTK_PRETEND_VERSION=0.0.1) to show the button.
fn installed() -> Version {
    if cfg!(debug_assertions)
        && let Some(v) = std::env::var("MOUSEX_GTK_PRETEND_VERSION")
            .ok()
            .and_then(|v| update::parse_version(&v))
    {
        return v;
    }
    update::current()
}

impl Updater {
    pub fn new() -> Rc<Self> {
        let button = gtk::Button::builder()
            .css_classes(["pill", "suggested-action", "update-button"])
            .margin_start(12)
            .margin_end(12)
            .margin_bottom(6)
            .visible(false)
            .build();
        Rc::new(Updater {
            button,
            release: RefCell::default(),
            busy: Cell::new(false),
        })
    }

    pub fn connect(self: &Rc<Self>, win: &Rc<Win>) {
        let (u, weak) = (self.clone(), win.weak());
        self.button.connect_clicked(move |_| {
            if let Some(w) = weak.upgrade() {
                u.ask(&w);
            }
        });
    }

    /// Look for a newer release in the background. `asked` is the menu
    /// item: it always goes to GitHub and says what it found; the launch
    /// check uses the day-old answer and stays quiet on errors.
    pub fn check(self: &Rc<Self>, win: &Rc<Win>, asked: bool) {
        if self.busy.get() || (!asked && !crate::window::online()) {
            return;
        }
        let Ok(cache) = mousex_core::paths::cache_dir() else {
            return;
        };
        self.busy.set(true);
        let (u, weak) = (self.clone(), win.weak());
        run_bg(
            move || update::check(&cache, installed(), asked),
            move |r| {
                u.busy.set(false);
                let Some(w) = weak.upgrade() else { return };
                match r {
                    Ok(Some(rel)) => u.show(rel),
                    Ok(None) if asked => {
                        w.toast(&format!(
                            "You have the latest version ({})",
                            env!("CARGO_PKG_VERSION")
                        ));
                    }
                    Err(e) if asked => w.error("Could Not Check for Updates", &e.to_string()),
                    _ => {}
                }
            },
        );
    }

    fn show(&self, rel: Release) {
        self.button.set_label(&format!("Update to {}", rel.tag()));
        self.button
            .set_tooltip_text(Some("A newer mousex-linux is available"));
        self.button.set_sensitive(true);
        self.button.set_visible(true);
        *self.release.borrow_mut() = Some(rel);
    }

    /// Explain what will happen, then update or open the release page.
    fn ask(self: &Rc<Self>, win: &Rc<Win>) {
        let Some(rel) = self.release.borrow().clone() else {
            return;
        };
        let appimage = update::running_appimage().filter(|_| rel.appimage.is_some());
        let heading = format!("mousex-linux {} Is Available", rel.tag());
        let d = if appimage.is_some() {
            let d = adw::AlertDialog::new(
                Some(&heading),
                Some(
                    "Download it and replace this AppImage? The download (about 40 MB) is checked \
                     against the release's checksums before anything is replaced.",
                ),
            );
            d.add_responses(&[
                ("cancel", "Not Now"),
                ("notes", "What's New"),
                ("update", "Update"),
            ]);
            d.set_response_appearance("update", adw::ResponseAppearance::Suggested);
            d.set_default_response(Some("update"));
            d
        } else {
            let d = adw::AlertDialog::new(
                Some(&heading),
                Some(
                    "Get it the same way you installed this one: the release page has the Arch \
                     package, the AppImage and the tarball.",
                ),
            );
            d.add_responses(&[("cancel", "Not Now"), ("notes", "Open Release Page")]);
            d.set_response_appearance("notes", adw::ResponseAppearance::Suggested);
            d.set_default_response(Some("notes"));
            d
        };
        d.set_close_response("cancel");
        let (u, weak) = (self.clone(), win.weak());
        d.connect_response(None, move |_, resp| {
            let Some(w) = weak.upgrade() else { return };
            match resp {
                "notes" => {
                    gtk::UriLauncher::new(&rel.page).launch(
                        Some(&w.window),
                        None::<&gio::Cancellable>,
                        |_| {},
                    );
                }
                "update" => {
                    if let Some(path) = appimage.clone() {
                        u.download(&w, rel.clone(), path);
                    }
                }
                _ => {}
            }
        });
        d.present(Some(&win.window));
    }

    fn download(self: &Rc<Self>, win: &Rc<Win>, rel: Release, path: std::path::PathBuf) {
        if self.busy.replace(true) {
            return;
        }
        self.button.set_sensitive(false);
        self.button.set_label("Downloading Update…");
        let (u, weak): (_, Weak<Win>) = (self.clone(), win.weak());
        let target = path.clone();
        run_bg(
            move || update::update_appimage(&rel, &target).map(|()| rel),
            move |r| {
                u.busy.set(false);
                let Some(w) = weak.upgrade() else { return };
                match r {
                    Ok(rel) => {
                        u.button.set_visible(false);
                        u.release.take();
                        let toast = adw::Toast::builder()
                            .title(format!("Updated to {}. Restart to use it.", rel.tag()))
                            .button_label("Restart")
                            .timeout(0)
                            .build();
                        let weak = w.weak();
                        toast.connect_button_clicked(move |_| {
                            if let Some(w) = weak.upgrade() {
                                restart(&w, &path);
                            }
                        });
                        w.add_toast(toast);
                    }
                    Err(e) => {
                        u.button.set_sensitive(true);
                        if let Some(rel) = u.release.borrow().as_ref() {
                            u.button.set_label(&format!("Update to {}", rel.tag()));
                        }
                        w.error("Could Not Update", &e.to_string());
                    }
                }
            },
        );
    }
}

/// Start the new AppImage once this instance has quit (the app is single
/// instance, so a copy started now would only raise this window).
fn restart(win: &Win, appimage: &std::path::Path) {
    let mut cmd = std::process::Command::new("sh");
    // The path is an argument ($0), never part of the script.
    cmd.args(["-c", "sleep 1; exec \"$0\""]).arg(appimage);
    mousex_core::apply::unbundle(&mut cmd);
    match cmd.spawn() {
        Ok(_) => {
            if let Some(app) = win.window.application() {
                app.quit();
            }
        }
        Err(e) => win.error("Could Not Restart", &e.to_string()),
    }
}
