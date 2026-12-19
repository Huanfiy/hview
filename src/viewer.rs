use crate::{
    home,
    media::{self, Bounds, Pixels},
    ui::Ui,
};
use gtk::{gdk, gio, glib, prelude::*};
use serde::{Deserialize, Serialize};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

mod controls;
mod features;
mod help;
mod history_buttons;
mod playback;
mod strip;

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Config {
    width: i32,
    height: i32,
    light: bool,
    background: u8,
    cache_mib: usize,
    opacity: f64,
    whole: bool,
    auto_mute: bool,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 820,
            light: false,
            background: 0,
            cache_mib: 256,
            opacity: 1.,
            whole: false,
            auto_mute: true,
        }
    }
}

type DecodeTask = gio::JoinHandle<Option<Result<Pixels, String>>>;

fn decode_task(
    path: PathBuf,
    bounds: Bounds,
    current: impl FnOnce() -> bool + Send + 'static,
) -> DecodeTask {
    gio::spawn_blocking(move || {
        // Include the first image in the foreground limit when navigating rapidly.
        static FOREGROUND: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = FOREGROUND.lock().unwrap();
        current().then(|| media::decode(&path, bounds))
    })
}

pub struct Startup {
    cfg: Config,
    first: Option<(PathBuf, DecodeTask)>,
}

impl Startup {
    pub fn prepare(path: Option<PathBuf>) -> Self {
        let cfg: Config = fs::read_to_string(home().join("config.toml"))
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default();
        let first = path
            .filter(|p| media::supported(p) && !media::video(p) && p.is_file())
            .map(|p| {
                let task = decode_task(p.clone(), (cfg.width, cfg.height), || true);
                (p, task)
            });
        Self { cfg, first }
    }
}

struct Frame {
    texture: gdk::Texture,
    original: Bounds,
    bytes: usize,
    animated: bool,
    large: Option<Rc<Pixels>>,
}
impl From<Pixels> for Frame {
    fn from(p: Pixels) -> Self {
        let crop = p.bytes.len() > 32 * 1024 * 1024 && p.original == (p.w, p.h) && !p.animated;
        Self {
            texture: p.texture(),
            original: p.original,
            bytes: p.bytes.len(),
            animated: p.animated,
            large: crop.then(|| Rc::new(p)),
        }
    }
}
struct Cached {
    path: PathBuf,
    bounds: Bounds,
    frame: Rc<Frame>,
    modified: std::time::SystemTime,
}
#[derive(Default)]
struct Cache {
    items: VecDeque<Cached>,
    used: usize,
}
impl Cache {
    fn remove(&mut self, p: &Path) {
        self.items.retain(|item| {
            if item.path == p {
                self.used -= item.frame.bytes;
                false
            } else {
                true
            }
        });
    }
    fn get(&mut self, p: &Path, bounds: Bounds) -> Option<Rc<Frame>> {
        let pos = self.items.iter().position(|entry| {
            let f = &entry.frame;
            entry.path == p
                && (entry.bounds == bounds || f.original == (f.texture.width(), f.texture.height()))
        })?;
        let item = self.items.remove(pos)?;
        if p.metadata().and_then(|m| m.modified()).ok() != Some(item.modified) {
            self.used -= item.frame.bytes;
            return None;
        }
        let result = item.frame.clone();
        self.items.push_front(item);
        Some(result)
    }
    fn put(&mut self, p: PathBuf, bounds: Bounds, f: Rc<Frame>, limit: usize) {
        if f.bytes > limit || f.animated {
            return;
        }
        let Ok(modified) = p.metadata().and_then(|m| m.modified()) else {
            return;
        };
        self.remove(&p);
        while self.used + f.bytes > limit {
            self.used -= self.items.pop_back().unwrap().frame.bytes;
        }
        self.used += f.bytes;
        self.items.push_front(Cached {
            path: p,
            bounds,
            frame: f,
            modified,
        });
    }
}

