//! A card taken out of the binder: every state animating, the options the
//! converter takes, and Apply. Numbers on the card back are tabular.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use adw::prelude::*;
use mousex_core::actions::{self, BuildRequest, Dirs};
use mousex_core::apply::{self, Applied, Desktop, Target};
use mousex_core::convert::{Options, SIZE_CHOICES, SPEED_CHOICES};
use mousex_core::render::SizedCursor;
use mousex_core::{PointerState, theme};

use crate::library::{self, Card, Shelf};
use crate::preview::Anim;
use crate::window::{Win, run_bg};

const HERO: i32 = 96;
const CHIP: i32 = 40;

type Previews = Rc<RefCell<Vec<(PointerState, Option<Arc<SizedCursor>>)>>>;

struct Ui {
    card: Card,
    hero: Anim,
    foil_frame: gtk::Box,
    status: gtk::Label,
    chips: gtk::FlowBox,
    previews: Previews,
    variant: Cell<usize>,
    size: adw::ComboRow,
    /// The sizes the Size row offers (a custom theme has only its own).
    sizes: Vec<u32>,
    scale: adw::SwitchRow,
    /// Shown once the previews show the skin is animated.
    speed: adw::ComboRow,
    /// The state chips' animations, to follow the Speed row.
    chip_anims: RefCell<Vec<Anim>>,
    apply: gtk::Button,
    take_off: gtk::Button,
    remove: gtk::Button,
    hotspot: gtk::Label,
    /// The page's own toasts, shown above the action bar so they never
    /// cover Apply.
    toasts: adw::ToastOverlay,
}

