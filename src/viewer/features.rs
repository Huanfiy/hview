use super::*;
use crate::{canvas::Mode, metadata};
use gtk::Orientation::Horizontal;

impl Viewer {
    pub(super) fn appearance(&self) {
        let ui = &self.ui;
        let mut cfg = self.cfg.borrow_mut();
        cfg.opacity = ui.opacity.value();
        cfg.whole = ui.whole.is_active();
        let alpha = if cfg.whole { 1. } else { cfg.opacity };
        let glass = 0.57 + 0.32 * alpha;
        ui.opacity_value
            .set_label(&format!("{:.0}%", cfg.opacity * 100.));
        ui.root
            .set_opacity(if cfg.whole { cfg.opacity } else { 1. });
        ui.appearance.load_from_string(&format!(
            "
            window.hview .stage {{ background: rgba(20,21,23,{alpha:.3}); }}
            window.hview.light .stage {{ background: rgba(238,240,243,{alpha:.3}); }}
            .stage .glass {{ background: rgba(29,32,38,{glass:.3}); }}
            .light .stage .glass {{ background: rgba(250,252,255,{glass:.3}); }}
        "
        ));
    }
    pub(super) fn bind_features(self: &Rc<Self>) {
        let ui = &self.ui;
        ui.opacity.set_value(self.cfg.borrow().opacity);
        ui.whole.set_active(self.cfg.borrow().whole);
        self.appearance();
        let weak = Rc::downgrade(self);
        ui.opacity.connect_value_changed(move |_| {
            if let Some(v) = weak.upgrade() {
                v.appearance();
            }
        });
        let weak = Rc::downgrade(self);
        ui.whole.connect_toggled(move |_| {
            if let Some(v) = weak.upgrade() {
                v.appearance();
            }
        });
    }
    pub(super) fn set_mode(self: &Rc<Self>, mode: Mode) {
        let ui = &self.ui;
        ui.canvas.set_mode(mode);
        ui.mode.set_visible(mode != Mode::Single);
        if mode == Mode::Single {
            self.pin.take();
            self.pin_id.set(self.pin_id.get() + 1);
            ui.compare.remove_css_class("on");
        } else {
            ui.compare.add_css_class("on");
            ui.mode.set_label(match mode {
                Mode::Side => "并排",
                Mode::Wipe => "滑杆",
                _ => "闪切",
            });
        }
        self.caption();
        self.zoom_label();
        self.upgrade_detail();
    }
    pub(super) fn compare(self: &Rc<Self>) {
        self.stop_follow();
        if self.pin.borrow().is_some() {
            self.set_mode(Mode::Single);
            self.load_metadata();
            return;
        }
        let Some(f) = self.frame.borrow().clone().filter(|f| !f.animated) else {
            self.ui.note("请先打开一张静态图片");
            return;
        };
        let Some(p) = self.path() else { return };
        self.pin.replace(Some(p.clone()));
        self.ui
            .canvas
            .reference(f.texture.clone(), f.original, f.large.clone());
        self.set_mode(Mode::Side);
        let id = self.pin_id.get();
        // The pinned image is independent of B's navigation epoch. Upgrade its
        // scaled preview once, so A and B are both sharp when zoomed to 1:1.
        if f.original != (f.texture.width(), f.texture.height()) && media::ext(&p) != "svg" {
            self.worker(
                move || media::decode(&p, media::FULL),
                move |v, res| {
                    if v.pin_id.get() != id {
                        return;
                    }
                    match res {
                        Ok(pic) => {
                            let f = Frame::from(pic);
                            v.ui.canvas.reference(f.texture, f.original, f.large);
                        }
                        Err(_) => v.ui.note("A 原图读取失败，保留预览"),
                    }
                },
            );
        }
        self.step(1);
        self.ui
            .note("A 已固定  ·  ← → 换 B  ·  V 切模式  ·  按住 D 看 A");
    }
    pub(super) fn cycle(self: &Rc<Self>) {
        let mode = match self.ui.canvas.mode() {
            Mode::Single => return self.compare(),
            Mode::Side => Mode::Wipe,
            Mode::Wipe => Mode::Blink,
            Mode::Blink => Mode::Side,
        };
        self.set_mode(mode);
        self.ui.note(match mode {
            Mode::Wipe => "拖动分割线  ·  左 A / 右 B",
            Mode::Blink => "按住 D 看 A，松开看 B",
            _ => "并排  ·  左 A / 右 B",
        });
    }
    pub(super) fn load_metadata(self: &Rc<Self>) {
        let body = &self.ui.metadata;
        while let Some(child) = body.first_child() {
            body.remove(&child);
        }
        self.ui.info.vadjustment().set_value(0.);
        if !self.ui.info.is_visible() {
            return;
        }
        let Some(path) = self
            .path()
            .filter(|p| matches!(media::ext(p).as_str(), "png" | "apng"))
        else {
            return;
        };
        let id = self.generation();
        let pin_id = self.pin_id.get();
        let pinned = self.pin.borrow().clone().filter(|p| p != &path);
        self.worker(
            move || {
                let a = pinned.as_ref().and_then(|p| metadata::read(p));
                (metadata::read(&path), a, pinned.is_some())
            },
            move |v, (result, a, comparing)| {
                if v.generation() != id || v.pin_id.get() != pin_id || !v.ui.info.is_visible() {
                    return;
                }
                let body = &v.ui.metadata;
                if body.first_child().is_some() {
                    return;
                }
                match result {
                    Some(data) if data.raw.is_empty() => notice(body, "未找到 ComfyUI 生成信息"),
                    Some(data) => {
                        if comparing {
                            comparison(body, a.as_ref(), &data);
                        }
                        populate(body, data, comparing);
                    }
                    None => notice(body, "无法读取 PNG 生成信息"),
                }
            },
        );
    }
    pub(super) fn copy_video(&self) {
        let active = self.stream.borrow();
        let Some(m) = active
            .as_ref()
            .filter(|m| m.intrinsic_width() > 0 && m.intrinsic_height() > 0 && m.error().is_none())
        else {
            self.ui.note("视频帧尚未就绪");
            return;
        };
        // Freeze the current paintable, not a seek to an approximate timestamp.
        // Capture before any canvas transform, chrome, comparison or opacity.
        let image = m.current_image();
        let (w, h) = (m.intrinsic_width(), m.intrinsic_height());
        let texture = image.downcast_ref::<gdk::Texture>().cloned().or_else(|| {
            let snapshot = gtk::Snapshot::new();
            image.snapshot(&snapshot, w as f64, h as f64);
            let node = snapshot.to_node()?;
            let r = self.window.upgrade()?.renderer()?;
            Some(r.render_texture(
                &node,
                Some(&gtk::graphene::Rect::new(0., 0., w as f32, h as f32)),
            ))
        });
        if let Some(tex) = texture {
            self.ui.canvas.clipboard().set_texture(&tex);
            self.ui.note(&format!(
                "已复制当前帧  ·  {} × {}",
                tex.width(),
                tex.height()
            ));
        } else {
            self.ui.note("当前帧不可用");
        }
    }
}