pub struct Viewer {
    window: glib::WeakRef<gtk::ApplicationWindow>,
    ui: Ui,
    help: std::cell::OnceCell<help::Help>,
    cfg: RefCell<Config>,
    first: Cell<Option<(PathBuf, DecodeTask)>>,
    list: RefCell<Vec<PathBuf>>,
    index: Cell<usize>,
    direction: Cell<isize>,
    batch: Cell<u64>,
    epoch: Arc<AtomicU64>,
    quality: Cell<u64>,
    cache: RefCell<Cache>,
    frame: RefCell<Option<Rc<Frame>>>,
    watcher: RefCell<Option<gio::FileMonitor>>,
    refresh: Cell<u64>,
    locked: Cell<bool>,
    pin: RefCell<Option<PathBuf>>,
    pin_id: Cell<u64>,
    pointer: Cell<(f64, f64)>,
    last_motion: Cell<Instant>,
    fading: Cell<bool>,
    stream: RefCell<Option<gtk::MediaFile>>,
    muted: Cell<bool>,
    looping: Cell<bool>,
    updating: Cell<bool>,
    strip_id: Cell<u64>,
    strip_cache: RefCell<VecDeque<(PathBuf, gdk::Texture, u32)>>,
    peek_id: Cell<u64>,
    anim: RefCell<Option<glib::JoinHandle<()>>>,
    start: Cell<Instant>,
}

