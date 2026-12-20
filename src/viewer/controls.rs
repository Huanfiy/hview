use super::*;
use gtk::gdk::Key;

impl Viewer {
    pub fn menu_close(&self) {
        self.ui.menu.popdown();
    }
    fn menu(self: &Rc<Self>, x: f64, y: f64) {
        self.populate_actions();
        self.ui
            .menu
            .set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        self.ui.menu.popup();
    }
    pub fn action(self: &Rc<Self>, a: &str) {
        let Some(w) = self.window.upgrade() else {
            return;
        };
        let c = &self.ui.canvas;
        match a {
            "menu" => self.menu(c.width() as f64 - 196., 60.),
            "help" => self.toggle_help(),
            "close" => w.close(),
            "min" => w.minimize(),
            "max" => {
                if w.is_maximized() {
                    w.unmaximize()
                } else {
                    w.maximize()
                }
            }
            "fullscreen" => w.set_fullscreened(!w.is_fullscreen()),
            "prev" => self.step(-1),
            "next" => self.step(1),
            "end" => self.jump_end(false),
            "follow" => self.jump_end(true),
            "refresh" => self.refresh_collection(),
            "unfollow" => self.stop_follow(),
            "mark" => self.toggle_mark(),
            "marked" => self.toggle_marked(),
            "copy-marked" => self.copy_files(self.marked_files()),
            "search" => self.search(),
            "same" => self.same_prompt(),
            "all" => self.clear_filter(),
            "in" | "out" => self.zoom(
                c.factor() * c.scale_factor() as f64 * if a == "in" { 1.25 } else { 0.8 },
                None,
            ),
            "fit" => self.zoom(0., None),
            "actual" => self.zoom(1., None),
            "rotate" | "flip" => {
                let mut v = c.view();
                if a == "rotate" {
                    v.turns = (v.turns + 1) % 4;
                } else {
                    v.flip = !v.flip;
                }
                c.set_view(v);
                self.zoom_label();
                self.upgrade_detail();
            }
            "lock" => {
                self.locked.set(!self.locked.get());
                self.ui.note(if self.locked.get() {
                    "已锁定缩放和位置"
                } else {
                    "切换时适应窗口"
                });
            }
            "theme" => {
                let mut cfg = self.cfg.borrow_mut();
                cfg.light = !cfg.light;
                if cfg.light {
                    w.add_css_class("light")
                } else {
                    w.remove_css_class("light")
                }
            }
            "back" => {
                let mut cfg = self.cfg.borrow_mut();
                cfg.background = (cfg.background + 1) % 4;
                c.background(cfg.background);
                self.ui
                    .note(["跟随主题", "棋盘格", "白色背景", "黑色背景"][cfg.background as usize]);
            }
            "compare" => self.compare(),
            "mode" => self.cycle(),
            "info" => {
                self.ui.info.set_visible(!self.ui.info.is_visible());
                self.layout();
                self.details();
                self.load_metadata();
            }
            "film" => {
                self.ui.film.set_visible(!self.ui.film.is_visible());
                self.strip();
            }
            "open" => {
                let weak = Rc::downgrade(self);
                gtk::FileDialog::builder()
                    .title("打开图片或视频")
                    .build()
                    .open_multiple(Some(&w), gio::Cancellable::NONE, move |result| {
                        if let (Ok(files), Some(v)) = (result, weak.upgrade()) {
                            v.open(
                                files
                                    .iter::<gio::File>()
                                    .flatten()
                                    .filter_map(|f| f.path())
                                    .collect(),
                            );
                        }
                    });
            }
            "file" | "copy" | "path" | "trash" | "folder" => self.file_action(a),
            _ => self.play_action(a),
        }
    }
    fn copy_files(&self, files: Vec<PathBuf>) {
        if files.is_empty() {
            self.ui.note("尚无标记  ·  按 S 标记当前文件");
            return;
        }
        let uris: Vec<_> = files
            .iter()
            .map(|p| gio::File::for_path(p).uri().to_string())
            .collect();
        let contents = gdk::ContentProvider::new_union(&[
            gdk::ContentProvider::for_bytes(
                "text/uri-list",
                &glib::Bytes::from_owned(format!("{}\r\n", uris.join("\r\n")).into_bytes()),
            ),
            gdk::ContentProvider::for_bytes(
                "x-special/gnome-copied-files",
                &glib::Bytes::from_owned(format!("copy\n{}", uris.join("\n")).into_bytes()),
            ),
        ]);
        if self
            .ui
            .canvas
            .clipboard()
            .set_content(Some(&contents))
            .is_ok()
        {
            self.ui.note(&format!("已复制 {} 个文件", files.len()));
        } else {
            self.ui.note("无法写入剪贴板");
        }
    }
    fn file_action(self: &Rc<Self>, a: &str) {
        let Some(p) = self.path() else { return };
        let clipboard = self.ui.canvas.clipboard();
        match a {
            "path" => {
                clipboard.set_text(&p.to_string_lossy());
                self.ui.note("已复制路径");
            }
            "file" => self.copy_files(vec![p]),
            "copy" => {
                if media::video(&p) {
                    self.copy_video();
                    return;
                }
                let copied = if media::ext(&p) == "svg" {
                    "已复制为 PNG"
                } else {
                    "已复制原图"
                };
                let id = self.generation();
                self.worker(
                    move || media::decode(&p, media::FULL),
                    move |v, r| {
                        if v.generation() == id {
                            match r {
                                Ok(f) => {
                                    clipboard.set_texture(&f.texture());
                                    v.ui.note(copied);
                                }
                                Err(_) => v.ui.note("无法复制图片"),
                            }
                        }
                    },
                );
            }
            "folder" => {
                let Some(dir) = p.parent() else { return };
                let context = gio::AppLaunchContext::new();
                for (k, val) in crate::ENV.get().unwrap() {
                    if let Some(val) = val {
                        context.setenv(k, val)
                    } else {
                        context.unsetenv(k)
                    }
                }
                if gio::AppInfo::launch_default_for_uri(
                    &gio::File::for_path(dir).uri(),
                    Some(&context),
                )
                .is_err()
                {
                    self.ui.note("无法打开所在目录");
                }
            }
            "trash" => {
                if let Err(err) = gio::File::for_path(&p).trash(gio::Cancellable::NONE) {
                    self.ui.note(&format!("无法移入回收站：{err}"));
                    return;
                }
                self.removed(&p);
                self.ui.note("已移入回收站");
            }
            _ => (),
        }
    }
    pub(super) fn watch(self: &Rc<Self>, p: &Path) {
        let Ok(monitor) = gio::File::for_path(p)
            .monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
        else {
            return;
        };
        let weak = Rc::downgrade(self);
        let id = self.generation();
        monitor.connect_changed(move |_, _, _, event| {
            if !matches!(
                event,
                gio::FileMonitorEvent::ChangesDoneHint
                    | gio::FileMonitorEvent::Created
                    | gio::FileMonitorEvent::Deleted
            ) {
                return;
            }
            if let Some(v) = weak.upgrade().filter(|v| v.generation() == id) {
                let seq = v.refresh.get() + 1;
                v.refresh.set(seq);
                v.later(160, move |v| {
                    if v.refresh.get() == seq {
                        if let Some(path) = v.path() {
                            v.cache.borrow_mut().remove(&path);
                            v.strip_cache.borrow_mut().retain(|(p, ..)| *p != path);
                            v.show();
                        }
                    }
                });
            }
        });
        self.watcher.replace(Some(monitor));
    }
    // Only edge arrows and the fullscreen cursor use an inactivity timeout.
    // The top and bottom controls follow their own hover zones, never this timer.
    fn pointer_activity(self: &Rc<Self>) {
        self.ui.canvas.set_cursor_from_name(None);
        if !self.ui.left.is_visible()
            && !self.ui.right.is_visible()
            && !self.window.upgrade().is_some_and(|w| w.is_fullscreen())
        {
            return;
        }
        self.last_motion.set(Instant::now());
        if self.fading.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(250), move || {
            let Some(v) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if v.last_motion.get().elapsed().as_millis() < 1500 {
                return glib::ControlFlow::Continue;
            }
            v.fading.set(false);
            let u = &v.ui;
            u.left.set_visible(false);
            u.right.set_visible(false);
            if v.window.upgrade().is_some_and(|w| w.is_fullscreen()) {
                u.canvas.set_cursor_from_name(Some("none"));
            }
            glib::ControlFlow::Break
        });
    }
    fn key(self: &Rc<Self>, key: Key, mods: gdk::ModifierType) -> glib::Propagation {
        if gtk::prelude::WidgetExt::is_visible(&self.ui.search) {
            if key == Key::Escape {
                self.close_search();
                return glib::Propagation::Stop;
            }
            // Never dispatch viewer shortcuts (notably Delete) while editing.
            return glib::Propagation::Proceed;
        }
        if matches!(key, Key::F1 | Key::question)
            || (key == Key::slash && mods.contains(gdk::ModifierType::SHIFT_MASK))
        {
            self.toggle_help();
            return glib::Propagation::Stop;
        }
        if self.helping() {
            if key == Key::Escape {
                self.toggle_help();
            } else {
                self.scroll_help(key);
            }
            return glib::Propagation::Stop;
        }
        if self.ui.menu.is_visible() {
            return glib::Propagation::Proceed;
        }
        let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
        let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
        let video = self.path().is_some_and(|p| media::video(&p));
        if ctrl && key.to_lower() == Key::c && !shift && !mods.contains(gdk::ModifierType::ALT_MASK)
        {
            if let Some(label) = self
                .window
                .upgrade()
                .and_then(|w| gtk::prelude::GtkWindowExt::focus(&w))
                .and_downcast::<gtk::Label>()
            {
                if label.selection_bounds().is_some() {
                    return glib::Propagation::Proceed;
                }
            }
        }
        let action = match key.to_lower() {
            Key::Escape if self.ui.info.is_visible() => "info",
            Key::Escape if self.pin.borrow().is_some() => "compare",
            Key::Escape if self.review.filtered() => "all",
            Key::Escape if self.review.following() => "unfollow",
            Key::End if shift => "follow",
            Key::End => "end",
            Key::F5 => "refresh",
            Key::s if ctrl && shift => "copy-marked",
            Key::s if !ctrl && shift => "marked",
            Key::s if !ctrl => "mark",
            Key::f if ctrl => "search",
            Key::g if !ctrl => "same",
            Key::Escape if self.window.upgrade().is_some_and(|w| w.is_fullscreen()) => "fullscreen",
            Key::a if !ctrl => "compare",
            Key::v if !ctrl => "mode",
            Key::d if !ctrl && self.pin.borrow().is_some() => {
                self.ui.canvas.hold(true);
                return glib::Propagation::Stop;
            }
            Key::Escape | Key::q => "close",
            Key::w if ctrl => "close",
            Key::o if ctrl => "open",
            Key::c if ctrl && shift => "path",
            Key::c if ctrl && mods.contains(gdk::ModifierType::ALT_MASK) => "file",
            Key::c if ctrl => "copy",
            Key::Delete if self.ui.canvas.holding() => return glib::Propagation::Stop,
            Key::Delete => "trash",
            Key::e if ctrl => "folder",
            Key::Right if video && shift => "forward",
            Key::Left if video && shift => "rewind",
            Key::Left | Key::Page_Up => "prev",
            Key::Right | Key::Page_Down => "next",
            Key::space if video => "play",
            Key::space => "next",
            Key::F11 | Key::f => "fullscreen",
            Key::Tab => "film",
            Key::i => "info",
            Key::t => "theme",
            Key::m => "mute",
            Key::l => "lock",
            Key::r => "rotate",
            Key::h => "flip",
            Key::b => "back",
            Key::_0 | Key::KP_0 => "fit",
            Key::_1 | Key::KP_1 => "actual",
            Key::plus | Key::equal | Key::KP_Add => "in",
            Key::minus | Key::KP_Subtract => "out",
            _ => return self.external_key(key, mods),
        };
        self.action(action);
        glib::Propagation::Stop
    }
    pub(super) fn bind_controls(self: &Rc<Self>, w: &gtk::ApplicationWindow) {
        let weak = Rc::downgrade(self);
        self.ui.search.connect_activate(move |_| {
            if let Some(v) = weak.upgrade() {
                v.submit_search();
            }
        });
        let focus = gtk::EventControllerFocus::new();
        let search = self.ui.search.downgrade();
        focus.connect_leave(move |_| {
            if let Some(entry) = search.upgrade() {
                entry.set_visible(false);
            }
        });
        self.ui.search.add_controller(focus);
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, k, _, m| {
            weak.upgrade()
                .map_or(glib::Propagation::Proceed, |v| v.key(k, m))
        });
        let weak = Rc::downgrade(self);
        keys.connect_key_released(move |_, key, _, _| {
            if let Some(v) = weak.upgrade() {
                if v.external_down.get() == Some(key.to_lower()) {
                    v.external_down.set(None);
                }
                if key.to_lower() == Key::d {
                    v.ui.canvas.hold(false);
                }
            }
        });
        let weak = Rc::downgrade(self);
        w.connect_is_active_notify(move |w| {
            if !w.is_active() {
                if let Some(v) = weak.upgrade() {
                    v.external_down.set(None);
                    v.ui.canvas.hold(false);
                }
            }
        });
        w.add_controller(keys);
        let motion = gtk::EventControllerMotion::new();
        motion.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        motion.connect_motion(move |_, x, y| {
            if let Some(v) = weak.upgrade().filter(|v| !v.helping()) {
                if v.pointer.replace((x, y)) == (x, y) {
                    return;
                }
                let (width, height) = v.ui.canvas.viewport();
                let nav = v.list.borrow().len() > 1 && y > 70. && y < height - 70.;
                v.ui.left.set_visible(nav && x < 88.);
                v.ui.right.set_visible(nav && x > width - 88.);
                v.pointer_activity();
                if v.ui.canvas.divider(x) {
                    v.ui.canvas.set_cursor_from_name(Some("col-resize"));
                }
            }
        });
        self.ui.root.add_controller(motion);
        let c = &self.ui.canvas;
        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        let weak = Rc::downgrade(self);
        scroll.connect_scroll(move |_, _, dy| {
            if let Some(v) = weak.upgrade() {
                let c = &v.ui.canvas;
                v.zoom(
                    c.factor() * c.scale_factor() as f64 * 1.2f64.powf(-dy),
                    Some(v.pointer.get()),
                );
                v.pointer_activity();
            }
            glib::Propagation::Stop
        });
        c.add_controller(scroll);
        let weak = Rc::downgrade(self);
        super::history_buttons::connect(w, move |button| {
            if let Some(v) = weak.upgrade() {
                if !v.helping() {
                    v.step(if button == 8 { -1 } else { 1 });
                }
            }
        });
        let click = gtk::GestureClick::new();
        click.set_button(0);
        let weak = Rc::downgrade(self);
        click.connect_pressed(move |g, n, x, y| {
            if let Some(v) = weak.upgrade() {
                match (g.current_button(), n) {
                    (3, _) => v.menu(x, y),
                    (1, 2) => v.action("fullscreen"),
                    (2, _) => v.action("fit"),
                    _ => (),
                }
            }
        });
        c.add_controller(click);
        let drag = gtk::GestureDrag::new();
        let origin = Rc::new(Cell::new((0., 0.)));
        let start = origin.clone();
        let weak = Rc::downgrade(self);
        let divider = Rc::new(Cell::new(None));
        let moving = divider.clone();
        drag.connect_drag_begin(move |_, x, _| {
            if let Some(v) = weak.upgrade() {
                moving.set(v.ui.canvas.divider(x).then_some(x));
                let pos = v.ui.canvas.view();
                start.set((pos.x, pos.y));
            }
        });
        let weak = Rc::downgrade(self);
        drag.connect_drag_update(move |_, dx, dy| {
            if let Some(v) = weak.upgrade() {
                if let Some(x) = divider.get() {
                    v.ui.canvas.slide(x + dx);
                    return;
                }
                let mut pos = v.ui.canvas.view();
                pos.x = origin.get().0 + dx;
                pos.y = origin.get().1 + dy;
                v.ui.canvas.set_view(pos);
            }
        });
        c.add_controller(drag);
        let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        let weak = Rc::downgrade(self);
        drop.connect_drop(move |_, value, _, _| {
            if let (Some(v), Ok(files)) = (weak.upgrade(), value.get::<gdk::FileList>()) {
                let paths: Vec<_> = files.files().iter().filter_map(|f| f.path()).collect();
                if !paths.is_empty() {
                    v.open(paths);
                    return true;
                }
            }
            false
        });
        self.ui.root.add_controller(drop);
        for name in [
            "default-width",
            "default-height",
            "fullscreened",
            "maximized",
        ] {
            let weak = Rc::downgrade(self);
            w.connect_notify_local(Some(name), move |_, _| {
                if let Some(v) = weak.upgrade() {
                    let seq = v.quality.get() + 1;
                    v.quality.set(seq);
                    v.later(65, move |v| {
                        if v.quality.get() == seq {
                            v.zoom_label();
                            v.layout();
                            v.upgrade_detail();
                            v.strip();
                        }
                    });
                }
            });
        }
    }
}