fn paragraph(text: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.set_xalign(0.);
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    l.set_max_width_chars(30);
    l.set_selectable(true);
    l
}
fn copy_button(title: &str, text: String) -> gtk::Button {
    let b = gtk::Button::with_label(title);
    b.set_focusable(false);
    b.connect_clicked(move |b| {
        b.clipboard().set_text(&text);
        let restore = b.label().unwrap_or_default();
        if restore == "已复制" {
            return;
        }
        b.set_label("已复制");
        let weak = b.downgrade();
        glib::timeout_add_local_once(Duration::from_millis(1100), move || {
            if let Some(b) = weak.upgrade() {
                b.set_label(&restore);
            }
        });
    });
    b
}
fn notice(body: &gtk::Box, text: &str) {
    let l = paragraph(text);
    l.add_css_class("param-key");
    body.append(&l);
}
fn comparison(body: &gtk::Box, a: Option<&metadata::Metadata>, b: &metadata::Metadata) {
    body.append(&gtk::Separator::new(Horizontal));
    let title = paragraph("A / B 差异");
    title.add_css_class("section-title");
    body.append(&title);
    let Some(a) = a.filter(|a| !a.fields.is_empty() && !b.fields.is_empty()) else {
        notice(body, "缺少可比较的生成信息");
        return;
    };
    let changes = a.changes(b);
    if changes.is_empty() {
        notice(body, "已解析的参数与提示词相同");
    }
    for change in changes {
        notice(body, change.name);
        for (side, class, text) in [("A −", "diff-a", change.a), ("B +", "diff-b", change.b)] {
            if !text.is_empty() {
                let mut visible: String = text.chars().take(1024).collect();
                if visible.len() < text.len() {
                    visible.push('…');
                }
                let label = paragraph(&format!("{side}  {visible}"));
                label.add_css_class(class);
                body.append(&label);
            }
        }
    }
}
fn populate(body: &gtk::Box, data: metadata::Metadata, comparing: bool) {
    body.append(&gtk::Separator::new(Horizontal));
    let line = gtk::Box::new(Horizontal, 8);
    let title = gtk::Label::new(Some(if comparing {
        "B  ·  ComfyUI"
    } else {
        "ComfyUI"
    }));
    title.add_css_class("section-title");
    title.set_xalign(0.);
    title.set_hexpand(true);
    line.append(&title);
    let recipe = data.recipe();
    if !recipe.is_empty() {
        line.append(&copy_button("复制配方", recipe));
    }
    body.append(&line);
    if data.used_workflow {
        notice(body, "已从 workflow 补充生成信息");
    }
    if data.positive.is_none() && data.negative.is_none() && data.candidates.is_empty() {
        notice(
            body,
            if data.fields.is_empty() {
                "已找到生成信息，暂不支持解析此工作流"
            } else {
                "已读取生成参数，未能解析提示词"
            },
        );
    }
    // Keep the per-image inputs above the fold when stepping through a batch.
    for (_, seed) in data.fields.iter().filter(|(key, _)| *key == "Seed") {
        parameter_row(body, "Seed", seed);
    }
    if data.positive.is_none() && data.negative.is_some() {
        notice(body, "未能解析正向提示词");
    }
    for (name, prompt) in [("正向提示词", data.positive), ("负向提示词", data.negative)] {
        if let Some(text) = prompt {
            prompt_row(body, name, text);
        }
    }
    for (key, value) in data.fields.iter().filter(|(key, _)| *key != "Seed") {
        parameter_row(body, key, value);
    }
    if !data.candidates.is_empty() {
        body.append(&gtk::Separator::new(Horizontal));
        notice(body, "以下文本仅供参考，无法确认用途或正负方向。");
        let multiple = data.candidates.len() > 1;
        for (i, text) in data.candidates.into_iter().enumerate() {
            let title = if multiple {
                format!("候选提示词 {}", i + 1)
            } else {
                "候选提示词".into()
            };
            prompt_row(body, &title, text);
        }
    }
    let raw = gtk::Expander::new(Some("原始元数据"));
    raw.add_css_class("raw-metadata");
    let buttons = gtk::Box::new(gtk::Orientation::Vertical, 5);
    buttons.set_margin_top(6);
    for (k, text) in data.raw {
        buttons.append(&copy_button(&format!("复制 {k} JSON"), text));
    }
    raw.set_child(Some(&buttons));
    body.append(&raw);
}
fn parameter_row(body: &gtk::Box, key: &str, value: &str) {
    let row = gtk::Box::new(Horizontal, 10);
    let l = gtk::Label::new(Some(key));
    l.set_width_chars(7);
    l.set_xalign(0.);
    l.add_css_class("param-key");
    row.append(&l);
    let value = paragraph(value);
    value.add_css_class("param-value");
    row.append(&value);
    body.append(&row);
}
fn prompt_row(body: &gtk::Box, name: &str, text: String) {
    let line = gtk::Box::new(Horizontal, 8);
    let label = gtk::Label::new(Some(name));
    label.set_xalign(0.);
    label.set_hexpand(true);
    label.add_css_class("section-title");
    line.append(&label);
    let visible: String = text.chars().take(4096).collect();
    let content = if visible.is_empty() {
        "（空）".to_owned()
    } else if visible.len() < text.len() {
        format!("{visible}…（复制可取全文）")
    } else {
        visible
    };
    line.append(&copy_button("复制", text));
    body.append(&line);
    let l = paragraph(&content);
    l.add_css_class("prompt");
    body.append(&l);
}
