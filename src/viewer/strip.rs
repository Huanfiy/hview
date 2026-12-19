use super::*;

fn badge(pic: &gtk::Label, ms: u32) {
    if ms > 0 {
        let secs = ms / 1000;
        pic.set_label(&format!("▶ {}:{:02}", secs / 60, secs % 60));
    }
}
impl Viewer {
    pub(super) fn bind_strip(self: &Rc<Self>) {
        let scroll = gtk::EventControllerScroll::new(
            gtk::EventControllerScrollFlags::BOTH_AXES | gtk::EventControllerScrollFlags::DISCRETE,
        );
        let weak = Rc::downgrade(self);
        scroll.connect_scroll(move |_, x, y| {
            if let Some(v) = weak.upgrade() {
                v.step(if x + y > 0. { 1 } else { -1 });
            }
            glib::Propagation::Stop
        });
        self.ui.film.add_controller(scroll);
    }
    pub(super) fn strip(self: &Rc<Self>) {
        let strip = &self.ui.film;
        let id = self.strip_id.get() + 1;
        self.strip_id.set(id);
        while let Some(c) = strip.first_child() {
            strip.remove(&c);
        }
        if !strip.is_visible() {
            return;
        }
        let files = self.list.borrow();
        let n = files.len();
        if n == 0 {
            strip.set_visible(false);
            return;
        }
        let mid = self.index.get();
        let cap = ((self.ui.canvas.width() - 40) / 99).clamp(3, 13) as usize;
        let count = (cap - (cap + 1) % 2).min(n);
        let mut jobs = vec![];
        for slot in 0..count {
            let i = (mid + n + slot - count / 2) % n;
            let p = &files[i];
            let tile = gtk::Button::new();
            tile.set_focusable(false);
            tile.add_css_class("tile");
            if i == mid {
                tile.add_css_class("on");
            }
            tile.set_tooltip_text(p.file_name().and_then(|s| s.to_str()));
            let box_ = gtk::Overlay::new();
            let pic = gtk::Picture::new();
            pic.set_size_request(84, 54);
            pic.set_content_fit(gtk::ContentFit::Cover);
            pic.set_overflow(gtk::Overflow::Hidden);
            // An overlay child never contributes the natural size of a loaded photo.
            box_.set_size_request(84, 54);
            box_.add_overlay(&pic);
            if self.review.marked(p) {
                let star = gtk::Label::new(Some("★"));
                star.add_css_class("badge");
                star.add_css_class("star");
                star.set_halign(gtk::Align::Start);
                star.set_valign(gtk::Align::Start);
                box_.add_overlay(&star);
            }
            let l = gtk::Label::new(Some("▶"));
            if media::video(p) {
                l.add_css_class("badge");
                l.set_halign(gtk::Align::End);
                l.set_valign(gtk::Align::End);
                box_.add_overlay(&l);
            }
            if let Some((_, tex, ms)) = self
                .strip_cache
                .borrow()
                .iter()
                .find(|(path, ..)| path == p)
            {
                pic.set_paintable(Some(tex));
                badge(&l, *ms);
            } else {
                jobs.push((slot.abs_diff(count / 2), p.clone(), pic, l));
            }
            tile.set_child(Some(&box_));
            strip.append(&tile);
            let weak = Rc::downgrade(self);
            tile.connect_clicked(move |_| {
                if let Some(v) = weak.upgrade() {
                    v.stop_follow();
                    if i != v.index.get() {
                        v.index.set(i);
                        v.show();
                    }
                }
            });
        }
        jobs.sort_by_key(|j| j.0);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            for (_, p, pic, l) in jobs {
                if weak.upgrade().is_none_or(|v| v.strip_id.get() != id) {
                    break;
                }
                let path = p.clone();
                let result = gio::spawn_blocking(move || media::thumbnail(&path)).await;
                let Some(v) = weak.upgrade().filter(|v| v.strip_id.get() == id) else {
                    break;
                };
                if let Ok(Some((pixels, ms))) = result {
                    badge(&l, ms);
                    let tex = pixels.texture();
                    pic.set_paintable(Some(&tex));
                    let mut cache = v.strip_cache.borrow_mut();
                    cache.push_front((p, tex, ms));
                    cache.truncate(64);
                }
            }
        });
    }
}