pub fn page(win: &Rc<Win>, index: usize) -> Option<adw::NavigationPage> {
    let card = win.lib.borrow().as_ref()?.cards.get(index)?.clone();
    // Start at the size in use, whichever skin is worn: switching skins
    // then keeps the size (and Steam needs no new login, see do_apply).
    let applied_size = win.lib.borrow().as_ref()?.applied().map(|a| a.size);

    let hero = Anim::new(HERO);
    let hero_box = gtk::Box::builder()
        .css_classes(["art", "art-hero"])
        .width_request(232)
        .height_request(232)
        .valign(gtk::Align::Start)
        .build();
    hero.image.set_hexpand(true);
    hero_box.append(&hero.image);
    // The foil is a frame around the art, the same material as the binder.
    let foil_frame = gtk::Box::builder()
        .css_classes(["foil-frame"])
        .valign(gtk::Align::Start)
        .halign(gtk::Align::Start)
        .build();
    foil_frame.append(&hero_box);

    let name = gtk::Label::builder()
        .label(&card.title)
        .xalign(0.0)
        .wrap(true)
        .css_classes(["title-1"])
        .build();
    let type_line = gtk::Label::builder()
        .label(card.type_line())
        .xalign(0.0)
        .wrap(true)
        .css_classes(["type-line"])
        .build();
    let status = gtk::Label::builder().xalign(0.0).build();
    let info = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .valign(gtk::Align::Center)
        .hexpand(true)
        .build();
    info.append(&name);
    if let Some(author) = card
        .skin
        .as_ref()
        .map(|s| s.author.trim())
        .filter(|a| !a.is_empty())
    {
        info.append(
            &gtk::Label::builder()
                .label(format!("by {author}"))
                .xalign(0.0)
                .css_classes(["dim-label"])
                .build(),
        );
    }
    info.append(&type_line);
    info.append(&status);

    // Wraps the info under the art when the window is narrow.
    let hero_row = adw::WrapBox::builder()
        .child_spacing(28)
        .line_spacing(20)
        .css_classes(["hero"])
        .build();
    info.set_width_request(220);
    hero_row.append(&foil_frame);
    hero_row.append(&info);

    let body = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(32)
        .margin_top(28)
        .margin_bottom(32)
        .margin_start(24)
        .margin_end(24)
        .build();
    body.append(&hero_row);
    // Options sit right under the art: Apply uses them, so they stay in view.
    let mut options_anchor: Option<gtk::Widget> = Some(hero_row.clone().upcast());
    if card.custom.is_some() {
        let note = gtk::Label::builder()
            .label(
                "A personal cursor: it stays on this computer, and Sync leaves it alone. Only \
                 publish cursors made from your own art, through Mouse X on the Steam Workshop.",
            )
            .wrap(true)
            .xalign(0.0)
            .css_classes(["dim-label"])
            .build();
        body.append(&note);
        options_anchor = Some(note.upcast());
    } else if let Some(why) = problem_text(&card) {
        options_anchor = None;
        body.append(
            &gtk::Label::builder()
                .label(why)
                .wrap(true)
                .xalign(0.0)
                .css_classes(["problem"])
                .build(),
        );
    }

    let chips = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::Single)
        .homogeneous(true)
        .min_children_per_line(3)
        .max_children_per_line(8)
        .column_spacing(8)
        .row_spacing(8)
        .css_classes(["state-strip"])
        .build();
    if card.skin.is_some() || card.custom.is_some() {
        let states = gtk::Box::new(gtk::Orientation::Vertical, 12);
        states.append(
            &gtk::Label::builder()
                .label("States")
                .xalign(0.0)
                .css_classes(["heading"])
                .build(),
        );
        states.append(&chips);
        body.append(&states);
    }

    // Options
    let options = adw::PreferencesGroup::builder().title("Options").build();
    let variant_names: Vec<String> = card
        .skin
        .as_ref()
        .map(|s| s.variants.iter().map(|v| v.name.clone()).collect())
        .unwrap_or_default();
    let variant_row = (variant_names.len() > 1).then(|| {
        let names: Vec<&str> = variant_names.iter().map(String::as_str).collect();
        adw::ComboRow::builder()
            .title("Variant")
            .model(&gtk::StringList::new(&names))
            .build()
    });
    if let Some(r) = &variant_row {
        options.add(r);
    }
    let sizes: Vec<u32> = match &card.custom {
        Some(c) => c.sizes.clone(),
        None => SIZE_CHOICES.to_vec(),
    };
    let size_labels: Vec<String> = sizes.iter().map(|s| format!("{s} px")).collect();
    let size_strs: Vec<&str> = size_labels.iter().map(String::as_str).collect();
    let size = adw::ComboRow::builder()
        .title("Size")
        .subtitle(if card.custom.is_some() {
            "The sizes this theme was made in"
        } else {
            "Character skins often look better at 64 px or more"
        })
        .model(&gtk::StringList::new(&size_strs))
        .selected(
            applied_size
                .and_then(|s| sizes.iter().position(|&x| x == s))
                // Otherwise the size closest to the usual 24 px (a custom
                // theme may start at 12 or 16).
                .or_else(|| (0..sizes.len()).min_by_key(|&i| sizes[i].abs_diff(24)))
                .unwrap_or(0) as u32,
        )
        .build();
    options.add(&size);
    let scale = adw::SwitchRow::builder()
        .title("Use the Skin's Own Scale")
        .subtitle("Some skins ask to be drawn larger than the size you pick")
        .build();
    if card.custom.is_none() {
        options.add(&scale);
    }
    let speed_labels: Vec<String> = SPEED_CHOICES.iter().map(|&s| speed_label(s)).collect();
    let speed_strs: Vec<&str> = speed_labels.iter().map(String::as_str).collect();
    // Start at the speed this skin was last built with.
    let built_speed = win
        .lib
        .borrow()
        .as_ref()
        .and_then(|l| l.installed(&card.id).map(|i| i.speed))
        .unwrap_or(1.0);
    let speed = adw::ComboRow::builder()
        .title("Animation Speed")
        .subtitle("Slow down a busy animation")
        .model(&gtk::StringList::new(&speed_strs))
        .selected(
            (0..SPEED_CHOICES.len())
                .min_by(|&a, &b| {
                    (SPEED_CHOICES[a] - built_speed)
                        .abs()
                        .total_cmp(&(SPEED_CHOICES[b] - built_speed).abs())
                })
                .unwrap_or(0) as u32,
        )
        .visible(false)
        .build();
    if card.custom.is_none() {
        options.add(&speed);
    }
    if card.convertible() {
        body.insert_child_after(&options, options_anchor.as_ref());
    }

    // Card back
    let back = adw::PreferencesGroup::builder().title("Card Back").build();
    let hotspot = gtk::Label::builder()
        .css_classes(["fact", "numeric"])
        .selectable(true)
        .build();
    let hotspot_row = adw::ActionRow::builder()
        .title("Hotspot")
        .subtitle("Across and down, from the top left")
        .build();
    hotspot_row.add_suffix(&hotspot);
    back.add(&hotspot_row);
    fact(&back, "Set number", &card.set_number());
    if let Some(c) = &card.custom {
        let list: Vec<String> = c.sizes.iter().map(u32::to_string).collect();
        fact(&back, "Sizes", &format!("{} px", list.join(", ")));
        if let Some(a) = &card.arrow
            && a.frames.len() > 1
        {
            fact(&back, "Arrow frames", &a.frames.len().to_string());
        }
        back.add(
            &adw::ActionRow::builder()
                .title("Folder")
                .subtitle(c.dir.display().to_string())
                .subtitle_selectable(true)
                .build(),
        );
    }
    if let Some(skin) = &card.skin {
        let states = skin.variants.first().map_or(0, |v| v.pointers.len());
        fact(&back, "States", &format!("{states} of 16"));
        fact(&back, "Variants", &skin.variants.len().to_string());
        if let Some(a) = &card.arrow {
            fact(&back, "Arrow frames", &a.frames.len().to_string());
            let total: u32 = a.frames.iter().map(|f| f.delay_ms).sum();
            if a.frames.len() > 1 {
                fact(&back, "Loop length", &format!("{total} ms"));
            }
        }
        fact(
            &back,
            "Scaling",
            if skin.anti_aliasing {
                "Smooth"
            } else {
                "Pixel art, kept crisp"
            },
        );
        if skin.locked {
            fact(&back, "Remixing", "Not allowed by the author");
        }
        let desc = skin.description.trim();
        if !desc.is_empty() {
            back.add(
                &adw::ActionRow::builder()
                    .title("Description")
                    .subtitle(desc)
                    .subtitle_selectable(true)
                    .build(),
            );
        }
    }
    body.append(&back);

    // Actions, always visible at the bottom.
    let apply_btn = gtk::Button::builder()
        .label("Apply")
        .css_classes(["pill", "suggested-action"])
        .sensitive(card.convertible())
        .build();
    let take_off_btn = gtk::Button::builder()
        .label("Take Off")
        .tooltip_text("Go back to the cursor you had before mousex-linux")
        .css_classes(["pill"])
        .visible(false)
        .build();
    let remove_btn = gtk::Button::builder()
        .label("Remove Theme")
        .css_classes(["pill", "destructive-action"])
        .visible(false)
        .build();
    let actions_box = gtk::Box::builder()
        .spacing(12)
        .halign(gtk::Align::Center)
        .margin_top(12)
        .margin_bottom(12)
        .build();
    actions_box.append(&remove_btn);
    actions_box.append(&take_off_btn);
    actions_box.append(&apply_btn);

    let clamp = adw::Clamp::builder().maximum_size(780).child(&body).build();
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&clamp)
        .build();
    let header = adw::HeaderBar::builder()
        .title_widget(&adw::WindowTitle::new(&card.title, &card.set_number()))
        .build();
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&scroller));
    view.set_content(Some(&toasts));
    if card.shelf != Shelf::Void {
        view.add_bottom_bar(&actions_box);
    } else {
        body.append(&actions_box);
    }
    let page = adw::NavigationPage::builder()
        .title(&card.title)
        .child(&view)
        .build();

    let ui = Rc::new(Ui {
        card,
        hero,
        foil_frame,
        status,
        chips,
        previews: Rc::default(),
        variant: Cell::new(0),
        size,
        sizes,
        scale,
        speed,
        chip_anims: RefCell::default(),
        apply: apply_btn,
        take_off: take_off_btn,
        remove: remove_btn,
        hotspot,
        toasts,
    });
    wire(win, &ui, variant_row.as_ref());
    ui.sync(win);
    ui.load_previews();
    Some(page)
}

