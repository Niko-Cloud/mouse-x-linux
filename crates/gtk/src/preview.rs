//! An image that plays a cursor animation with its real frame timing.
//!
//! Frames become GPU textures once. The timer runs only while the widget is
//! on screen (map/unmap), and not at all when the desktop turned animations
//! off, so a binder full of cards costs nothing when hidden.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gtk::prelude::*;
use gtk::{gdk, glib};
use mousex_core::render::SizedCursor;

struct Inner {
    frames: Vec<(gdk::Texture, u32)>,
    index: usize,
    timer: Option<glib::SourceId>,
    /// Playback speed, so a preview matches the speed the theme is built at.
    speed: f32,
}

#[derive(Clone)]
pub struct Anim {
    pub image: gtk::Image,
    inner: Rc<RefCell<Inner>>,
}

impl Anim {
    pub fn new(pixel_size: i32) -> Self {
        let image = gtk::Image::builder()
            .pixel_size(pixel_size)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .accessible_role(gtk::AccessibleRole::Img)
            .build();
        let anim = Anim {
            image,
            inner: Rc::new(RefCell::new(Inner {
                frames: Vec::new(),
                index: 0,
                timer: None,
                speed: 1.0,
            })),
        };
        let a = anim.clone();
        anim.image.connect_map(move |_| a.start());
        let a = anim.clone();
        anim.image.connect_unmap(move |_| a.stop());
        anim
    }

    pub fn set(&self, cursor: Option<&SizedCursor>) {
        self.stop();
        let frames = cursor.map_or_else(Vec::new, textures);
        self.image.set_paintable(frames.first().map(|(t, _)| t));
        {
            let mut inner = self.inner.borrow_mut();
            inner.frames = frames;
            inner.index = 0;
        }
        if self.image.is_mapped() {
            self.start();
        }
    }

    /// Change the playback speed; takes effect from the next frame.
    pub fn set_speed(&self, speed: f32) {
        if speed.is_finite() && speed > 0.0 {
            self.inner.borrow_mut().speed = speed;
        }
    }

    fn start(&self) {
        let animate = gtk::Settings::default().is_none_or(|s| s.is_gtk_enable_animations());
        let inner = self.inner.borrow();
        if inner.timer.is_some() || inner.frames.len() < 2 || !animate {
            return;
        }
        drop(inner);
        self.schedule();
    }

    fn stop(&self) {
        if let Some(t) = self.inner.borrow_mut().timer.take() {
            t.remove();
        }
    }

    fn schedule(&self) {
        let delay = {
            let inner = self.inner.borrow();
            ((inner.frames[inner.index].1 as f32 / inner.speed) as u32).max(16)
        };
        let a = self.clone();
        let id = glib::timeout_add_local_once(Duration::from_millis(delay.into()), move || {
            let next = {
                let mut inner = a.inner.borrow_mut();
                inner.timer = None;
                inner.index = (inner.index + 1) % inner.frames.len();
                inner.frames[inner.index].0.clone()
            };
            a.image.set_paintable(Some(&next));
            a.schedule();
        });
        self.inner.borrow_mut().timer = Some(id);
    }
}

fn textures(c: &SizedCursor) -> Vec<(gdk::Texture, u32)> {
    c.frames
        .iter()
        .map(|f| {
            let bytes = glib::Bytes::from(f.pixmap.data());
            let tex = gdk::MemoryTexture::new(
                c.width as i32,
                c.height as i32,
                gdk::MemoryFormat::R8g8b8a8Premultiplied,
                &bytes,
                c.width as usize * 4,
            );
            (tex.upcast(), f.delay_ms)
        })
        .collect()
}
