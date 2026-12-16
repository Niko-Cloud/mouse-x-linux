//! Everything the window shows, loaded off the main thread in one go.
//!
//! A `Card` is one skin as the binder shows it: its catalog entry, parsed
//! skin, an Arrow preview and what is installed or applied. Themes that are
//! installed but whose skin is gone (unsubscribed) become "void" cards so
//! they can still be removed. Personal themes in the icons folder
//! (`mousex-custom-*`) become "custom" cards.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use mousex_core::apply::Applied;
use mousex_core::catalog::{Entry, SkinId};
use mousex_core::custom::{self, Custom};
use mousex_core::render::SizedCursor;
use mousex_core::state::{Installed, State};
use mousex_core::{Catalog, PointerData, PointerState, Skin, convert, paths, theme};
use rayon::prelude::*;

/// Previews are rendered at twice the size they are shown at, so they stay
/// sharp on HiDPI screens.
pub const CARD_CELL: i32 = 44;

/// The card art is a 3x3 sheet of these states, in the order Workshop
/// preview images use: pointer, crosshair, wait; text, move, hand;
/// not-allowed, help, progress.
pub const SHEET: [PointerState; 9] = [
    PointerState::Arrow,
    PointerState::Cross,
    PointerState::Wait,
    PointerState::IBeam,
    PointerState::SizeAll,
    PointerState::PointingHand,
    PointerState::Forbidden,
    PointerState::WhatsThis,
    PointerState::Busy,
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shelf {
    Workshop,
    Builtin,
    /// Installed theme whose source skin is no longer available.
    Void,
    /// A personal theme the user made (mousex-custom-*): own desktop only.
    Custom,
}

#[derive(Clone)]
pub struct Card {
    pub id: String,
    pub title: String,
    pub shelf: Shelf,
    pub entry: Option<Entry>,
    pub skin: Option<Arc<Skin>>,
    pub arrow: Option<Arc<SizedCursor>>,
    /// The 3x3 sheet (see SHEET). The Arrow keeps every frame and animates;
    /// the others keep their first frame only, to keep memory low.
    pub sheet: Vec<Option<Arc<SizedCursor>>>,
    /// Why the skin or its preview could not be loaded.
    pub problem: Option<String>,
    /// Set for Shelf::Custom cards: the ready-made theme.
    pub custom: Option<Custom>,
}

impl Card {
    /// Short catalog number printed on the card base.
    pub fn set_number(&self) -> String {
        match self.shelf {
            Shelf::Builtin => "BUILT-IN".into(),
            Shelf::Custom => "CUSTOM".into(),
            _ => format!("#{}", self.id),
        }
    }

    /// One line describing what the skin is made of.
    pub fn type_line(&self) -> String {
        let frames = self.arrow.as_ref().map_or(0, |a| a.frames.len());
        if self.custom.is_some() {
            return if frames > 1 {
                format!("Personal theme · {frames} frames")
            } else {
                "Personal theme".into()
            };
        }
        let Some(skin) = &self.skin else {
            return match self.shelf {
                Shelf::Void => "Source skin is gone".into(),
                _ => "Could not be read".into(),
            };
        };
        let Some(v) = skin.variants.first() else {
            return "Empty skin".into();
        };
        let kind = v
            .pointers
            .get(&PointerState::Arrow)
            .or_else(|| v.pointers.values().next())
            .map(|p| match &p.data {
                PointerData::Image(_) => "Still image",
                PointerData::Gif(_) => "Animated GIF",
                PointerData::Avif(_) => "Animated AVIF",
                PointerData::Svg(_) => "Vector SVG",
                PointerData::Composite(_) => "Layered",
                PointerData::Reactive(_) => "Reactive, idle only",
                PointerData::Procedural => "Procedural",
                PointerData::Invalid => "Unknown type",
            })
            .unwrap_or("Empty");
        let states = v.pointers.len();
        if frames > 1 {
            format!("{kind} · {frames} frames · {states} states")
        } else {
            format!("{kind} · {states} states")
        }
    }

    /// Can be applied: a readable skin with images (procedural skins are
    /// drawn by code inside Mouse X), or a custom theme.
    pub fn convertible(&self) -> bool {
        (self.entry.is_some() || self.custom.is_some()) && self.arrow.is_some()
    }
}

pub struct Library {
    pub cards: Vec<Card>,
    pub state: State,
    /// Set when Steam or Mouse X could not be found.
    pub missing: Option<String>,
    /// The Workshop download folder and its modified time when loaded.
    /// Steam adds or removes a folder in it on (un)subscribe.
    pub workshop: Option<(PathBuf, Option<SystemTime>)>,
}

impl Library {
    /// True when Steam added or removed a Workshop skin since loading.
    pub fn workshop_changed(&self) -> bool {
        self.workshop
            .as_ref()
            .is_some_and(|(dir, when)| modified(dir) != *when)
    }

    pub fn installed(&self, id: &str) -> Option<&Installed> {
        self.state.installed.iter().find(|i| i.skin == id)
    }

    pub fn applied(&self) -> Option<&Applied> {
        self.state.applied.as_ref()
    }

    /// The card whose theme is the active cursor.
    pub fn applied_card(&self) -> Option<&Card> {
        let a = self.applied()?;
        if let Some(c) = self
            .cards
            .iter()
            .find(|c| c.shelf == Shelf::Custom && c.id == a.slug)
        {
            return Some(c);
        }
        let i = self.state.installed.iter().find(|i| i.slug == a.slug)?;
        self.cards.iter().find(|c| c.id == i.skin)
    }

    pub fn reload_state(&mut self) {
        self.state = load_state();
    }
}

fn load_state() -> State {
    mousex_core::actions::Dirs::from_env()
        .and_then(|d| State::load(&d.state))
        .unwrap_or_default()
}

/// Blocking: discover skins, fetch titles (cached), parse and preview them.
pub fn load(online: bool) -> Library {
    let state = load_state();
    let (entries, missing, workshop) = match paths::home_dir().and_then(|h| Catalog::discover(&h)) {
        Ok(mut c) => {
            let dir = c.install.workshop_dir.clone();
            let stamp = modified(&dir);
            if let Ok(cache) = paths::cache_dir() {
                c.load_titles(&cache, online);
            }
            (c.entries, None, Some((dir, stamp)))
        }
        Err(e) => (Vec::new(), Some(e.to_string()), None),
    };

    let mut cards: Vec<Card> = entries.into_par_iter().map(card_for).collect();
    for item in &state.installed {
        if !cards.iter().any(|c| c.id == item.skin) {
            cards.push(Card {
                id: item.skin.clone(),
                title: item.title.clone(),
                shelf: Shelf::Void,
                entry: None,
                skin: None,
                arrow: None,
                sheet: Vec::new(),
                problem: Some("Not in your library any more (unsubscribed?)".into()),
                custom: None,
            });
        }
    }
    if let Ok(icons) = paths::icons_dir() {
        let customs = custom::list(&icons);
        cards.extend(customs.into_par_iter().map(card_custom).collect::<Vec<_>>());
    }
    Library {
        cards,
        state,
        missing,
        workshop,
    }
}

fn modified(dir: &Path) -> Option<SystemTime> {
    std::fs::metadata(dir).and_then(|m| m.modified()).ok()
}

fn card_for(entry: Entry) -> Card {
    let shelf = match entry.id {
        SkinId::Workshop(_) => Shelf::Workshop,
        SkinId::Builtin(_) => Shelf::Builtin,
    };
    let mut card = Card {
        id: entry.id.to_string(),
        title: entry.display_name(),
        shelf,
        entry: None,
        skin: None,
        arrow: None,
        sheet: Vec::new(),
        problem: None,
        custom: None,
    };
    match entry.load() {
        Ok(skin) => {
            if let Some(p) = skin.variants.first().and_then(|v| {
                v.pointers
                    .get(&PointerState::Arrow)
                    .or(v.pointers.values().next())
            }) {
                match convert::preview(&skin, p, (CARD_CELL * 2) as u32) {
                    Ok(c) => card.arrow = Some(Arc::new(c)),
                    Err(e) => card.problem = Some(e.to_string()),
                }
            }
            card.sheet = sheet(&skin, card.arrow.as_ref());
            card.skin = Some(Arc::new(skin));
            card.entry = Some(entry);
        }
        Err(e) => card.problem = Some(e.to_string()),
    }
    card
}

fn card_custom(c: Custom) -> Card {
    let longest = (CARD_CELL * 2) as u32;
    let mut card = Card {
        id: c.slug.clone(),
        title: c.title.clone(),
        shelf: Shelf::Custom,
        entry: None,
        skin: None,
        arrow: None,
        sheet: Vec::new(),
        problem: None,
        custom: None,
    };
    match custom::preview(&c, PointerState::Arrow, longest) {
        Ok(a) => card.arrow = Some(Arc::new(a)),
        Err(e) => card.problem = Some(e.to_string()),
    }
    card.sheet = SHEET
        .iter()
        .map(|&s| {
            if s == PointerState::Arrow {
                return card.arrow.clone();
            }
            let mut p = custom::preview(&c, s, longest).ok()?;
            p.frames.truncate(1);
            Some(Arc::new(p))
        })
        .collect();
    card.custom = Some(c);
    card
}

/// Blocking: previews of every state a custom theme has, for its page.
pub fn custom_previews(
    c: &Custom,
    longest: u32,
) -> Vec<(PointerState, Result<SizedCursor, String>)> {
    PointerState::ALL
        .par_iter()
        .filter_map(|&s| Some((s, Ok(custom::preview(c, s, longest).ok()?))))
        .collect()
}

/// One cell per SHEET state. A state the skin lacks shows the cursor the
/// theme falls back to (Busy -> Wait, else Arrow), as the desktop will.
fn sheet(skin: &Skin, arrow: Option<&Arc<SizedCursor>>) -> Vec<Option<Arc<SizedCursor>>> {
    let Some(v) = skin.variants.first() else {
        return Vec::new();
    };
    SHEET
        .iter()
        .map(|&want| {
            let state = theme::resolve(&v.pointers, want)?;
            if state == PointerState::Arrow {
                return arrow.cloned();
            }
            let mut c = convert::preview(skin, &v.pointers[&state], (CARD_CELL * 2) as u32).ok()?;
            c.frames.truncate(1);
            Some(Arc::new(c))
        })
        .collect()
}

/// Blocking: previews of every state of one variant, for the detail page.
pub fn state_previews(
    skin: &Skin,
    variant: usize,
    longest: u32,
) -> Vec<(PointerState, Result<SizedCursor, String>)> {
    let Some(v) = skin.variants.get(variant) else {
        return Vec::new();
    };
    v.pointers
        .par_iter()
        .map(|(&s, p)| {
            (
                s,
                convert::preview(skin, p, longest).map_err(|e| e.to_string()),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(id: &str, shelf: Shelf) -> Card {
        Card {
            id: id.into(),
            title: "t".into(),
            shelf,
            entry: None,
            skin: None,
            arrow: None,
            sheet: Vec::new(),
            problem: None,
            custom: None,
        }
    }

    #[test]
    fn card_labels() {
        assert_eq!(card("42", Shelf::Workshop).set_number(), "#42");
        assert_eq!(
            card("builtin:Duck", Shelf::Builtin).set_number(),
            "BUILT-IN"
        );
        assert_eq!(card("7", Shelf::Void).type_line(), "Source skin is gone");
        assert!(!card("7", Shelf::Void).convertible());
    }
}
