//! The binder: every skin as a card with the same printed anatomy (art
//! window, name bar, type line, set number). The card you are wearing is
//! the foil. State changes restyle cards in place; the grid never re-sorts.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use mousex_core::actions::{self, Dirs, SyncResult};
use mousex_core::{Catalog, paths};

use crate::library::{CARD_CELL, Card, Library, Shelf};
use crate::preview::Anim;
use crate::window::{Win, run_bg};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Category {
    All,
    Workshop,
    Builtin,
    Installed,
    Custom,
}

impl Category {
    pub fn holds(self, card: &Card, lib: &Library) -> bool {
        match self {
            Category::All => true,
            Category::Workshop => card.shelf == Shelf::Workshop,
            Category::Builtin => card.shelf == Shelf::Builtin,
            Category::Installed => lib.installed(&card.id).is_some() || card.shelf == Shelf::Custom,
            Category::Custom => card.shelf == Shelf::Custom,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Category::All => "All Skins",
            Category::Workshop => "Workshop",
            Category::Builtin => "Built-in",
            Category::Installed => "Installed",
            Category::Custom => "Custom",
        }
    }
}

struct CardView {
    root: gtk::Box,
    status: gtk::Label,
    title_lc: String,
    id: String,
    visible_in: [bool; 5],
}

#[derive(Default)]
struct Filter {
    category: usize,
    text: String,
}

type OpenFn = Rc<RefCell<Option<Box<dyn Fn(usize)>>>>;

pub struct Binder {
    pub page: adw::NavigationPage,
    flow: gtk::FlowBox,
    stack: gtk::Stack,
    empty: adw::StatusPage,
    title: adw::WindowTitle,
    search: gtk::SearchEntry,
    search_bar: gtk::SearchBar,
    sync_btn: gtk::Button,
    get_btn: gtk::Button,
    /// Custom shelf only, in the header and on the empty shelf.
    add_btn: gtk::MenuButton,
    empty_add: gtk::MenuButton,
    /// Shown on the Custom shelf only: custom cursors stay personal.
    banner: adw::Banner,
    views: Rc<RefCell<Vec<CardView>>>,
    filter: Rc<RefCell<Filter>>,
    open: OpenFn,
    missing: RefCell<Option<String>>,
    loaded: std::cell::Cell<bool>,
}

impl Binder {
    pub fn new() -> Self {
        let flow = gtk::FlowBox::builder()
            .homogeneous(true)
            .selection_mode(gtk::SelectionMode::None)
            .activate_on_single_click(true)
            .min_children_per_line(1)
            .max_children_per_line(12)
            .column_spacing(14)
            .row_spacing(14)
            .valign(gtk::Align::Start)
            .css_classes(["binder-page"])
            .build();
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&flow)
            .build();
        let empty_add = crate::custom_ui::add_button();
        empty_add.set_halign(gtk::Align::Center);
        empty_add.add_css_class("pill");
        empty_add.add_css_class("suggested-action");
        empty_add.set_visible(false);
        let empty = adw::StatusPage::builder()
            .icon_name("input-mouse-symbolic")
            .child(&empty_add)
            .build();
        let stack = gtk::Stack::new();
        // A spinner until the library has loaded (titles may need the network).
        let spinner = adw::Spinner::builder()
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .css_classes(["loading-spinner"])
            .build();
        stack.add_named(&spinner, Some("loading"));
        stack.add_named(&scroller, Some("grid"));
        stack.add_named(&empty, Some("empty"));

        let title = adw::WindowTitle::new("All Skins", "");
        let header = adw::HeaderBar::builder().title_widget(&title).build();
        let search_btn = gtk::ToggleButton::builder()
            .icon_name("system-search-symbolic")
            .tooltip_text("Search")
            .build();
        let sync_btn = gtk::Button::builder()
            .label("Sync")
            .tooltip_text("Rebuild Skins Updated on the Workshop")
            .build();
        let get_btn = gtk::Button::builder()
            .label("Get Skins")
            .tooltip_text(
                "Open the Mouse X Workshop in Steam. Skins you subscribe to show up here.",
            )
            .build();
        header.pack_start(&search_btn);
        let add_btn = crate::custom_ui::add_button();
        add_btn.set_visible(false);
        header.pack_end(&sync_btn);
        header.pack_end(&get_btn);
        header.pack_end(&add_btn);