/// A card-back row. Numbers and ids are set in tabular mono; words are not.
fn fact(group: &adw::PreferencesGroup, title: &str, value: &str) -> gtk::Label {
    let numeric = value.is_empty() || value.starts_with(|c: char| c.is_ascii_digit() || c == '#');
    let label = gtk::Label::builder()
        .label(value)
        .css_classes(if numeric {
            ["fact", "numeric"]
        } else {
            ["fact-text", "dim-label"]
        })
        .selectable(true)
        .build();
    let row = adw::ActionRow::builder().title(title).build();
    row.add_suffix(&label);
    group.add(&row);
    label
}

fn problem_text(card: &Card) -> Option<&'static str> {
    if card.shelf == Shelf::Void {
        return Some(
            "Steam no longer has this skin (unsubscribed?). Its installed theme keeps working \
             until you remove it.",
        );
    }
    if card.skin.is_some() && card.arrow.is_none() {
        return Some(
            "This skin is procedural: Mouse X draws it with code while it runs, so there are no \
             images to convert.",
        );
    }
    if card.skin.is_none() {
        return Some("This skin file could not be read. Steam may still be downloading it.");
    }
    None
}

fn wire(win: &Rc<Win>, ui: &Rc<Ui>, variant_row: Option<&adw::ComboRow>) {
    let u = ui.clone();
    ui.chips.connect_selected_children_changed(move |flow| {
        if let Some(child) = flow.selected_children().first() {
            u.show_state(child.index() as usize);
        }
    });
    if let Some(row) = variant_row {
        let u = ui.clone();
        row.connect_selected_notify(move |r| {
            u.variant.set(r.selected() as usize);
            u.load_previews();
        });
    }
    let (u, weak) = (ui.clone(), win.weak());
    ui.size.connect_selected_notify(move |_| {
        if let Some(w) = weak.upgrade() {
            u.sync(&w);
        }
    });
    let u = ui.clone();
    ui.speed.connect_selected_notify(move |_| u.follow_speed());
    let (u, weak) = (ui.clone(), win.weak());
    ui.apply.connect_clicked(move |_| {
        if let Some(w) = weak.upgrade() {
            u.do_apply(&w);
        }
    });
    let (u, weak) = (ui.clone(), win.weak());
    ui.take_off.connect_clicked(move |_| {
        if let Some(w) = weak.upgrade() {
            u.take_off(&w);
        }
    });
    let (u, weak) = (ui.clone(), win.weak());
    ui.remove.connect_clicked(move |_| {
        if let Some(w) = weak.upgrade() {
            u.confirm_remove(&w);
        }
    });
}

