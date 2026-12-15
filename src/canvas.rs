use crate::media::Pixels;
use gtk::{gdk, glib, graphene, prelude::*, subclass::prelude::*};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

// Inverse of the canvas transform. A giant original stays in system memory;
// upload the viewport plus a small panning margin, not the entire texture.
fn visible(
    v: View,
    (mut vw, mut vh): (f64, f64),
    (w, h): (i32, i32),
    scale: f64,
    pad: i32,
) -> gdk::Rectangle {
    let (mut x, mut y) = (if v.flip { v.x } else { -v.x }, -v.y);
    for _ in 0..v.turns {
        (x, y) = (y, -x);
        std::mem::swap(&mut vw, &mut vh);
    }
    let interval = |center: f64, extent: f64, n: i32| {
        let a = (n as f64 / 2. + (center - extent / 2.) / scale).floor() as i32;
        let b = (n as f64 / 2. + (center + extent / 2.) / scale).ceil() as i32;
        let start = (a - pad).clamp(0, n - 1);
        (start, (b + pad).clamp(start + 1, n) - start)
    };
    let (a, width) = interval(x, vw, w);
    let (b, height) = interval(y, vh, h);
    gdk::Rectangle::new(a, b, width, height)
}

#[derive(Clone, Copy, Default)]
pub struct View {
    // Zero means fit. Other values are device pixels per source pixel.
    pub zoom: f64,
    pub x: f64,
    pub y: f64,
    pub turns: i32,
    pub flip: bool,
}