        let search = gtk::SearchEntry::builder()
            .placeholder_text("Search by name or Workshop id")
            .build();
        let search_bar = gtk::SearchBar::builder().child(&search).build();
        search_bar.connect_entry(&search);
        search_btn
            .bind_property("active", &search_bar, "search-mode-enabled")
            .bidirectional()
            .build();

        let banner = adw::Banner::builder()
            .title(
                "Custom cursors are for your own desktop only. To share a cursor, publish \
                 your own art through Mouse X on the Steam Workshop.",
            )
            .button_label("Open Workshop")
            .revealed(false)
            .build();

        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        view.add_top_bar(&search_bar);
        view.add_top_bar(&banner);
        view.set_content(Some(&stack));
        let page = adw::NavigationPage::builder()
            .title("Skins")
            .tag("binder")
            .child(&view)
            .build();

        let b = Binder {
            page,
            flow,
            stack,
            empty,
            title,
            search,
            search_bar,
            sync_btn,
            get_btn,
            add_btn,
            empty_add,
            banner,
            views: Rc::default(),
            filter: Rc::default(),
            open: Rc::default(),
            missing: RefCell::default(),
            loaded: std::cell::Cell::new(false),
        };
        b.wire();
        b
    }

    fn wire(&self) {
        let views = self.views.clone();
        let filter = self.filter.clone();
        self.flow.set_filter_func(move |child| {
            let f = filter.borrow();
            let views = views.borrow();
            let Some(v) = views.get(child.index() as usize) else {
                return false;
            };
            v.visible_in[f.category]
                && (f.text.is_empty() || v.title_lc.contains(&f.text) || v.id.contains(&f.text))
        });
        let open = self.open.clone();
        self.flow.connect_child_activated(move |_, child| {
            if let Some(cb) = open.borrow().as_ref() {
                cb(child.index() as usize);
            }
        });
    }

    pub fn connect_open(&self, f: impl Fn(usize) + 'static) {
        *self.open.borrow_mut() = Some(Box::new(f));
    }

    /// Search, Sync and Get Skins need the window (toasts, state refresh).
    pub fn connect_actions(&self, win: &Rc<Win>) {
        let weak = win.weak();
        self.search.connect_search_changed(move |e| {
            if let Some(w) = weak.upgrade() {
                w.binder.filter.borrow_mut().text = e.text().to_lowercase();
                w.binder.refilter();
            }
        });
        self.search_bar.set_key_capture_widget(Some(&win.window));

        let weak = win.weak();
        self.sync_btn.connect_clicked(move |btn| {
            let Some(w) = weak.upgrade() else { return };
            btn.set_sensitive(false);
            let weak = w.weak();
            let btn = btn.clone();
            run_bg(
                || -> anyhow::Result<Vec<(String, SyncResult)>> {
                    let mut c = Catalog::discover(&paths::home_dir()?)?;
                    c.load_titles(&paths::cache_dir()?, false);
                    Ok(actions::sync(&Dirs::from_env()?, &c)?
                        .into_iter()
                        .map(|(item, r)| (item.title, r))
                        .collect())
                },
                move |r| {
                    btn.set_sensitive(true);
                    let Some(w) = weak.upgrade() else { return };
                    match r {
                        Ok(results) => {
                            let failures: Vec<String> = results
                                .iter()
                                .filter_map(|(title, r)| match r {
                                    SyncResult::Failed(e) => Some(format!("{title}: {e}")),
                                    _ => None,
                                })
                                .collect();
                            let only: Vec<SyncResult> =
                                results.into_iter().map(|(_, r)| r).collect();
                            let toast = w.toast(&sync_summary(&only));
                            if !failures.is_empty() {
                                toast.set_button_label(Some("Details"));
                                let weak = w.weak();
                                toast.connect_button_clicked(move |_| {
                                    if let Some(w) = weak.upgrade() {
                                        w.notes_dialog(
                                            "Skins that could not be rebuilt",
                                            &failures,
                                        );
                                    }
                                });
                            }
                            w.refresh_state();
                        }
                        Err(e) => w.error("Sync failed", &e.to_string()),
                    }
                },
            );
        });

        let weak = win.weak();
        self.get_btn.connect_clicked(move |_| {
            if let Some(w) = weak.upgrade() {
                w.open_workshop();
            }
        });
        let weak = win.weak();
        self.banner.connect_button_clicked(move |_| {
            if let Some(w) = weak.upgrade() {
                w.open_workshop();
            }
        });
    }

    pub fn populate(&self, lib: &Library) {
        self.flow.remove_all();
        let mut views = Vec::with_capacity(lib.cards.len());
        for card in &lib.cards {
            let (root, status) = card_widget(card);
            self.flow.append(&root);
            if let Some(child) = root.parent() {
                child.add_css_class("sleeve");
                child.update_property(&[gtk::accessible::Property::Label(&card.title)]);
            }
            views.push(CardView {
                root,
                status,
                title_lc: card.title.to_lowercase(),
                id: card.id.to_lowercase(),
                visible_in: [false; 5],
            });
        }
        *self.views.borrow_mut() = views;
        *self.missing.borrow_mut() = lib.missing.clone();
        self.loaded.set(true);
        self.mark(lib);
    }

    /// Restyle cards for what is installed and applied.
    pub fn mark(&self, lib: &Library) {
        let applied = lib.applied_card().map(|c| c.id.clone());
        for (v, card) in self.views.borrow_mut().iter_mut().zip(&lib.cards) {
            for (i, cat) in [
                Category::All,
                Category::Workshop,
                Category::Builtin,
                Category::Installed,
                Category::Custom,
            ]
            .into_iter()
            .enumerate()
            {
                v.visible_in[i] = cat.holds(card, lib);
            }
            let wearing = applied.as_deref() == Some(card.id.as_str());
            if let Some(sleeve) = v.root.parent() {
                set_class(&sleeve, "foil", wearing);
            }
            let (text, class) = if wearing {
                ("Wearing", "status-foil")
            } else if card.shelf == Shelf::Void {
                ("Void", "status-void")
            } else if !card.convertible() {
                ("Can't convert", "status-dim")
            } else if card.shelf == Shelf::Custom {
                ("Personal", "status-plain")
            } else if lib.installed(&card.id).is_some() {
                ("Installed", "status-plain")
            } else {
                ("", "status-plain")
            };
            v.status.set_label(text);
            v.status
                .set_css_classes(&["status", class, "caption-heading"]);
        }
        self.refilter();
    }

    pub fn set_category(&self, c: Category) {
        self.filter.borrow_mut().category = c as usize;
        self.title.set_title(c.title());
        self.page.set_title(c.title());
        let custom = c == Category::Custom;
        self.banner.set_revealed(custom);
        // Sync and Get Skins are about Mouse X skins; Custom adds its own.
        self.add_btn.set_visible(custom);
        self.sync_btn.set_visible(!custom);
        self.get_btn.set_visible(!custom);
        self.refilter();
    }

    fn refilter(&self) {
        if !self.loaded.get() {
            return;
        }
        self.flow.invalidate_filter();
        let f = self.filter.borrow();
        let shown = self
            .views
            .borrow()
            .iter()
            .filter(|v| {
                v.visible_in[f.category]
                    && (f.text.is_empty() || v.title_lc.contains(&f.text) || v.id.contains(&f.text))
            })
            .count();
        self.title.set_subtitle(&match shown {
            1 => "1 skin".to_string(),
            n => format!("{n} skins"),
        });
        if shown > 0 {
            self.stack.set_visible_child_name("grid");
            return;
        }
        let custom_empty = f.category == Category::Custom as usize && f.text.is_empty();
        self.empty_add.set_visible(custom_empty);
        let (title, desc) = if custom_empty {
            (
                "No custom cursors yet".to_string(),
                "Add a Linux cursor theme you downloaded (a .tar.gz, .tar.xz or .zip, or its \
                 folder), or a folder of your own images named after the cursors \
                 (left_ptr.png, pointer.png, ...). It stays on this computer."
                    .to_string(),
            )
        } else if let Some(m) = self.missing.borrow().as_ref() {
            (
                "Mouse X not found".to_string(),
                format!("{m}\n\nInstall Mouse X through Steam; it does not need to be running."),
            )
        } else if !f.text.is_empty() {
            (
                "No matching skins".to_string(),
                "Try a different name or a Workshop id.".to_string(),
            )
        } else if f.category == Category::Installed as usize {
            (
                "Nothing installed yet".to_string(),
                "Open a card and apply it. Every skin you apply is kept here.".to_string(),
            )
        } else {
            (
                "No skins here yet".to_string(),
                "Subscribe to cursor skins on the Steam Workshop. They appear here once Steam \
                 has downloaded them."
                    .to_string(),
            )
        };
        self.empty.set_title(&title);
        self.empty.set_description(Some(&desc));
        self.stack.set_visible_child_name("empty");
    }
}

