use crate::{canvas::Canvas, viewer::Viewer};
use gtk::{
    glib,
    prelude::*,
    Align,
    Orientation::{Horizontal, Vertical},
};
use std::rc::Rc;

pub struct Ui {
    pub root: gtk::Overlay,
    pub canvas: Canvas,
    pub title: gtk::Label,
    pub index: gtk::Label,
    pub copy_png: gtk::Button,
    pub bar_zone: gtk::Box,
    pub tools: gtk::Box,
    pub zoom: gtk::Button,
    pub film: gtk::Box,
    pub left: gtk::Button,
    pub right: gtk::Button,
    pub info: gtk::ScrolledWindow,
    pub basic: gtk::Label,
    pub metadata: gtk::Box,
    pub opacity: gtk::Scale,
    pub opacity_value: gtk::Label,
    pub whole: gtk::CheckButton,
    pub auto_mute: gtk::CheckButton,
    pub appearance: gtk::CssProvider,
    pub compare: gtk::Button,
    pub mode: gtk::Button,
    pub message: gtk::Label,
    pub toast: gtk::Label,
    pub search: gtk::Entry,
    pub video: gtk::Box,
    pub play: gtk::Button,
    pub mute: gtk::Button,
    pub volume: gtk::Scale,
    pub seek: gtk::Scale,
    pub time: gtk::Label,
    pub repeat: gtk::Button,
    pub peek: gtk::Picture,
    pub menu: gtk::Popover,
    pub external: gtk::Box,
    pub actions: Vec<(gtk::Button, &'static str)>,
}
// Keep the hit area allocated while its contents are transparent. Showing a
// control must not move the pointer boundary and generate another enter/leave.
fn hover_controls(zone: &impl IsA<gtk::Widget>, content: &gtk::Box, intro: bool) {
    let motion = gtk::EventControllerMotion::new();
    motion.set_propagation_phase(gtk::PropagationPhase::Capture);
    let target = content.downgrade();
    motion.connect_contains_pointer_notify(move |m| {
        if let Some(content) = target.upgrade() {
            content.set_opacity(if m.contains_pointer() { 1. } else { 0. });
        }
    });
    if intro {
        let target = content.downgrade();
        let hover = motion.downgrade();
        glib::timeout_add_local_once(std::time::Duration::from_millis(1500), move || {
            if let (Some(content), Some(m)) = (target.upgrade(), hover.upgrade()) {
                if !m.contains_pointer() {
                    content.set_opacity(0.);
                }
            }
        });
    } else {
        content.set_opacity(0.);
    }
    zone.add_controller(motion);
}
fn group(style: &str) -> gtk::Box {
    let b = gtk::Box::new(Horizontal, 3);
    b.add_css_class("glass");
    b.add_css_class(style);
    b.set_valign(Align::Center);
    b.set_halign(Align::Center);
    b
}
fn label(style: &str) -> gtk::Label {
    let l = gtk::Label::new(None);
    l.add_css_class(style);
    l
}
fn separator(b: &gtk::Box) {
    b.append(&gtk::Separator::new(Vertical));
}
fn scale(end: f64, width: i32) -> gtk::Scale {
    let s = gtk::Scale::with_range(Horizontal, 0., end, 0.001);
    s.set_width_request(width);
    s.set_valign(Align::Center);
    s.set_draw_value(false);
    s.set_focusable(false);
    s
}
impl Ui {
    pub fn menu_button(name: &str, key: &str) -> gtk::Button {
        let b = gtk::Button::new();
        b.set_focusable(false);
        b.set_tooltip_text(Some(name));
        let row = gtk::Box::new(Horizontal, 30);
        let caption = gtk::Label::new(Some(name));
        caption.set_hexpand(true);
        caption.set_xalign(0.);
        row.append(&caption);
        let hint = label("muted");
        hint.set_label(key);
        row.append(&hint);
        b.set_child(Some(&row));
        b
    }
    pub fn new() -> Self {
        let canvas = Canvas::new();
        let root = gtk::Overlay::new();
        root.set_child(Some(&canvas));
        root.add_css_class("stage");
        root.set_overflow(gtk::Overflow::Hidden);
        let appearance = gtk::CssProvider::new();
        gtk::style_context_add_provider_for_display(
            &gtk::gdk::Display::default().unwrap(),
            &appearance,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
        );
        let overlay = |w: &gtk::Widget, x, y| {
            w.set_halign(x);
            w.set_valign(y);
            root.add_overlay(w);
        };
        let menu = gtk::Popover::new();
        menu.add_css_class("hview-menu");
        menu.set_has_arrow(false);
        menu.set_parent(&canvas);
        let mut actions = vec![];
        let mut button = |parent: Option<&gtk::Box>, key, icon: &str, tip: &str| {
            let b = if let Some(caption) = icon.strip_prefix(':') {
                gtk::Button::with_label(caption)
            } else {
                gtk::Button::from_icon_name(icon)
            };
            b.set_tooltip_text(Some(tip));
            b.set_focusable(false);
            if let Some(p) = parent {
                p.append(&b);
            }
            actions.push((b.clone(), key));
            b
        };
        let message = label("message");
        message.set_can_target(false);
        message.set_justify(gtk::Justification::Center);
        message.set_wrap(true);
        message.set_max_width_chars(44);
        overlay(message.upcast_ref(), Align::Center, Align::Center);
        let header = gtk::WindowHandle::new();
        let top = gtk::Box::new(Horizontal, 10);
        top.add_css_class("hview-header");
        header.set_child(Some(&top));
        hover_controls(&header, &top, true);
        let caption = group("caption");
        let title = label("name");
        title.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        title.set_max_width_chars(48);
        title.set_hexpand(false);
        let index = label("muted");
        caption.append(&title);
        caption.append(&index);
        top.append(&caption);
        let space = gtk::Box::new(Horizontal, 0);
        space.set_hexpand(true);
        top.append(&space);
        let chrome = group("chrome");
        top.append(&chrome);
        let copy_png = button(
            Some(&chrome),
            "copy",
            ":复制为 PNG",
            "按原始尺寸复制为 PNG  Ctrl+C",
        );
        button(
            Some(&chrome),
            "menu",
            "view-more-horizontal-symbolic",
            "更多操作 / 右键",
        );
        button(
            Some(&chrome),
            "info",
            "dialog-information-symbolic",
            "文件信息  I",
        );
        button(
            Some(&chrome),
            "theme",
            "weather-clear-symbolic",
            "切换深浅色  T",
        );
        separator(&chrome);
        button(Some(&chrome), "min", "window-minimize-symbolic", "最小化");
        button(
            Some(&chrome),
            "max",
            "window-maximize-symbolic",
            "最大化 / 还原",
        );
        button(Some(&chrome), "close", "window-close-symbolic", "关闭  Esc").add_css_class("close");
        overlay(header.upcast_ref(), Align::Fill, Align::Start);
        let info = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::External)
            .propagate_natural_height(true)
            .max_content_height(580)
            .build();
        info.add_css_class("details");
        let body = gtk::Box::new(Vertical, 12);
        // With horizontal scrolling disabled, GTK measures the child, not
        // min_content_width. A wrapping label alone can shrink to one glyph.
        body.set_width_request(276);
        let basic = label("basic");
        basic.set_selectable(true);
        basic.set_wrap(true);
        basic.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        basic.set_max_width_chars(32);
        basic.set_xalign(0.);
        let metadata = gtk::Box::new(Vertical, 9);
        body.append(&basic);
        body.append(&metadata);
        // Wrapped prompts can overflow the box's minimum height. Include
        // their natural height in the scroll range even without a scrollbar.
        let viewport = gtk::Viewport::default();
        viewport.set_vscroll_policy(gtk::ScrollablePolicy::Natural);
        viewport.set_child(Some(&body));
        info.set_child(Some(&viewport));
        info.add_css_class("glass");
        info.set_visible(false);
        overlay(info.upcast_ref(), Align::End, Align::Start);
        let left = button(None, "prev", "go-previous-symbolic", "上一个  ←");
        let right = button(None, "next", "go-next-symbolic", "下一个  →");
        for (b, a) in [(&left, Align::Start), (&right, Align::End)] {
            b.add_css_class("edge");
            b.add_css_class("glass");
            b.set_visible(false);
            overlay(b.upcast_ref(), a, Align::Center);
        }
        let bottom = gtk::Box::new(Vertical, 0);
        let bar_zone = gtk::Box::new(Horizontal, 0);
        bar_zone.set_halign(Align::Center);
        bar_zone.add_css_class("bar-zone");
        let bar = group("bar");
        let prev = button(Some(&bar), "prev", "go-previous-symbolic", "上一个  ←");
        prev.add_css_class("nav");
        separator(&bar);
        let tools = gtk::Box::new(Horizontal, 2);
        button(Some(&tools), "out", "zoom-out-symbolic", "缩小  −");
        let zoom = button(Some(&tools), "fit", ":适应", "适应窗口  0");
        zoom.add_css_class("value");
        button(Some(&tools), "in", "zoom-in-symbolic", "放大  +");
        button(Some(&tools), "actual", ":1:1", "实际像素  1");
        button(
            Some(&tools),
            "rotate",
            "object-rotate-right-symbolic",
            "顺时针旋转  R",
        );
        let compare = button(
            Some(&tools),
            "compare",
            "view-dual-symbolic",
            "将当前图片设为 A / 结束对比   A",
        );
        let mode = button(
            Some(&tools),
            "mode",
            ":并排",
            "切换并排、滑杆、闪切   V  ·  按住 D 查看 A",
        );
        mode.set_visible(false);
        bar.append(&tools);
        let video = gtk::Box::new(Horizontal, 3);
        bar.append(&video);
        video.set_visible(false);
        let play = button(
            Some(&video),
            "play",
            "media-playback-start-symbolic",
            "播放 / 暂停  Space",
        );
        let seek = scale(1., 216);
        video.append(&seek);
        let time = label("time");
        video.append(&time);
        let repeat = button(
            Some(&video),
            "loop",
            "media-playlist-repeat-symbolic",
            "循环播放",
        );
        let mute = button(
            Some(&video),
            "mute",
            "audio-volume-muted-symbolic",
            "静音  M",
        );
        let volume = scale(1., 64);
        volume.set_value(0.65);
        video.append(&volume);
        separator(&bar);
        button(Some(&bar), "film", "view-grid-symbolic", "缩略图  Tab");
        button(
            Some(&bar),
            "fullscreen",
            "view-fullscreen-symbolic",
            "全屏  F",
        );
        separator(&bar);
        button(Some(&bar), "next", "go-next-symbolic", "下一个  →");
        bar_zone.append(&bar);
        hover_controls(&bar_zone, &bar, false);
        bottom.append(&bar_zone);
        let film = group("film");
        film.set_visible(false);
        bottom.append(&film);
        overlay(bottom.upcast_ref(), Align::Center, Align::End);
        let toast = label("toast");
        toast.add_css_class("glass");
        toast.set_visible(false);
        toast.set_can_target(false);
        overlay(toast.upcast_ref(), Align::Center, Align::Start);
        let search = gtk::Entry::builder()
            .placeholder_text("搜索正向提示词  ·  Enter 筛选，Esc 取消")
            .width_chars(36)
            .margin_top(78)
            .visible(false)
            .build();
        search.add_css_class("glass");
        overlay(search.upcast_ref(), Align::Center, Align::Start);
        let peek = gtk::Picture::new();
        peek.set_can_target(false);
        peek.set_visible(false);
        peek.set_size_request(192, 108);
        peek.add_css_class("peek");
        overlay(peek.upcast_ref(), Align::Center, Align::End);
        let choices = gtk::Box::new(Vertical, 1);
        choices.add_css_class("menu");
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::External)
            .propagate_natural_height(true)
            .propagate_natural_width(true)
            .max_content_height(540)
            .child(&choices)
            .build();
        menu.set_child(Some(&scroll));
        let opacity_row = gtk::Box::new(Horizontal, 8);
        opacity_row.add_css_class("opacity-row");
        let opacity = gtk::Scale::with_range(Horizontal, 0.25, 1., 0.01);
        opacity.set_draw_value(false);
        opacity.set_hexpand(true);
        opacity.set_width_request(132);
        let opacity_value = label("opacity-value");
        opacity_value.set_width_chars(5);
        opacity_row.append(&gtk::Label::new(Some("不透明度")));
        opacity_row.append(&opacity);
        opacity_row.append(&opacity_value);
        choices.append(&opacity_row);
        let whole = gtk::CheckButton::with_label("画面同步透明");
        let auto_mute = gtk::CheckButton::with_label("新视频自动静音");
        auto_mute.set_tooltip_text(Some("从下一条视频生效；按 M 切换当前视频静音"));
        for option in [&whole, &auto_mute] {
            option.add_css_class("menu-option");
            choices.append(option);
        }
        choices.append(&gtk::Separator::new(Horizontal));
        let external = gtk::Box::new(Vertical, 1);
        external.set_visible(false);
        for (action, name, key) in [
            ("open", "打开…", "Ctrl+O"),
            ("folder", "所在目录", "Ctrl+E"),
            ("copy", "复制图片 / 当前帧", "Ctrl+C"),
            ("compare", "固定 A / 退出对比", "A"),
            ("mark", "标记 / 取消标记", "S"),
            ("marked", "只看标记 / 显示全部", "Shift+S"),
            ("copy-marked", "复制已标记文件", "Ctrl+Shift+S"),
            ("search", "搜索正向提示词", "Ctrl+F"),
            ("same", "相同正向词 / 显示全部", "G"),
            ("follow", "跟随 / 停止跟随新文件", "Shift+End"),
            ("file", "复制文件", "Ctrl+Alt+C"),
            ("path", "复制路径", "Ctrl+Shift+C"),
            ("lock", "锁定 / 解除缩放", "L"),
            ("flip", "水平翻转", "H"),
            ("back", "透明图背景", "B"),
            ("trash", "移入回收站", "Del"),
            ("help", "快捷键帮助", "F1  /  ?"),
        ] {
            if action == "help" {
                choices.append(&gtk::Separator::new(Horizontal));
            }
            let b = Self::menu_button(name, key);
            choices.append(&b);
            actions.push((b, action));
            if action == "folder" {
                choices.append(&external);
            }
        }
        Self {
            root,
            canvas,
            title,
            index,
            copy_png,
            bar_zone,
            tools,
            zoom,
            film,
            left,
            right,
            info,
            basic,
            metadata,
            opacity,
            opacity_value,
            whole,
            auto_mute,
            appearance,
            compare,
            mode,
            message,
            toast,
            search,
            video,
            play,
            mute,
            volume,
            seek,
            time,
            repeat,
            peek,
            menu,
            external,
            actions,
        }
    }
    pub fn connect(&self, v: &Rc<Viewer>) {
        for (btn, action) in &self.actions {
            let weak = Rc::downgrade(v);
            let a = *action;
            btn.connect_clicked(move |_| {
                if let Some(v) = weak.upgrade() {
                    v.menu_close();
                    v.action(a)
                }
            });
        }
    }
    pub fn note(&self, text: &str) {
        self.toast.set_label(text);
        self.toast.set_visible(true);
        let weak = self.toast.downgrade();
        let text = text.to_string();
        glib::timeout_add_local_once(std::time::Duration::from_millis(1400), move || {
            if let Some(l) = weak.upgrade() {
                if l.text() == text {
                    l.set_visible(false);
                }
            }
        });
    }
}
