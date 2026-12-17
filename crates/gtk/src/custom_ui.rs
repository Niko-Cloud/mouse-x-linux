//! Adding personal cursors from the Custom shelf: a downloaded theme
//! (archive), or a folder holding a theme or images to build one from.
//! The work runs in the background; the library reloads when it is done.

use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gtk::gio;
use mousex_core::{custom, paths};

use crate::window::{Win, run_bg};

/// The Add Cursor menu, shared by the header button and the empty shelf.
pub fn menu() -> gio::Menu {
    let menu = gio::Menu::new();
    menu.append(Some("From a Download…"), Some("win.custom-add-archive"));
    menu.append(Some("From a Folder…"), Some("win.custom-add-folder"));
    menu
}

pub fn add_button() -> gtk::MenuButton {
    gtk::MenuButton::builder()
        .label("Add Cursor")
        .menu_model(&menu())
        .tooltip_text("Add a cursor theme you downloaded, or build one from your own images")
        .build()
}

/// Ask for an archive (`folder == false`) or a folder, then add it.
pub fn choose(win: &Rc<Win>, folder: bool) {
    let dialog = gtk::FileDialog::builder().modal(true).build();
    let weak = win.weak();
    let done = move |r: Result<gio::File, gtk::glib::Error>| {
        let (Some(w), Ok(file)) = (weak.upgrade(), r) else {
            return;
        };
        if let Some(path) = file.path() {
            add(&w, path);
        }
    };
    if folder {
        dialog.set_title("Choose a Cursor Theme or Image Folder");
        dialog.select_folder(Some(&win.window), None::<&gio::Cancellable>, done);
    } else {
        dialog.set_title("Choose a Downloaded Cursor Theme");
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Cursor theme archives"));
        for p in [
            "*.tar.gz",
            "*.tgz",
            "*.tar.xz",
            "*.txz",
            "*.tar.bz2",
            "*.tbz2",
            "*.tbz",
            "*.tar",
            "*.zip",
        ] {
            filter.add_pattern(p);
        }
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        dialog.set_filters(Some(&filters));
        dialog.set_default_filter(Some(&filter));
        dialog.open(Some(&win.window), None::<&gio::Cancellable>, done);
    }
}

fn add(win: &Rc<Win>, path: PathBuf) {
    let weak = win.weak();
    run_bg(
        move || -> anyhow::Result<Vec<custom::Custom>> {
            Ok(custom::add(&paths::icons_dir()?, &path)?)
        },
        move |r| {
            let Some(w) = weak.upgrade() else { return };
            match r {
                Ok(added) => {
                    let text = match added.as_slice() {
                        [one] => format!("Added {}", one.title),
                        many => format!("Added {} cursor themes", many.len()),
                    };
                    w.toast(&text);
                    w.reload();
                }
                Err(e) => w.error("Could Not Add the Cursor", &e.to_string()),
            }
        },
    );
}