fn set_class(w: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on {
        w.add_css_class(class);
    } else {
        w.remove_css_class(class);
    }
}

fn card_widget(card: &Card) -> (gtk::Box, gtk::Label) {
    let art = gtk::Box::builder()
        .css_classes(["art"])
        .height_request(3 * CARD_CELL + 2 * 4 + 16)
        .build();
    if !card.sheet.is_empty() {
        // A 3x3 sheet like the Workshop preview images.
        let grid = gtk::Grid::builder()
            .row_spacing(4)
            .column_spacing(4)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .hexpand(true)
            .build();
        for (i, cell) in card.sheet.iter().enumerate() {
            let anim = Anim::new(CARD_CELL - 4);
            anim.image.set_size_request(CARD_CELL, CARD_CELL);
            anim.set(cell.as_deref());
            grid.attach(&anim.image, (i % 3) as i32, (i / 3) as i32, 1, 1);
        }
        art.append(&grid);
    } else {
        let label = if card.shelf == Shelf::Void {
            "VOID"
        } else {
            "NO PREVIEW"
        };
        art.append(
            &gtk::Label::builder()
                .label(label)
                .hexpand(true)
                .css_classes(["art-empty", "caption-heading"])
                .build(),
        );
    }

    let name = gtk::Label::builder()
        .label(&card.title)
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .max_width_chars(1)
        .css_classes(["card-name"])
        .build();
    let type_line = gtk::Label::builder()
        .label(card.type_line())
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .max_width_chars(1)
        .css_classes(["type-line"])
        .build();
    let status = gtk::Label::builder().xalign(0.0).build();
    let set_no = gtk::Label::builder()
        .label(card.set_number())
        .xalign(1.0)
        .hexpand(true)
        .css_classes(["set-number", "numeric"])
        .build();
    let base = gtk::Box::builder().css_classes(["base"]).build();
    base.append(&status);
    base.append(&set_no);

    let root = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .width_request(188)
        .tooltip_text(&card.title)
        .css_classes(["tcard"])
        .build();
    if card.shelf == Shelf::Void {
        root.add_css_class("void");
    }
    root.append(&art);
    root.append(&name);
    root.append(&type_line);
    root.append(&base);
    if let Some(p) = &card.problem {
        root.set_tooltip_text(Some(&format!("{}\n{p}", card.title)));
    }
    (root, status)
}

fn sync_summary(results: &[SyncResult]) -> String {
    if results.is_empty() {
        return "Nothing installed to sync".into();
    }
    let rebuilt = results
        .iter()
        .filter(|r| matches!(r, SyncResult::Rebuilt(_)))
        .count();
    let failed = results
        .iter()
        .filter(|r| matches!(r, SyncResult::Failed(_)))
        .count();
    match (rebuilt, failed) {
        (0, 0) => "Every installed skin is up to date".into(),
        (n, 0) => format!("Rebuilt {n} updated skin{}", if n == 1 { "" } else { "s" }),
        (n, f) => format!("Rebuilt {n}, {f} failed"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_summary_words() {
        assert_eq!(sync_summary(&[]), "Nothing installed to sync");
        assert_eq!(
            sync_summary(&[SyncResult::UpToDate]),
            "Every installed skin is up to date"
        );
        assert_eq!(
            sync_summary(&[SyncResult::Rebuilt(vec![]), SyncResult::UpToDate]),
            "Rebuilt 1 updated skin"
        );
        assert_eq!(
            sync_summary(&[SyncResult::Rebuilt(vec![]), SyncResult::Failed("x".into())]),
            "Rebuilt 1, 1 failed"
        );
    }
}
