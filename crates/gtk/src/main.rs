//! `mousex-linux-gtk`: the GTK4 + libadwaita front end for mousex-core.
//!
//! The app is a face on the core library: listing, previews, conversion,
//! apply/reset, sync, remove, niri and doctor all call the same functions
//! as the CLI. Slow work (disk, decoding, gsettings) runs on worker threads
//! through `window::run_bg`; widgets are only touched on the main thread.

mod binder;
mod custom_ui;
mod detail;
mod doctor_page;
mod library;
mod preview;
mod update_ui;
mod window;

use adw::prelude::*;
use gtk::{gdk, glib};

/// Placeholder reverse-DNS id until the project has a public home.
/// Also the name of the .desktop file, the metainfo and the icon in
/// crates/gtk/data; packaging/set-app-id.sh changes all of them at once.
const APP_ID: &str = "io.github.Niko_Cloud.MousexLinux";

fn main() -> glib::ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_writer(std::io::stderr)
        .without_time()
        .init();

    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_startup(|_| {
        // Needs GTK running, so here and not before app.run(): the icon
        // installed under the app id (window lists, alt-tab, dialogs).
        gtk::Window::set_default_icon_name(APP_ID);
        adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
        let css = gtk::CssProvider::new();
        css.load_from_string(include_str!("../data/style.css"));
        if let Some(display) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &display,
                &css,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
    });
    app.connect_activate(|app| {
        // A second launch just raises the existing window.
        if let Some(w) = app.active_window() {
            w.present();
            return;
        }
        let win = window::Win::new(app);
        win.present();
        win.reload();
        // The window keeps `win` alive through its signal handlers' weak
        // refs only, so hold one strong ref for the window's lifetime.
        let keep = std::cell::RefCell::new(Some(win.clone()));
        win.window.connect_close_request(move |_| {
            keep.borrow_mut().take();
            glib::Propagation::Proceed
        });
    });
    app.set_accels_for_action("win.reload", &["<Control>r"]);
    app.run()
}