impl View {
    fn scale(self, (mut w, mut h): (f64, f64), (vw, vh): (f64, f64), dpi: f64) -> f64 {
        if self.zoom != 0.0 {
            return self.zoom / dpi;
        }
        if self.turns % 2 != 0 {
            std::mem::swap(&mut w, &mut h);
        }
        (vw / w).min(vh / h).min(1.0 / dpi)
    }
    fn anchor(&mut self, ratio: f64, x: f64, y: f64) {
        self.x = x + (self.x - x) * ratio;
        self.y = y + (self.y - y) * ratio;
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Single,
    Side,
    Wipe,
    Blink,
}

#[derive(Default)]
struct Layer {
    source: RefCell<Option<gdk::Paintable>>,
    large: RefCell<Option<Rc<Pixels>>>,
    patch: RefCell<Option<(gdk::Rectangle, gdk::Texture)>>,
    size: Cell<(f64, f64)>,
}
impl Layer {
    fn set(&self, paint: Option<gdk::Paintable>, w: i32, h: i32, large: Option<Rc<Pixels>>) {
        self.size.set((w.max(1) as f64, h.max(1) as f64));
        self.large.replace(large);
        self.patch.take();
        self.source.replace(paint);
    }
}
mod imp {
    use super::*;
    #[derive(Default)]
    pub struct Canvas {
        pub(super) primary: Layer,
        pub(super) reference: Layer,
        pub(super) mode: Cell<Mode>,
        pub(super) split: Cell<f64>,
        pub(super) hold: Cell<bool>,
        pub view: Cell<View>,
        pub background: Cell<u8>,
    }
    #[glib::object_subclass]
    impl ObjectSubclass for Canvas {
        const NAME: &'static str = "HviewCanvas";
        type Type = super::Canvas;
        type ParentType = gtk::Widget;
    }
    impl ObjectImpl for Canvas {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }
    impl WidgetImpl for Canvas {
        fn size_allocate(&self, w: i32, h: i32, baseline: i32) {
            self.parent_size_allocate(w, h, baseline);
            if let Some(menu) = self.obj().first_child().and_downcast::<gtk::Popover>() {
                if menu.is_visible() {
                    menu.present();
                }
            }
        }
        fn snapshot(&self, s: &gtk::Snapshot) {
            let obj = self.obj();
            let (w, h) = obj.viewport();
            let mode = self.mode.get();
            let view = self.view.get();
            let dpi = obj.scale_factor() as f64;
            let bg = self.background.get();
            let full = graphene::Rect::new(0., 0., w as f32, h as f32);
            let radius = if obj
                .root()
                .and_downcast::<gtk::Window>()
                .is_some_and(|w| w.is_maximized() || w.is_fullscreen())
            {
                0.
            } else {
                14.
            };
            s.push_rounded_clip(&gtk::gsk::RoundedRect::from_rect(full, radius));
            if self.hold.get() && mode != Mode::Single {
                self.reference.draw(s, (w, h), view, dpi, bg);
            } else if matches!(mode, Mode::Side | Mode::Wipe) {
                let side = mode == Mode::Side;
                let x = if side {
                    (w / 2.).floor()
                } else {
                    (w * self.split.get()).round()
                };
                let port = if side { (x, h) } else { (w, h) };
                s.push_clip(&graphene::Rect::new(0., 0., x as f32, h as f32));
                self.reference.draw(s, port, view, dpi, bg);
                s.pop();
                s.push_clip(&graphene::Rect::new(x as f32, 0., (w - x) as f32, h as f32));
                s.save();
                if side {
                    s.translate(&graphene::Point::new(x as f32, 0.));
                }
                self.view.set(self.primary.draw(s, port, view, dpi, bg));
                s.restore();
                s.pop();
                let x = x as f32;
                s.append_color(
                    &gdk::RGBA::new(0., 0., 0., 0.5),
                    &graphene::Rect::new(x - 2., 0., 4., h as f32),
                );
                s.append_color(
                    &gdk::RGBA::new(1., 1., 1., 0.88),
                    &graphene::Rect::new(x - 1., 0., 2., h as f32),
                );
                if !side {
                    let r = graphene::Rect::new(x - 8., h as f32 / 2. - 22., 16., 44.);
                    s.push_rounded_clip(&gtk::gsk::RoundedRect::from_rect(r, 8.));
                    s.append_color(&gdk::RGBA::WHITE, &r);
                    s.pop();
                    for dx in [-3., 1.] {
                        s.append_color(
                            &gdk::RGBA::new(0.2, 0.3, 0.45, 1.),
                            &graphene::Rect::new(x + dx, h as f32 / 2. - 7., 2., 14.),
                        );
                    }
                }
            } else {
                self.view.set(self.primary.draw(s, (w, h), view, dpi, bg));
            }
            s.pop();
        }
    }
    impl Layer {
        fn draw(
            &self,
            s: &gtk::Snapshot,
            (vw, vh): (f64, f64),
            mut v: View,
            dpi: f64,
            bg: u8,
        ) -> View {
            let Some(src) = self.source.borrow().clone() else {
                return v;
            };
            let scale = v.scale(self.size.get(), (vw, vh), dpi);
            let (w, h) = self.size.get();
            let (w, h) = (w * scale, h * scale);
            let (rw, rh) = if v.turns % 2 == 0 { (w, h) } else { (h, w) };
            let (mx, my) = (((rw - vw) / 2.).max(0.), ((rh - vh) / 2.).max(0.));
            v.x = v.x.clamp(-mx, mx);
            v.y = v.y.clamp(-my, my);
            s.push_clip(&graphene::Rect::new(0., 0., vw as f32, vh as f32));
            s.save();
            let align = |len: f64, offset: f64| ((len / 2. + offset).round()) as f32;
            s.translate(&graphene::Point::new(align(vw, v.x), align(vh, v.y)));
            if v.flip {
                s.scale(-1., 1.);
            }
            if v.turns != 0 {
                s.rotate((90 * v.turns) as f32);
            }
            s.translate(&graphene::Point::new(
                -(w / 2.).round() as f32,
                -(h / 2.).round() as f32,
            ));
            let rect = graphene::Rect::new(0., 0., w as f32, h as f32);
            match bg {
                1 => {
                    s.push_repeat(&rect, Some(&graphene::Rect::new(0., 0., 24., 24.)));
                    s.append_color(
                        &gdk::RGBA::new(0.78, 0.78, 0.78, 1.),
                        &graphene::Rect::new(0., 0., 24., 24.),
                    );
                    for a in [0., 12.] {
                        s.append_color(
                            &gdk::RGBA::new(0.6, 0.6, 0.6, 1.),
                            &graphene::Rect::new(a, a, 12., 12.),
                        );
                    }
                    s.pop();
                }
                2 => s.append_color(&gdk::RGBA::WHITE, &rect),
                3 => s.append_color(&gdk::RGBA::BLACK, &rect),
                _ => (),
            }
            if let Some(pixels) = self
                .large
                .borrow()
                .as_ref()
                .filter(|_| w > vw * 1.6 || h > vh * 1.6)
            {
                let bounds = |pad| visible(v, (vw, vh), (pixels.w, pixels.h), scale, pad);
                let need = bounds(2);
                let mut patch = self.patch.borrow_mut();
                if !patch
                    .as_ref()
                    .is_some_and(|(r, _)| r.intersect(&need) == Some(need))
                {
                    let r = bounds(256);
                    *patch = Some((r, pixels.crop(r)));
                }
                let (r, tex) = patch.as_ref().unwrap();
                let z = scale as f32;
                s.append_texture(
                    tex,
                    &graphene::Rect::new(
                        r.x() as f32 * z,
                        r.y() as f32 * z,
                        r.width() as f32 * z,
                        r.height() as f32 * z,
                    ),
                );
            } else if let Some(tex) = src.downcast_ref::<gdk::Texture>() {
                s.append_texture(tex, &rect);
            } else {
                src.snapshot(s, w, h);
            }
            s.restore();
            s.pop();
            v
        }
    }
}

glib::wrapper! {
    pub struct Canvas(ObjectSubclass<imp::Canvas>) @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}
impl Canvas {
    pub fn new() -> Self {
        glib::Object::builder()
            .property("hexpand", true)
            .property("vexpand", true)
            .property("focusable", true)
            .build()
    }
    pub fn viewport(&self) -> (f64, f64) {
        (self.width().max(1) as f64, self.height().max(1) as f64)
    }
    pub fn source(&self, paint: Option<gdk::Paintable>, w: i32, h: i32) {
        self.imp().primary.set(paint, w, h, None);
        self.queue_draw();
    }
    pub fn large(&self, pixels: Rc<Pixels>) {
        self.imp().primary.large.replace(Some(pixels));
    }
    pub fn reference(&self, tex: gdk::Texture, size: (i32, i32), large: Option<Rc<Pixels>>) {
        self.imp()
            .reference
            .set(Some(tex.upcast()), size.0, size.1, large);
        self.queue_draw();
    }
    pub fn mode(&self) -> Mode {
        self.imp().mode.get()
    }
    pub fn set_mode(&self, mode: Mode) {
        self.imp().mode.set(mode);
        self.imp().hold.set(false);
        if mode == Mode::Single {
            self.imp().reference.set(None, 1, 1, None);
        }
        if mode == Mode::Wipe {
            self.imp().split.set(0.5);
        }
        self.queue_draw();
    }
    pub fn holding(&self) -> bool {
        self.imp().hold.get()
    }
    pub fn hold(&self, on: bool) {
        if self.mode() != Mode::Single {
            self.imp().hold.set(on);
            self.queue_draw();
        }
    }
    pub fn divider(&self, x: f64) -> bool {
        self.mode() == Mode::Wipe && (x - self.viewport().0 * self.imp().split.get()).abs() < 16.
    }
    pub fn slide(&self, x: f64) {
        self.imp()
            .split
            .set((x / self.viewport().0).clamp(0.015, 0.985));
        self.queue_draw();
    }
    pub fn pane(&self) -> (f64, f64) {
        let (w, h) = self.viewport();
        if self.mode() == Mode::Side {
            ((w / 2.).floor().max(1.), h)
        } else {
            (w, h)
        }
    }
    pub fn view(&self) -> View {
        self.imp().view.get()
    }
    pub fn set_view(&self, v: View) {
        self.imp().view.set(v);
        self.queue_draw();
    }
    pub fn factor(&self) -> f64 {
        self.view().scale(
            self.imp().primary.size.get(),
            self.pane(),
            self.scale_factor() as f64,
        )
    }
    pub fn zoom(&self, target: f64, anchor: (f64, f64)) {
        let (w, h) = self.pane();
        let mut v = self.view();
        if target == 0. {
            v.x = 0.;
            v.y = 0.;
        } else {
            let new = target.clamp(0.001, 64.);
            v.anchor(
                new / self.scale_factor() as f64 / self.factor(),
                (if self.mode() == Mode::Side {
                    anchor.0.rem_euclid(w)
                } else {
                    anchor.0
                }) - w / 2.,
                anchor.1 - h / 2.,
            );
        }
        v.zoom = target.clamp(0., 64.);
        self.set_view(v);
    }
    pub fn background(&self, n: u8) {
        self.imp().background.set(n);
        self.queue_draw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn visible_region_follows_pan_and_mirror() {
        let mut v = View {
            x: 50.,
            y: -20.,
            ..Default::default()
        };
        let crop = |v| visible(v, (200., 100.), (2000, 1200), 1., 0);
        assert_eq!(crop(v), gdk::Rectangle::new(850, 570, 200, 100));
        v.flip = true;
        v.turns = 1;
        assert_eq!(crop(v), gdk::Rectangle::new(970, 450, 100, 200));
    }
    #[test]
    fn anchoring_and_rotation() {
        let mut v = View::default();
        v.anchor(2., 100., -50.);
        assert_eq!((v.x, v.y), (-100., 50.));
        v.turns = 1;
        assert_eq!(v.scale((800., 400.), (800., 400.), 1.), 0.5);
        v.zoom = 1.;
        assert_eq!(v.scale((800., 400.), (800., 400.), 2.), 0.5);
    }
}
