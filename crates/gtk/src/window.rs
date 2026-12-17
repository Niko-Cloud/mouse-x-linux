//! The main window: a sidebar of shelves and Desktop Check, and a content
//! area holding the binder (with card pages pushed on top) and Desktop
//! Check. Owns the loaded `Library` and every cross-page action.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::{gio, glib};

use crate::binder::{Binder, Category};
use crate::library::{self, Library};
use crate::preview::Anim;
use crate::update_ui::Updater;
use crate::{detail, doctor_page};
use mousex_core::apply::{self, Desktop, Target};

/// What wear() did besides applying.
pub struct Worn {
    /// niri now hands this cursor to the apps it starts. Apps started
    /// earlier (and launchers that pass their own environment on, like a
    /// shell bar started at login) keep the old size until they restart.
    pub niri: bool,
    /// niri could not be updated; the rest of the desktop was.
    pub niri_error: Option<String>,
}

/// Blocking: wear an installed theme everywhere. On niri this also points
/// niri's own cursor setting at it, because niri hands that setting to the
/// X11 apps it starts (Steam). Take Off (apply::reset) undoes both, and
/// niri::enable backs config.kdl up before its one-line change.
pub fn wear(slug: &str, size: u32) -> anyhow::Result<Worn> {
    let t = Target::from_env()?;
    apply::apply(&t, &apply::System, Desktop::detect(), slug, size)?;
    let mut worn = Worn {
        niri: false,
        niri_error: None,
    };
    if let Some(n) = &t.niri {
        if n.enabled() {
            worn.niri = true; // apply() already updated mousex.kdl
        } else {
            match n.enable(&apply::System, slug, size) {
                Ok(_) => worn.niri = true,
                Err(e) => worn.niri_error = Some(e.to_string()),
            }
        }
    }
    Ok(worn)
}

/// False when MOUSEX_OFFLINE=1: no Workshop titles, no update check.
pub fn online() -> bool {
    std::env::var_os("MOUSEX_OFFLINE").is_none_or(|v| v != "1")
}

/// Run `work` on a worker thread and `done` back on the main thread.
pub fn run_bg<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(T) + 'static,
) {
    glib::spawn_future_local(async move {
        match gio::spawn_blocking(work).await {
            Ok(v) => done(v),
            Err(_) => tracing::error!("background task panicked"),
        }
    });
}

const SHELVES: [(Category, &str, &str); 5] = [
    (Category::All, "All Skins", "view-grid-symbolic"),
    (Category::Workshop, "Workshop", "folder-download-symbolic"),
    (Category::Builtin, "Built-in", "package-x-generic-symbolic"),
    (Category::Installed, "Installed", "folder-symbolic"),
    (Category::Custom, "Custom", "applications-graphics-symbolic"),
];

pub struct Win {
    pub window: adw::ApplicationWindow,
    toasts: adw::ToastOverlay,
    split: adw::NavigationSplitView,
    stack: gtk::Stack,
    pub nav: adw::NavigationView,
    pub binder: Binder,
    pub lib: RefCell<Option<Library>>,
    counts: Vec<gtk::Label>,
    doctor_dot: gtk::Image,
    wearing: Wearing,
    doctor: doctor_page::DoctorPage,
    sidebar: gtk::ListBox,
    updater: Rc<Updater>,
}

/// Sidebar footer: the cursor you are wearing, always visible.
struct Wearing {
    root: gtk::Button,
    anim: Anim,
    title: gtk::Label,
    size: gtk::Label,
}