fn speed_label(speed: f32) -> String {
    if speed == 1.0 {
        "Normal".into()
    } else {
        format!("{speed}\u{d7}")
    }
}

impl Ui {
    fn selected_speed(&self) -> f32 {
        SPEED_CHOICES
            .get(self.speed.selected() as usize)
            .copied()
            .unwrap_or(1.0)
    }

    /// Play every preview at the chosen speed.
    fn follow_speed(&self) {
        let speed = self.selected_speed();
        self.hero.set_speed(speed);
        for a in self.chip_anims.borrow().iter() {
            a.set_speed(speed);
        }
    }

    fn selected_size(&self) -> u32 {
        self.sizes
            .get(self.size.selected() as usize)
            .copied()
            .unwrap_or(24)
    }

    /// Status line, foil and buttons from the current state.
    fn sync(&self, win: &Win) {
        let lib = win.lib.borrow();
        let Some(lib) = lib.as_ref() else { return };
        let installed = lib.installed(&self.card.id);
        let applied = lib
            .applied()
            .filter(|_| lib.applied_card().is_some_and(|c| c.id == self.card.id));
        let (text, class) = match (applied, installed) {
            (Some(a), _) => (format!("Wearing at {} px", a.size), "status-foil"),
            (None, _) if self.card.custom.is_some() => {
                ("Personal, not in use".to_string(), "status-plain")
            }
            (None, Some(_)) => ("Installed, not in use".to_string(), "status-plain"),
            (None, None) => ("Not installed yet".to_string(), "status-dim"),
        };
        self.status.set_label(&text);
        self.status
            .set_css_classes(&["status", class, "caption-heading"]);
        if applied.is_some() {
            self.foil_frame.add_css_class("foil");
        } else {
            self.foil_frame.remove_css_class("foil");
        }
        let same = applied.is_some_and(|a| a.size == self.selected_size());
        self.apply
            .set_label(if same { "Apply Again" } else { "Apply" });
        self.remove
            .set_visible((installed.is_some() || self.card.custom.is_some()) && applied.is_none());
        self.take_off.set_visible(applied.is_some());
    }

