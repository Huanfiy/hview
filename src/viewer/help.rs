use super::*;
use gtk::{
    Align,
    Orientation::{Horizontal, Vertical},
};

pub(super) struct Help {
    layer: gtk::Overlay,
    columns: gtk::Box,
    scroll: gtk::ScrolledWindow,
}

fn group(column: &gtk::Box, title: &str, rows: &[(&str, &str)]) {
    let section = gtk::Box::new(Vertical, 6);
    let heading = gtk::Label::new(Some(title));
    heading.set_xalign(0.);
    heading.add_css_class("help-section");
    section.append(&heading);
    for &(description, keys) in rows {
        let row = gtk::Box::new(Horizontal, 5);
        let label = gtk::Label::new(Some(description));
        label.set_xalign(0.);
        label.set_hexpand(true);
        label.set_margin_end(12);
        row.append(&label);
        for text in keys.split('|') {
            let key = gtk::Label::new(Some(text));
            key.add_css_class("keycap");
            row.append(&key);
        }
        section.append(&row);
    }
    column.append(&section);
}

impl Help {
    fn new(v: &Rc<Viewer>) -> Self {
        let layer = gtk::Overlay::new();
        layer.set_visible(false);
        layer.set_cursor_from_name(Some("default"));
        let shade = gtk::Box::new(Vertical, 0);
        shade.add_css_class("help-shade");
        layer.set_child(Some(&shade));
        let panel = gtk::Box::new(Vertical, 0);
        panel.set_halign(Align::Center);
        panel.set_valign(Align::Center);
        panel.add_css_class("help-sheet");
        layer.add_overlay(&panel);
        let title = gtk::Box::new(Horizontal, 10);
        title.add_css_class("help-heading");
        title.append(&gtk::Image::from_icon_name("input-keyboard-symbolic"));
        let heading = gtk::Label::new(Some("快捷键与鼠标操作"));
        heading.set_xalign(0.);
        heading.set_hexpand(true);
        title.append(&heading);
        let esc = gtk::Label::new(Some("Esc 关闭"));
        esc.add_css_class("help-hint");
        title.append(&esc);
        let close = gtk::Button::from_icon_name("window-close-symbolic");
        close.set_tooltip_text(Some("关闭帮助"));
        title.append(&close);
        panel.append(&title);
        let columns = gtk::Box::new(Horizontal, 30);
        columns.add_css_class("help-columns");
        let left = gtk::Box::new(Vertical, 20);
        let right = gtk::Box::new(Vertical, 20);
        for col in [&left, &right] {
            col.set_width_request(308);
            columns.append(col);
        }
        group(
            &left,
            "浏览",
            &[
                ("切换文件", "←|→|PgUp|PgDn"),
                ("用鼠标前后翻阅", "鼠标侧键"),
                ("显示缩略图胶卷", "Tab"),
                ("全屏 / 退出全屏", "双击|F|F11"),
                ("逐层退出，最后关闭窗口", "Esc"),
                ("文件信息 · ComfyUI 参数与配方", "I"),
                ("跳到最后 / 跟随新文件", "End|Shift + End"),
                ("刷新目录", "F5"),
                ("切换深浅主题", "T"),
                ("更多操作 · 不透明度", "右键"),
            ],
        );
        group(
            &left,
            "图片",
            &[
                ("下一张", "Space"),
                ("以指针为中心缩放", "滚轮|+|−"),
                ("平移画面", "左键拖动"),
                ("适应窗口", "0|中键"),
                ("实际像素 1:1", "1"),
                ("跨图锁定缩放和位置", "L"),
                ("旋转 / 水平翻转", "R|H"),
                ("切换透明图片背景", "B"),
            ],
        );
        group(
            &left,
            "选片与检索",
            &[
                ("标记 / 取消标记", "S"),
                ("只看标记 / 显示全部", "Shift + S"),
                ("复制已标记文件", "Ctrl + Shift + S"),
                ("搜索正向提示词", "Ctrl + F"),
                ("相同正向词 / 显示全部", "G"),
                ("退出筛选", "Esc"),
            ],
        );
        group(
            &right,
            "A / B 对比",
            &[
                ("固定当前图为 A / 退出", "A"),
                ("只更换 B", "←|→"),
                ("查看提示词与参数差异", "I"),
                ("切换并排、滑杆、闪切", "V"),
                ("临时只看 A，松开恢复", "按住 D"),
            ],
        );
        group(
            &right,
            "视频",
            &[
                ("播放 / 暂停", "Space"),
                ("后退 / 前进 5 秒", "Shift + ← / →"),
                ("静音 / 取消静音", "M"),
                ("复制原分辨率当前帧", "Ctrl + C"),
            ],
        );
        group(
            &right,
            "文件与窗口",
            &[
                ("打开文件 / 所在目录", "Ctrl + O|Ctrl + E"),
                ("复制原图", "Ctrl + C"),
                ("复制文件", "Ctrl + Alt + C"),
                ("复制路径", "Ctrl + Shift + C"),
                ("直接移入回收站", "Delete"),
                ("关闭窗口", "Q|Ctrl + W"),
                ("快捷键帮助", "F1|?"),
            ],
        );
        let shortcuts: Vec<_> = v.external.iter().filter_map(|a| a.help()).collect();
        if !shortcuts.is_empty() {
            group(&right, "外部动作", &shortcuts);
        }
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::External)
            .propagate_natural_width(true)
            .propagate_natural_height(true)
            .child(&columns)
            .build();
        panel.append(&scroll);
        let weak = Rc::downgrade(v);
        close.connect_clicked(move |_| {
            if let Some(v) = weak.upgrade() {
                v.toggle_help();
            }
        });
        let outside = gtk::GestureClick::new();
        let weak = Rc::downgrade(v);
        outside.connect_released(move |_, _, _, _| {
            if let Some(v) = weak.upgrade() {
                v.toggle_help();
            }
        });
        shade.add_controller(outside);
        v.ui.root.add_overlay(&layer);
        Self {
            layer,
            columns,
            scroll,
        }
    }
    pub(super) fn resize(&self, w: i32, h: i32) {
        let wide = w >= 790;
        self.columns
            .set_orientation(if wide { Horizontal } else { Vertical });
        self.columns.set_homogeneous(wide);
        self.columns.set_spacing(if wide { 36 } else { 20 });
        self.scroll.set_max_content_height((h - 128).max(100));
    }
}

impl Viewer {
    pub(super) fn helping(&self) -> bool {
        self.help.get().is_some_and(|h| h.layer.is_visible())
    }
    pub(super) fn toggle_help(self: &Rc<Self>) {
        let help = self.help.get_or_init(|| Help::new(self));
        if help.layer.is_visible() {
            help.layer.set_visible(false);
            self.ui.canvas.grab_focus();
            return;
        }
        self.menu_close();
        self.ui.canvas.hold(false);
        help.resize(self.ui.root.width(), self.ui.root.height());
        help.scroll.vadjustment().set_value(0.);
        help.layer.set_visible(true);
        help.scroll.grab_focus();
    }
    pub(super) fn scroll_help(&self, key: gdk::Key) {
        let Some(help) = self.help.get() else { return };
        let adj = help.scroll.vadjustment();
        let pos = adj.value();
        adj.set_value(match key {
            gdk::Key::Down => pos + 44.,
            gdk::Key::Up => pos - 44.,
            gdk::Key::Page_Down => pos + adj.page_increment(),
            gdk::Key::Page_Up => pos - adj.page_increment(),
            gdk::Key::Home => adj.lower(),
            gdk::Key::End => adj.upper(),
            _ => return,
        });
    }
}