impl Win {
    pub fn new(app: &adw::Application) -> Rc<Self> {
        let (sidebar, counts, doctor_dot) = sidebar_list();
        let wearing = wearing_footer();
        let updater = Updater::new();

        let side_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let side_scroll = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&sidebar)
            .build();
        side_box.append(&side_scroll);
        side_box.append(&updater.button);
        side_box.append(&wearing.root);
        let side_view = adw::ToolbarView::new();
        let side_header = adw::HeaderBar::new();
        let menu = gio::Menu::new();
        menu.append(Some("Reload Library"), Some("win.reload"));
        menu.append(Some("Check for Updates"), Some("win.check-updates"));
        menu.append(Some("About mousex-linux"), Some("win.about"));
        side_header.pack_end(
            &gtk::MenuButton::builder()
                .icon_name("open-menu-symbolic")
                .menu_model(&menu)
                .primary(true)
                .tooltip_text("Main Menu")
                .build(),
        );
        side_view.add_top_bar(&side_header);
        side_view.set_content(Some(&side_box));
        let side_page = adw::NavigationPage::builder()
            .title("mousex-linux")
            .child(&side_view)
            .build();

        let binder = Binder::new();
        let nav = adw::NavigationView::new();
        nav.add(&binder.page);
        let doctor = doctor_page::DoctorPage::new();
        let stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .transition_duration(120)
            .build();
        stack.add_named(&nav, Some("binder"));
        stack.add_named(&doctor.root, Some("doctor"));
        let content_page = adw::NavigationPage::builder()
            .title("Skins")
            .child(&stack)
            .build();