    fn load_previews(self: &Rc<Self>) {
        if let Some(c) = self.card.custom.clone() {
            let u = self.clone();
            run_bg(
                move || library::custom_previews(&c, (HERO * 2) as u32),
                move |list| u.show_previews(list),
            );
            return;
        }
        let Some(skin) = self.card.skin.clone() else {
            self.hero.set(self.card.arrow.as_deref());
            return;
        };
        let variant = self.variant.get();
        let u = self.clone();
        run_bg(
            move || library::state_previews(&skin, variant, (HERO * 2) as u32),
            move |list| u.show_previews(list),
        );
    }

    fn show_previews(&self, list: Vec<(PointerState, Result<SizedCursor, String>)>) {
        self.chips.remove_all();
        let mut previews = Vec::with_capacity(list.len());
        let mut anims = Vec::with_capacity(list.len());
        for (state, r) in list {
            let cursor = r.ok().map(Arc::new);
            let anim = Anim::new(CHIP);
            anim.set(cursor.as_deref());
            anims.push(anim.clone());
            let chip = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .spacing(6)
                .css_classes(["state-chip"])
                .build();
            let art = gtk::Box::builder()
                .css_classes(["chip-art"])
                .height_request(56)
                .build();
            anim.image.set_hexpand(true);
            if cursor.is_some() {
                art.append(&anim.image);
            } else {
                art.append(
                    &gtk::Image::builder()
                        .icon_name("dialog-warning-symbolic")
                        .hexpand(true)
                        .css_classes(["dim-label"])
                        .tooltip_text("This state can't be converted")
                        .build(),
                );
            }
            chip.append(&art);
            chip.append(
                &gtk::Label::builder()
                    .label(theme::file_name(state))
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .css_classes(["chip-name", "numeric"])
                    .build(),
            );
            self.chips.append(&chip);
            if let Some(child) = chip.parent() {
                child.update_property(&[gtk::accessible::Property::Label(theme::file_name(state))]);
            }
            previews.push((state, cursor));
        }
        self.speed.set_visible(
            self.card.custom.is_none()
                && previews
                    .iter()
                    .any(|(_, c)| c.as_ref().is_some_and(|c| c.frames.len() > 1)),
        );
        *self.previews.borrow_mut() = previews;
        *self.chip_anims.borrow_mut() = anims;
        self.follow_speed();
        if let Some(first) = self.chips.child_at_index(0) {
            self.chips.select_child(&first);
        }
        self.show_state(0);
    }

    fn show_state(&self, i: usize) {
        let previews = self.previews.borrow();
        let Some((_, cursor)) = previews.get(i) else {
            return;
        };
        self.hero.set(cursor.as_deref());
        // As a share of the image, so it reads the same at every size.
        self.hotspot
            .set_label(&cursor.as_ref().map_or_else(String::new, |c| {
                let pct = |v: u32, of: u32| (v as f32 * 100.0 / of.max(1) as f32).round();
                format!(
                    "{}% across, {}% down",
                    pct(c.xhot, c.width),
                    pct(c.yhot, c.height)
                )
            }));
    }