impl Viewer {
    pub fn new(app: &gtk::Application, startup: Option<Startup>) -> Rc<Self> {
        let Startup { cfg, first } = startup.unwrap_or_else(|| Startup::prepare(None));
        let w = gtk::ApplicationWindow::builder()
            .application(app)
            .title("hview")
            .icon_name("hview")
            .default_width(cfg.width)
            .default_height(cfg.height)
            .build();
        w.add_css_class("hview");
        w.set_size_request(490, 300);
        if cfg.light {
            w.add_css_class("light");
        }
        let title = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        title.set_visible(false);
        w.set_titlebar(Some(&title));
        let ui = Ui::new();
        w.set_child(Some(&ui.root));
        ui.canvas.background(cfg.background);
        ui.auto_mute.set_active(cfg.auto_mute);
        let v = Rc::new(Self {
            window: w.downgrade(),
            help: Default::default(),
            ui,
            cfg: RefCell::new(cfg),
            first: Cell::new(first),
            list: Default::default(),
            index: Cell::new(0),
            direction: Cell::new(1),
            batch: Cell::new(0),
            epoch: Default::default(),
            quality: Cell::new(0),
            cache: Default::default(),
            frame: Default::default(),
            watcher: Default::default(),
            refresh: Cell::new(0),
            locked: Cell::new(false),
            pin: Default::default(),
            pin_id: Cell::new(0),
            pointer: Cell::new((0., 0.)),
            last_motion: Cell::new(Instant::now()),
            fading: Cell::new(false),
            stream: Default::default(),
            muted: Cell::new(true),
            looping: Cell::new(true),
            updating: Cell::new(false),
            strip_id: Cell::new(0),
            strip_cache: Default::default(),
            peek_id: Cell::new(0),
            anim: Default::default(),
            start: Cell::new(Instant::now()),
        });
        v.ui.connect(&v);
        v.bind_features();
        v.bind_controls(&w);
        v.bind_playback();
        v.bind_strip();
        let owner = v.clone();
        w.connect_close_request(move |w| {
            owner.epoch.fetch_add(1, Ordering::Relaxed);
            owner.stop();
            let mut cfg = owner.cfg.borrow_mut();
            cfg.auto_mute = owner.ui.auto_mute.is_active();
            if !w.is_fullscreen() && !w.is_maximized() {
                (cfg.width, cfg.height) = w.default_size();
            }
            if let Ok(data) = toml::to_string(&*cfg) {
                let _ = fs::write(home().join("config.toml"), data);
            }
            glib::Propagation::Proceed
        });
        v
    }
    fn generation(&self) -> u64 {
        self.epoch.load(Ordering::Relaxed)
    }
    fn later(self: &Rc<Self>, ms: u64, f: impl FnOnce(Rc<Self>) + 'static) {
        let weak = Rc::downgrade(self);
        let id = self.generation();
        glib::timeout_add_local_once(Duration::from_millis(ms), move || {
            if let Some(v) = weak.upgrade().filter(|v| v.generation() == id) {
                f(v)
            }
        });
    }
    fn worker<T: Send + 'static>(
        self: &Rc<Self>,
        job: impl FnOnce() -> T + Send + 'static,
        then: impl FnOnce(Rc<Self>, T) + 'static,
    ) {
        self.on_ready(gio::spawn_blocking(job), then);
    }
    fn on_ready<T: Send + 'static>(
        self: &Rc<Self>,
        task: gio::JoinHandle<T>,
        then: impl FnOnce(Rc<Self>, T) + 'static,
    ) {
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = task.await;
            if let (Ok(value), Some(v)) = (result, weak.upgrade()) {
                then(v, value)
            }
        });
    }
    fn path(&self) -> Option<PathBuf> {
        self.list.borrow().get(self.index.get()).cloned()
    }
    fn bounds(&self) -> Bounds {
        let c = &self.ui.canvas;
        let mut dims = (c.width(), c.height());
        if dims.0 < 2 {
            let cfg = self.cfg.borrow();
            dims = (cfg.width, cfg.height);
        }
        let scale = c.scale_factor();
        (dims.0 * scale, dims.1 * scale)
    }
    fn trace(&self, what: &str) {
        if std::env::var_os("HVIEW_TRACE").is_some() {
            eprintln!(
                "hview {what} {:.2}ms",
                self.start.get().elapsed().as_secs_f64() * 1e3
            );
        }
    }
    pub fn open(self: &Rc<Self>, mut paths: Vec<PathBuf>) {
        let w = self.window.upgrade().unwrap();
        w.present();
        if self.helping() {
            self.toggle_help();
        }
        self.ui.canvas.grab_focus();
        if paths.is_empty() && self.path().is_some() {
            return;
        }
        self.batch.set(self.batch.get() + 1);
        let batch = self.batch.get();
        self.cache.replace(Cache::default());
        self.strip_cache.borrow_mut().clear();
        let dir = if paths.len() == 1 {
            let p = &paths[0];
            if p.is_dir() {
                Some(paths.remove(0))
            } else {
                p.parent().map(Path::to_path_buf)
            }
        } else {
            None
        };
        paths.retain(|p| p.is_file());
        self.list.replace(paths);
        self.index.set(0);
        self.show();
        if let Some(dir) = dir {
            self.worker(
                move || media::scan(&dir),
                move |v, files| {
                    if v.batch.get() != batch {
                        return;
                    }
                    if let Some(p) = v.path() {
                        if let Some(i) = files.iter().position(|f| *f == p) {
                            v.index.set(i);
                            v.list.replace(files);
                            v.caption();
                            v.strip();
                            v.prefetch();
                        }
                    } else if files.is_empty() {
                        v.ui.message.set_label("此目录没有可查看的图片或视频");
                    } else {
                        v.list.replace(files);
                        v.show();
                    }
                },
            );
        }
    }
    fn caption(&self) {
        let Some(p) = self.path() else { return };
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        if let Some(a) = self.pin.borrow().as_ref() {
            let pinned = a.file_name().unwrap_or_default().to_string_lossy();
            self.ui
                .title
                .set_label(&format!("A  {pinned}    ·    B  {name}"));
        } else {
            self.ui.title.set_label(&name);
        }
        self.ui.index.set_label(&format!(
            "{} / {}",
            self.index.get() + 1,
            self.list.borrow().len()
        ));
        if let Some(w) = self.window.upgrade() {
            w.set_title(Some(&format!("{name} — hview")));
        }
    }
    fn step(self: &Rc<Self>, delta: isize) {
        let n = self.list.borrow().len() as isize;
        if n < 2 {
            return;
        }
        self.direction.set(delta.signum());
        let mut target = self.index.get();
        for _ in 0..n {
            target = (target as isize + delta).rem_euclid(n) as usize;
            let list = self.list.borrow();
            if self
                .pin
                .borrow()
                .as_ref()
                .is_none_or(|a| *a != list[target] && !media::video(&list[target]))
            {
                break;
            }
        }
        if target == self.index.get() {
            return;
        }
        self.index.set(target);
        self.show();
    }
    fn show(self: &Rc<Self>) {
        self.start.set(Instant::now());
        let id = self.epoch.fetch_add(1, Ordering::Relaxed) + 1;
        self.stop();
        self.watcher.take();
        self.frame.take();
        self.ui.message.set_label("");
        self.ui.toast.set_visible(false);
        if self.pin.borrow().is_some() && self.path().is_none_or(|p| media::video(&p)) {
            self.set_mode(crate::canvas::Mode::Single);
        }
        if !self.locked.get() && self.pin.borrow().is_none() {
            self.ui.canvas.set_view(Default::default());
        }
        self.ui.canvas.source(None, 1, 1);
        self.strip();
        let Some(p) = self.path() else {
            self.ui.title.set_label("hview");
            self.ui.index.set_label("");
            self.ui.copy_png.set_visible(false);
            self.ui.message.set_label(
                "拖入图片、视频或文件夹\n\nCtrl + O   打开文件     ·     F1   快捷键帮助",
            );
            self.ui.bar_zone.set_visible(false);
            self.ui.info.set_visible(false);
            if let Some(w) = self.window.upgrade() {
                w.set_title(Some("hview"));
            }
            return;
        };
        self.caption();
        self.watch(&p);
        let video = media::video(&p);
        self.ui.copy_png.set_visible(media::ext(&p) == "svg");
        self.ui.tools.set_visible(!video);
        self.ui.video.set_visible(video);
        self.layout();
        self.ui.bar_zone.set_visible(true);
        self.details();
        self.load_metadata();
        if video {
            self.start_video(p, id);
            return;
        }
        let bounds = self.bounds();
        let cached = self.cache.borrow_mut().get(&p, bounds);
        if let Some(frame) = cached {
            self.apply(frame);
            self.trace("cache-hit");
            self.prefetch();
            self.upgrade_detail();
            return;
        }
        self.load(p.clone(), bounds, false);
        // Let the fit task run first. If it was already ready at startup,
        // don't read and decompress a second, possibly 4K, thumbnail.
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let pending = || {
                weak.upgrade()
                    .filter(|v| v.generation() == id && v.frame.borrow().is_none())
            };
            if pending().is_none() {
                return;
            }
            let Ok(Some(pic)) = gio::spawn_blocking(move || media::hfile_thumb(&p, bounds)).await
            else {
                return;
            };
            if let Some(v) = pending() {
                let k = (bounds.0 as f64 / pic.w as f64).min(bounds.1 as f64 / pic.h as f64);
                v.ui.canvas.source(
                    Some(pic.texture().upcast()),
                    (pic.w as f64 * k) as i32,
                    (pic.h as f64 * k) as i32,
                );
                v.trace("placeholder");
            }
        });
    }
    fn load(self: &Rc<Self>, p: PathBuf, b: Bounds, detail: bool) {
        let id = self.generation();
        let gate = self.epoch.clone();
        let q = self.quality.get();
        let started = Instant::now();
        let first = self.first.take().filter(|(path, _)| !detail && path == &p);
        let (task, decoded_bounds, label) = if let Some((_, task)) = first {
            // The display scale isn't known at registration. Cache the actual
            // request size; upgrade_detail will refine it for HiDPI if needed.
            let cfg = self.cfg.borrow();
            (task, (cfg.width, cfg.height), "startup-decoded")
        } else {
            let task = decode_task(p.clone(), b, move || gate.load(Ordering::Relaxed) == id);
            (task, b, "decoded")
        };
        self.on_ready(task, move |v, res| {
            if v.generation() != id || (detail && q != v.quality.get()) {
                return;
            }
            match res {
                Some(Ok(pixels)) => {
                    let f = Rc::new(Frame::from(pixels));
                    if !detail {
                        v.remember(p.clone(), decoded_bounds, f.clone());
                    }
                    v.apply(f.clone());
                    if !detail {
                        v.trace(label);
                    } else if std::env::var_os("HVIEW_TRACE").is_some() {
                        eprintln!(
                            "hview detail {:.2}ms",
                            started.elapsed().as_secs_f64() * 1e3
                        );
                    }
                    if !detail {
                        if f.animated {
                            v.animate(p);
                        }
                        v.prefetch();
                        v.upgrade_detail();
                    }
                }
                Some(Err(e)) => {
                    if detail {
                        v.ui.note("无法加载更高分辨率");
                    } else {
                        v.ui.canvas.source(None, 1, 1);
                        v.ui.message.set_label(&format!("无法显示图片\n{e}"));
                    }
                }
                None => (),
            }
        });
    }
    fn apply(&self, f: Rc<Frame>) {
        self.ui
            .canvas
            .source(Some(f.texture.clone().upcast()), f.original.0, f.original.1);
        if let Some(p) = &f.large {
            self.ui.canvas.large(p.clone());
        }
        self.frame.replace(Some(f));
        self.zoom_label();
        self.details();
    }
    fn remember(&self, p: PathBuf, b: Bounds, f: Rc<Frame>) {
        self.cache
            .borrow_mut()
            .put(p, b, f, self.cfg.borrow().cache_mib.min(8192) * 1024 * 1024);
    }
    fn prefetch(self: &Rc<Self>) {
        let n = self.list.borrow().len() as isize;
        if n < 2 || self.frame.borrow().is_none() {
            return;
        }
        let id = self.generation();
        let b = self.bounds();
        let gate = self.epoch.clone();
        let mut jobs = vec![];
        for offset in [1, -1, 2] {
            let i =
                (self.index.get() as isize + self.direction.get() * offset).rem_euclid(n) as usize;
            let p = self.list.borrow()[i].clone();
            if i != self.index.get()
                && !jobs.contains(&p)
                && !media::video(&p)
                && self.cache.borrow_mut().get(&p, b).is_none()
            {
                jobs.push(p);
            }
        }
        if jobs.is_empty() {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            // One speculative decode at a time; never queue an entire directory.
            for p in jobs {
                if gate.load(Ordering::Relaxed) != id {
                    break;
                }
                let path = p.clone();
                let epoch = gate.clone();
                let result = gio::spawn_blocking(move || {
                    static SPECULATIVE: std::sync::Mutex<()> = std::sync::Mutex::new(());
                    let _guard = SPECULATIVE.lock().unwrap();
                    if epoch.load(Ordering::Relaxed) != id {
                        return None;
                    }
                    media::decode(&path, b).ok()
                })
                .await;
                if gate.load(Ordering::Relaxed) != id {
                    break;
                }
                if let (Some(v), Ok(Some(pic))) = (weak.upgrade(), result) {
                    v.remember(p, b, Rc::new(pic.into()));
                }
            }
        });
    }
    fn upgrade_detail(self: &Rc<Self>) {
        self.quality.set(self.quality.get() + 1);
        let q = self.quality.get();
        if self.ui.canvas.view().zoom == 0.
            && self
                .frame
                .borrow()
                .as_ref()
                .is_some_and(|f| f.large.is_some())
        {
            if let Some(p) = self.path() {
                let fit = self.cache.borrow_mut().get(&p, self.bounds());
                if let Some(f) = fit.filter(|f| f.large.is_none()) {
                    self.apply(f);
                }
            }
        }
        self.later(95, move |v| {
            if v.quality.get() != q {
                return;
            }
            let Some(p) = v.path() else { return };
            let Some(f) = v.frame.borrow().clone() else {
                return;
            };
            let c = &v.ui.canvas;
            let scale = c.factor() * c.scale_factor() as f64;
            let svg = media::ext(&p) == "svg";
            let desired = if svg { scale } else { scale.min(1.) };
            if desired * f.original.0 as f64 <= f.texture.width() as f64 + 1. || f.animated {
                return;
            }
            let b = if desired >= 1. && !svg {
                media::FULL
            } else {
                (
                    (desired * f.original.0 as f64).ceil().clamp(1., 16384.) as i32,
                    (desired * f.original.1 as f64).ceil().clamp(1., 16384.) as i32,
                )
            };
            v.load(p, b, true);
        });
    }
    fn layout(&self) {
        if let Some(help) = self.help.get() {
            help.resize(self.ui.root.width(), self.ui.root.height());
        }
        let width = self.bounds().0 / self.ui.canvas.scale_factor();
        self.ui
            .compare
            .set_visible(width >= 550 || self.pin.borrow().is_none());
        self.ui
            .info
            .set_max_content_height((self.ui.canvas.height() - 200).clamp(130, 700));
        self.ui.volume.set_visible(width >= 705);
        self.ui.repeat.set_visible(width >= 600);
        self.ui.seek.set_width_request((width - 410).clamp(75, 300));
    }
    fn zoom_label(&self) {
        let c = &self.ui.canvas;
        self.ui.zoom.set_label(&format!(
            "{:.0}%",
            100. * c.factor() * c.scale_factor() as f64
        ));
    }
    fn zoom(self: &Rc<Self>, z: f64, point: Option<(f64, f64)>) {
        let c = &self.ui.canvas;
        let (w, h) = c.pane();
        c.zoom(z, point.unwrap_or((w / 2., h / 2.)));
        self.zoom_label();
        self.upgrade_detail();
    }
    fn details(&self) {
        if !self.ui.info.is_visible() {
            return;
        }
        let Some(p) = self.path() else { return };
        let size = p.metadata().map_or(0, |m| m.len());
        let dim = self
            .frame
            .borrow()
            .as_ref()
            .map(|f| f.original)
            .or_else(|| {
                self.stream
                    .borrow()
                    .as_ref()
                    .map(|m| (m.intrinsic_width(), m.intrinsic_height()))
            });
        let dims = dim.map(|(w, h)| format!("{w} × {h}")).unwrap_or_default();
        self.ui.basic.set_label(&format!(
            "{}\n\n{}    {}\n{:.2} MiB\n\n{}",
            p.file_name().unwrap_or_default().to_string_lossy(),
            media::ext(&p).to_uppercase(),
            dims,
            size as f64 / 1048576.,
            p.parent().unwrap_or(Path::new("")).display()
        ));
    }
}