        let split = adw::NavigationSplitView::builder()
            .sidebar(&side_page)
            .content(&content_page)
            .min_sidebar_width(220.0)
            .max_sidebar_width(260.0)
            .build();
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&split));

        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("mousex-linux")
            .default_width(debug_width().unwrap_or(1120))
            .default_height(760)
            .width_request(360)
            .height_request(420)
            .content(&toasts)
            .build();
        if let Ok(cond) = adw::BreakpointCondition::parse("max-width: 640sp") {
            let bp = adw::Breakpoint::new(cond);
            bp.add_setter(&split, "collapsed", Some(&true.to_value()));
            window.add_breakpoint(bp);
        }

        let win = Rc::new(Win {
            window,
            toasts,
            split,
            stack,
            nav,
            binder,
            lib: RefCell::new(None),
            counts,
            doctor_dot,
            wearing,
            doctor,
            sidebar,
            updater,
        });
        win.connect();
        win
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.sidebar.connect_row_selected(move |_, row| {
            if let (Some(w), Some(row)) = (weak.upgrade(), row) {
                w.select_row(row.index());
            }
        });

        let weak = Rc::downgrade(self);
        self.binder.connect_open(move |i| {
            if let Some(w) = weak.upgrade() {
                w.open_card(i);
            }
        });
        let weak = Rc::downgrade(self);
        self.wearing.root.connect_clicked(move |_| {
            if let Some(w) = weak.upgrade() {
                w.open_wearing();
            }
        });
        self.binder.connect_actions(self);
        self.doctor.connect(self);

        // Back from Steam after subscribing: pick up new Workshop skins.
        // One stat() per focus change, a reload only when something changed.
        let weak = Rc::downgrade(self);
        self.window.connect_is_active_notify(move |win| {
            let Some(w) = weak.upgrade() else { return };
            let changed = win.is_active()
                && w.lib
                    .borrow()
                    .as_ref()
                    .is_some_and(|l| l.workshop_changed());
            if changed {
                w.reload();
            }
        });

        let actions = gio::SimpleActionGroup::new();
        let reload = gio::SimpleAction::new("reload", None);
        let weak = Rc::downgrade(self);
        reload.connect_activate(move |_, _| {
            if let Some(w) = weak.upgrade() {
                w.reload();
            }
        });
        let about = gio::SimpleAction::new("about", None);
        let weak = Rc::downgrade(self);
        about.connect_activate(move |_, _| {
            if let Some(w) = weak.upgrade() {
                about_dialog().present(Some(&w.window));
            }
        });
        let check = gio::SimpleAction::new("check-updates", None);
        let weak = Rc::downgrade(self);
        check.connect_activate(move |_, _| {
            if let Some(w) = weak.upgrade() {
                w.updater.check(&w, true);
            }
        });
        for (name, folder) in [("custom-add-archive", false), ("custom-add-folder", true)] {
            let add = gio::SimpleAction::new(name, None);
            let weak = Rc::downgrade(self);
            add.connect_activate(move |_, _| {
                if let Some(w) = weak.upgrade() {
                    crate::custom_ui::choose(&w, folder);
                }
            });
            actions.add_action(&add);
        }
        actions.add_action(&reload);
        actions.add_action(&check);
        actions.add_action(&about);
        self.window.insert_action_group("win", Some(&actions));

        self.updater.connect(self);
        // Once a day at most; quiet when offline or when GitHub is unreachable.
        self.updater.check(self, false);
    }

    pub fn weak(self: &Rc<Self>) -> Weak<Self> {
        Rc::downgrade(self)
    }

    pub fn present(&self) {
        self.window.present();
        if let Some(row) = self.sidebar.row_at_index(0) {
            self.sidebar.select_row(Some(&row));
        }
    }

    /// Load (or reload) the whole library in the background.
    pub fn reload(self: &Rc<Self>) {
        let weak = self.weak();
        let online = online();
        run_bg(
            move || library::load(online),
            move |lib| {
                if let Some(w) = weak.upgrade() {
                    w.show_library(lib);
                }
            },
        );
        self.doctor.refresh(self);
    }

    fn show_library(self: &Rc<Self>, lib: Library) {
        self.nav.pop_to_tag("binder");
        self.binder.populate(&lib);
        *self.lib.borrow_mut() = Some(lib);
        self.update_marks();
        self.doctor.refresh(self); // again, now that skin titles are known
        // Debug builds only: open a page at startup for headless screenshots
        // (MOUSEX_GTK_PAGE=card:<n> | doctor).
        if cfg!(debug_assertions)
            && let Ok(p) = std::env::var("MOUSEX_GTK_PAGE")
        {
            if std::env::var_os("MOUSEX_GTK_WIDTH").is_none() {
                self.window.maximize();
            }
            match p.split_once(':') {
                Some(("card", n)) => {
                    let (n, end) = n.split_once(':').unwrap_or((n, ""));
                    self.open_card(n.parse().unwrap_or(0));
                    if end == "end" {
                        let nav = self.nav.clone();
                        glib::timeout_add_local_once(
                            std::time::Duration::from_millis(2000),
                            move || {
                                scroll_to_end(&nav);
                            },
                        );
                    }
                }
                _ if p == "custom" => {
                    if let Some(row) = self.sidebar.row_at_index(4) {
                        self.sidebar.select_row(Some(&row));
                    }
                }
                _ if p == "doctor" => {
                    if let Some(row) = self.sidebar.row_at_index(SHELVES.len() as i32) {
                        self.sidebar.select_row(Some(&row));
                    }
                }
                _ => {}
            }
        }
    }

    /// Re-read state.json after an action and restyle everything that shows
    /// it, in place (nothing is re-sorted or rebuilt).
    pub fn refresh_state(self: &Rc<Self>) {
        if let Some(lib) = self.lib.borrow_mut().as_mut() {
            lib.reload_state();
        }
        self.update_marks();
        self.doctor.refresh(self);
    }

    fn update_marks(&self) {
        let lib = self.lib.borrow();
        let Some(lib) = lib.as_ref() else { return };
        self.binder.mark(lib);
        let count = |c: Category| lib.cards.iter().filter(|x| c.holds(x, lib)).count();
        for (label, (cat, _, _)) in self.counts.iter().zip(SHELVES) {
            label.set_label(&count(cat).to_string());
        }
        match (lib.applied(), lib.applied_card()) {
            (Some(a), Some(card)) => {
                self.wearing.anim.set(card.arrow.as_deref());
                self.wearing.title.set_label(&card.title);
                self.wearing
                    .size
                    .set_label(&format!("Wearing at {} px", a.size));
                self.wearing.root.set_visible(true);
            }
            _ => self.wearing.root.set_visible(false),
        }
    }

    pub fn doctor_refresh(self: &Rc<Self>) {
        self.doctor.refresh(self);
    }

    pub fn doctor_show(self: &Rc<Self>, checks: Result<Vec<mousex_core::doctor::Check>, String>) {
        let titles: std::collections::HashMap<String, String> = self
            .lib
            .borrow()
            .as_ref()
            .map(|l| {
                l.state
                    .installed
                    .iter()
                    .map(|i| (i.slug.clone(), i.title.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let alert = self.doctor.show(self, checks, &titles);
        self.doctor_dot.set_visible(alert.is_some());
        if let Some((icon, class)) = alert {
            self.doctor_dot.set_icon_name(Some(icon));
            self.doctor_dot.set_css_classes(&[class]);
        }
    }

    fn select_row(self: &Rc<Self>, index: i32) {
        match index {
            i if (i as usize) < SHELVES.len() => {
                self.nav.pop_to_tag("binder");
                self.binder.set_category(SHELVES[index as usize].0);
                self.stack.set_visible_child_name("binder");
            }
            _ => {
                self.stack.set_visible_child_name("doctor");
                self.doctor.refresh(self);
            }
        }
        self.split.set_show_content(true);
    }

    /// Open the card of the skin you are wearing (its page has Apply Again).
    pub fn open_wearing(self: &Rc<Self>) {
        let idx = self.lib.borrow().as_ref().and_then(|lib| {
            let c = lib.applied_card()?;
            lib.cards.iter().position(|x| x.id == c.id)
        });
        if let Some(i) = idx {
            self.open_card(i);
        }
    }

    pub fn open_card(self: &Rc<Self>, index: usize) {
        if self.stack.visible_child_name().as_deref() != Some("binder")
            && let Some(row) = self.sidebar.row_at_index(0)
        {
            self.sidebar.select_row(Some(&row));
        }
        if let Some(page) = detail::page(self, index) {
            self.nav.pop_to_tag("binder");
            self.nav.push(&page);
        }
        self.split.set_show_content(true);
    }

    /// Open the Mouse X Workshop in the Steam client (the web page if no
    /// Steam handler is registered). Subscribing happens there, under the
    /// user's own Steam account; new skins appear here on return.
    pub fn open_workshop(&self) {
        let window = self.window.clone();
        gtk::UriLauncher::new(&format!(
            "steam://url/SteamWorkshopPage/{}",
            mousex_core::steam::APP_ID
        ))
        .launch(Some(&self.window), None::<&gio::Cancellable>, move |r| {
            if r.is_err() {
                gtk::UriLauncher::new(&format!(
                    "https://steamcommunity.com/app/{}/workshop/",
                    mousex_core::steam::APP_ID
                ))
                .launch(Some(&window), None::<&gio::Cancellable>, |_| {});
            }
        });
    }

    pub fn add_toast(&self, toast: adw::Toast) {
        self.toasts.add_toast(toast);
    }

    pub fn toast(&self, title: &str) -> adw::Toast {
        let toast = adw::Toast::builder().title(title).timeout(4).build();
        self.toasts.add_toast(toast.clone());
        toast
    }

    /// Show an error that needs reading, with the core's own message.
    pub fn error(&self, heading: &str, err: &str) {
        let d = adw::AlertDialog::new(Some(heading), Some(err));
        d.add_response("close", "Close");
        d.present(Some(&self.window));
    }

    /// Notes from a conversion (skipped states, reactive events) in a dialog.
    pub fn notes_dialog(&self, heading: &str, notes: &[String]) {
        let d = adw::AlertDialog::new(Some(heading), None);
        let label = gtk::Label::builder()
            .label(notes.join("\n"))
            .wrap(true)
            .xalign(0.0)
            .selectable(true)
            .css_classes(["caption"])
            .build();
        d.set_extra_child(Some(&label));
        d.add_response("close", "Close");
        d.present(Some(&self.window));
    }
}

/// Debug builds only: start at a given width (MOUSEX_GTK_WIDTH) for
/// narrow-layout screenshots.
fn debug_width() -> Option<i32> {
    if !cfg!(debug_assertions) {
        return None;
    }
    std::env::var("MOUSEX_GTK_WIDTH").ok()?.parse().ok()
}

fn sidebar_list() -> (gtk::ListBox, Vec<gtk::Label>, gtk::Image) {
    let list = gtk::ListBox::builder()
        .css_classes(["navigation-sidebar"])
        .selection_mode(gtk::SelectionMode::Single)
        .build();
    let mut counts = Vec::new();
    for (_, title, icon) in SHELVES {
        let count = gtk::Label::builder()
            .css_classes(["count", "numeric"])
            .build();
        list.append(&row(icon, title, Some(&count)));
        counts.push(count);
    }
    let dot = gtk::Image::builder()
        .icon_name("dialog-warning-symbolic")
        .css_classes(["warning"])
        .visible(false)
        .build();
    let doctor = row("checkbox-checked-symbolic", "Desktop Check", Some(&dot));
    list.append(&doctor);
    (list, counts, dot)
}

fn row(icon: &str, title: &str, suffix: Option<&impl IsA<gtk::Widget>>) -> gtk::ListBoxRow {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    b.append(&gtk::Image::from_icon_name(icon));
    b.append(
        &gtk::Label::builder()
            .label(title)
            .xalign(0.0)
            .hexpand(true)
            .build(),
    );
    if let Some(s) = suffix {
        b.append(s);
    }
    gtk::ListBoxRow::builder().child(&b).build()
}

fn wearing_footer() -> Wearing {
    let anim = Anim::new(32);
    anim.image.set_size_request(40, 40);
    let foil = gtk::Box::builder()
        .css_classes(["wearing-art"])
        .valign(gtk::Align::Center)
        .build();
    foil.append(&anim.image);
    let title = gtk::Label::builder()
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["wearing-title"])
        .build();
    let size = gtk::Label::builder()
        .xalign(0.0)
        .css_classes(["caption", "numeric", "foil-text"])
        .build();
    let text = gtk::Box::new(gtk::Orientation::Vertical, 0);
    text.set_valign(gtk::Align::Center);
    text.append(&title);
    text.append(&size);
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    b.append(&foil);
    b.append(&text);
    let root = gtk::Button::builder()
        .child(&b)
        .css_classes(["flat", "wearing"])
        .tooltip_text("Open the skin you are wearing")
        .visible(false)
        .build();
    Wearing {
        root,
        anim,
        title,
        size,
    }
}

fn about_dialog() -> adw::AboutDialog {
    adw::AboutDialog::builder()
        .application_name("mousex-linux")
        .application_icon("input-mouse-symbolic")
        .version(env!("CARGO_PKG_VERSION"))
        .license_type(gtk::License::Gpl30)
        .comments(
            "Use the Mouse X cursor skins you own on Linux.\n\nUnofficial. Not affiliated with or \
             endorsed by CenterPoint Gaming. Skins belong to their authors and are converted for \
             your personal use only.",
        )
        .build()
}

/// Debug helper: scroll the visible page's scroller to the bottom.
fn scroll_to_end(nav: &adw::NavigationView) {
    fn find(w: &gtk::Widget) -> Option<gtk::ScrolledWindow> {
        if let Ok(sw) = w.clone().downcast::<gtk::ScrolledWindow>() {
            return Some(sw);
        }
        let mut child = w.first_child();
        while let Some(c) = child {
            if let Some(sw) = find(&c) {
                return Some(sw);
            }
            child = c.next_sibling();
        }
        None
    }
    if let Some(sw) = nav.visible_page().and_then(|p| find(p.upcast_ref())) {
        let adj = sw.vadjustment();
        adj.set_value(adj.upper());
    }
}