    fn do_apply(self: &Rc<Self>, win: &Rc<Win>) {
        let size = self.selected_size();
        // A custom theme is already a finished theme: nothing to build.
        let source = match (&self.card.entry, &self.card.custom) {
            (_, Some(c)) => Err(c.slug.clone()),
            (Some(e), None) => Ok(e.clone()),
            (None, None) => return,
        };
        let req = BuildRequest {
            variant: Some(self.variant.get().to_string()),
            options: Options {
                respect_skin_scale: self.scale.is_active(),
                speed: self.selected_speed(),
                ..Options::default()
            }
            .with_size(size),
        };
        let before = win.lib.borrow().as_ref().and_then(|l| l.applied().cloned());
        self.apply.set_sensitive(false);
        let (u, weak) = (self.clone(), win.weak());
        run_bg(
            move || -> anyhow::Result<(Vec<String>, crate::window::Worn)> {
                match source {
                    Ok(entry) => {
                        let report = actions::build(&Dirs::from_env()?, &entry, &req)?;
                        let worn = crate::window::wear(&report.installed.slug, size)?;
                        Ok((report.notes, worn))
                    }
                    Err(slug) => Ok((Vec::new(), crate::window::wear(&slug, size)?)),
                }
            },
            move |r| {
                u.apply.set_sensitive(true);
                let Some(w) = weak.upgrade() else { return };
                match r {
                    // The status line already says "Wearing at N px", so a
                    // toast only appears when there is more to tell.
                    Ok((notes, worn)) => {
                        w.refresh_state();
                        u.sync(&w);
                        // What Steam (X11, started from a launcher) needs:
                        // its size comes from the launcher's login-time
                        // XCURSOR_SIZE, its shape from GSettings and
                        // ~/.icons/default, which update right away.
                        let size_changed = before.as_ref().is_none_or(|a| a.size != size);
                        let skin_changed = {
                            let lib = w.lib.borrow();
                            let now = lib.as_ref().and_then(|l| l.applied()).map(|a| &a.slug);
                            now != before.as_ref().map(|a| &a.slug)
                        };
                        if let Some(e) = worn.niri_error {
                            u.toast_details(
                                &w,
                                "Applied, but niri could not be updated",
                                "niri",
                                vec![e],
                            );
                        } else if worn.niri && size_changed {
                            u.toast("New size: log out and back in so Steam uses it too");
                        } else if worn.niri && skin_changed {
                            u.toast("Restart Steam to see the new skin there too");
                        } else if !notes.is_empty() {
                            u.toast_details(&w, "Applied with notes", "Conversion notes", notes);
                        }
                    }
                    Err(e) => w.error("Could not apply this skin", &e.to_string()),
                }
            },
        );
    }

    fn toast(&self, title: &str) -> adw::Toast {
        let toast = adw::Toast::builder().title(title).timeout(4).build();
        self.toasts.add_toast(toast.clone());
        toast
    }

    fn toast_details(&self, win: &Rc<Win>, title: &str, heading: &str, notes: Vec<String>) {
        let toast = self.toast(title);
        toast.set_button_label(Some("Details"));
        let (weak, heading) = (win.weak(), heading.to_string());
        toast.connect_button_clicked(move |_| {
            if let Some(w) = weak.upgrade() {
                w.notes_dialog(&heading, &notes);
            }
        });
    }

    /// Go back to the cursor from before mousex-linux, niri included,
    /// with Undo on the toast.
    fn take_off(self: &Rc<Self>, win: &Rc<Win>) {
        let undo = win.lib.borrow().as_ref().and_then(|l| l.applied().cloned());
        self.take_off.set_sensitive(false);
        let (u, weak) = (self.clone(), win.weak());
        run_bg(
            || -> anyhow::Result<Vec<String>> {
                Ok(apply::reset(
                    &Target::from_env()?,
                    &apply::System,
                    Desktop::detect(),
                )?)
            },
            move |r| {
                u.take_off.set_sensitive(true);
                let Some(w) = weak.upgrade() else { return };
                match r {
                    Ok(_) => {
                        w.refresh_state();
                        u.sync(&w);
                        let toast = u.toast("Your previous cursor is back");
                        if let Some(a) = undo {
                            toast.set_button_label(Some("Undo"));
                            let (u, weak) = (u.clone(), w.weak());
                            toast.connect_button_clicked(move |_| {
                                if let Some(w) = weak.upgrade() {
                                    u.wear_again(&w, a.clone());
                                }
                            });
                        }
                    }
                    Err(e) => w.error("Could not take off the cursor", &e.to_string()),
                }
            },
        );
    }

    /// Undo for Take Off: wear the theme that was on, as it was.
    fn wear_again(self: &Rc<Self>, win: &Rc<Win>, a: Applied) {
        let (u, weak) = (self.clone(), win.weak());
        run_bg(
            move || crate::window::wear(&a.slug, a.size),
            move |r| {
                let Some(w) = weak.upgrade() else { return };
                match r {
                    Ok(_) => {
                        w.refresh_state();
                        u.sync(&w);
                    }
                    Err(e) => w.error("Could not put the cursor back", &e.to_string()),
                }
            },
        );
    }

    fn confirm_remove(self: &Rc<Self>, win: &Rc<Win>) {
        if let Some(c) = &self.card.custom {
            return confirm_remove_custom(win, c.slug.clone(), c.title.clone());
        }
        let slug = {
            let lib = win.lib.borrow();
            match lib.as_ref().and_then(|l| l.installed(&self.card.id)) {
                Some(i) => i.slug.clone(),
                None => return,
            }
        };
        let d = adw::AlertDialog::new(
            Some("Remove this theme?"),
            Some(&format!(
                "Deletes the installed theme {slug}. The skin stays in your library, so you can \
                 apply it again at any time."
            )),
        );
        d.add_responses(&[("cancel", "Cancel"), ("remove", "Remove")]);
        d.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
        d.set_default_response(Some("cancel"));
        d.set_close_response("cancel");
        let (u, weak) = (self.clone(), win.weak());
        d.connect_response(Some("remove"), move |_, _| {
            let slug = slug.clone();
            let (u, weak) = (u.clone(), weak.clone());
            run_bg(
                move || -> anyhow::Result<Vec<String>> {
                    Ok(actions::remove(&Dirs::from_env()?, Some(&slug))?)
                },
                move |r| {
                    let Some(w) = weak.upgrade() else { return };
                    match r {
                        Ok(_) => {
                            let text = format!("Removed {}", u.card.title);
                            w.refresh_state();
                            // A void card's page closes, so its toast goes
                            // to the window instead.
                            if u.card.shelf == Shelf::Void {
                                w.nav.pop();
                                w.toast(&text);
                            } else {
                                u.sync(&w);
                                u.toast(&text);
                            }
                        }
                        Err(e) => w.error("Could not remove the theme", &e.to_string()),
                    }
                },
            );
        });
        d.present(Some(&win.window));
    }
}

/// A personal theme is not rebuilt from anything, so removing it deletes
/// it for good: ask first, then close its page and reload the shelf.
fn confirm_remove_custom(win: &Rc<Win>, slug: String, title: String) {
    let d = adw::AlertDialog::new(
        Some("Remove this cursor?"),
        Some(&format!(
            "Deletes {title} from this computer. To have it back, add it again from its \
             download or folder."
        )),
    );
    d.add_responses(&[("cancel", "Cancel"), ("remove", "Remove")]);
    d.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
    d.set_default_response(Some("cancel"));
    d.set_close_response("cancel");
    let weak = win.weak();
    d.connect_response(Some("remove"), move |_, _| {
        let (slug, title, weak) = (slug.clone(), title.clone(), weak.clone());
        run_bg(
            move || -> anyhow::Result<()> {
                Ok(mousex_core::custom::remove(
                    &mousex_core::paths::icons_dir()?,
                    &slug,
                )?)
            },
            move |r| {
                let Some(w) = weak.upgrade() else { return };
                match r {
                    Ok(()) => {
                        w.toast(&format!("Removed {title}"));
                        w.reload();
                    }
                    Err(e) => w.error("Could not remove the cursor", &e.to_string()),
                }
            },
        );
    });
    d.present(Some(&win.window));
}
