use super::*;
use image::AnimationDecoder;
use std::sync::mpsc;

// gtk4-media-gstreamer scans its registry synchronously on the first call.
// Do that once off the UI thread; creating GtkMediaFile stays on GTK's thread.
#[link(
    name = "libgstreamer-1.0.so.0",
    kind = "dylib",
    modifiers = "+verbatim"
)]
extern "C" {
    fn gst_init_check(
        argc: *mut i32,
        argv: *mut *mut *mut std::ffi::c_char,
        error: *mut *mut glib::ffi::GError,
    ) -> i32;
}
fn warm_player() -> bool {
    static READY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // SAFETY: GStreamer permits null option and error pointers; no GTK calls here.
    *READY.get_or_init(|| unsafe {
        gst_init_check(
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        ) != 0
    })
}

fn clock(us: i64) -> String {
    let sec = us.max(0) / 1_000_000;
    format!("{:02}:{:02}", sec / 60, sec % 60)
}
fn frames(p: &Path) -> Option<image::Frames<'static>> {
    let r = std::io::BufReader::new(fs::File::open(p).ok()?);
    Some(match media::ext(p).as_str() {
        "gif" => image::codecs::gif::GifDecoder::new(r).ok()?.into_frames(),
        "webp" => image::codecs::webp::WebPDecoder::new(r).ok()?.into_frames(),
        _ => image::codecs::png::PngDecoder::new(r)
            .ok()?
            .apng()
            .ok()?
            .into_frames(),
    })
}
impl Viewer {
    pub(super) fn animate(self: &Rc<Self>, p: PathBuf) {
        // Backpressure bounds memory no matter how long the animation is.
        let (tx, rx) = mpsc::sync_channel(2);
        std::thread::spawn(move || {
            while let Some(iter) = frames(&p) {
                let mut count = 0;
                for f in iter {
                    let Ok(f) = f else { return };
                    let (ms, den) = f.delay().numer_denom_ms();
                    let buf = f.into_buffer();
                    let pic = Pixels::rgba(buf.width(), buf.height(), buf.into_raw());
                    if tx.send((pic, (ms / den).max(10) as u64)).is_err() {
                        return;
                    }
                    count += 1;
                }
                if count < 2 {
                    return;
                }
            }
        });
        let weak = Rc::downgrade(self);
        let task = glib::spawn_future_local(async move {
            loop {
                let delay = match rx.try_recv() {
                    Ok((pic, ms)) => {
                        let Some(v) = weak.upgrade() else { break };
                        v.ui.canvas
                            .source(Some(pic.texture().upcast()), pic.w, pic.h);
                        ms
                    }
                    Err(mpsc::TryRecvError::Empty) => 6,
                    Err(mpsc::TryRecvError::Disconnected) => break,
                };
                glib::timeout_future(Duration::from_millis(delay)).await;
            }
        });
        self.anim.replace(Some(task));
    }
    pub(super) fn stop(&self) {
        if let Some(task) = self.anim.take() {
            task.abort();
        }
        if let Some(m) = self.stream.take() {
            m.pause();
            self.trace("video-paused");
            // GTK 4.14 tears down a hardware pipeline synchronously. Let the
            // replacement draw first; don't clear a still-starting decoder.
            let delay = if m.is_prepared() { 80 } else { 1650 };
            glib::timeout_add_local_once(Duration::from_millis(delay), move || m.clear());
        }
        self.peek_id.set(self.peek_id.get() + 1);
        self.ui.peek.set_visible(false);
    }
    pub(super) fn start_video(self: &Rc<Self>, p: PathBuf, id: u64) {
        self.ui.time.set_label("00:00 / 00:00");
        self.updating.set(true);
        self.ui.seek.set_value(0.);
        self.updating.set(false);
        // M and the volume slider override only the current video.
        self.muted.set(self.ui.auto_mute.is_active());
        self.video_buttons(false);
        let path = p.clone();
        let bounds = self.bounds();
        self.worker(
            move || media::hfile_thumb(&path, bounds),
            move |v, res| {
                if v.generation() != id {
                    return;
                }
                if let Some(pic) = res {
                    v.cover(pic);
                } else {
                    v.later(35, move |v| {
                        v.worker(
                            move || media::poster(&p, 1280, 0.),
                            move |v, r| {
                                if v.generation() == id {
                                    if let Some(pic) = r {
                                        v.cover(pic);
                                    }
                                }
                            },
                        );
                    });
                }
            },
        );
        self.later(110, move |v| {
            v.worker(warm_player, move |v, ready| {
                if v.generation() == id {
                    if ready {
                        v.play_file(id);
                    } else {
                        v.ui.message.set_label("无法初始化视频后端");
                    }
                }
            })
        });
    }
    fn cover(&self, pic: Pixels) {
        if self
            .stream
            .borrow()
            .as_ref()
            .is_some_and(|m| m.intrinsic_width() > 0 || m.error().is_some())
        {
            return;
        }
        let w = pic.w;
        let h = pic.h;
        let (vw, vh) = self.bounds();
        let k = (vw as f64 / w as f64).min(vh as f64 / h as f64).max(1.);
        self.ui.canvas.source(
            Some(pic.texture().upcast()),
            (w as f64 * k) as i32,
            (h as f64 * k) as i32,
        );
        self.trace("cover");
    }
    fn play_file(self: &Rc<Self>, id: u64) {
        let Some(path) = self.path() else { return };
        let m = gtk::MediaFile::new();
        let weak = Rc::downgrade(self);
        let dims = Cell::new((0, 0));
        m.connect_invalidate_contents(move |m| {
            if let Some(v) = weak.upgrade().filter(|v| v.generation() == id) {
                let (w, h) = (m.intrinsic_width(), m.intrinsic_height());
                if w > 0 && h > 0 && dims.replace((w, h)) != (w, h) {
                    v.ui.canvas.source(Some(m.clone().upcast()), w, h);
                    v.trace("video-frame");
                    v.details();
                } else {
                    v.ui.canvas.queue_draw();
                }
            }
        });
        let weak = Rc::downgrade(self);
        m.connect_error_notify(move |m| {
            if let (Some(v), Some(e)) = (weak.upgrade().filter(|v| v.generation() == id), m.error())
            {
                v.ui.canvas.source(None, 1, 1);
                v.ui.message.set_label(&format!("无法播放视频\n{e}"));
            }
        });
        let weak = Rc::downgrade(self);
        m.connect_playing_notify(move |m| {
            if let Some(v) = weak.upgrade().filter(|v| v.generation() == id) {
                v.video_buttons(m.is_playing());
            }
        });
        let weak = Rc::downgrade(self);
        let last = Cell::new(-1);
        m.connect_timestamp_notify(move |m| {
            if let Some(v) = weak.upgrade().filter(|v| v.generation() == id) {
                let t = m.timestamp();
                let d = m.duration();
                if t <= 0 || d <= 0 || last.get() == t / 100_000 {
                    return;
                }
                if last.replace(t / 100_000) < 0 {
                    v.trace("video-progress");
                }
                v.updating.set(true);
                v.ui.seek.set_value(t as f64 / d as f64);
                v.updating.set(false);
                v.ui.time.set_label(&format!("{} / {}", clock(t), clock(d)));
            }
        });
        self.stream.replace(Some(m.clone()));
        m.set_file(Some(&gio::File::for_path(path)));
        m.set_muted(self.muted.get());
        m.set_volume(self.ui.volume.value());
        m.set_loop(self.looping.get());
        m.play();
    }
    fn video_buttons(&self, playing: bool) {
        self.ui.play.set_icon_name(if playing {
            "media-playback-pause-symbolic"
        } else {
            "media-playback-start-symbolic"
        });
        self.ui.mute.set_icon_name(if self.muted.get() {
            "audio-volume-muted-symbolic"
        } else {
            "audio-volume-high-symbolic"
        });
        if self.looping.get() {
            self.ui.repeat.add_css_class("on")
        } else {
            self.ui.repeat.remove_css_class("on")
        }
    }
    fn set_muted(&self, muted: bool) {
        // Record input even while the video backend is still warming up.
        self.muted.set(muted);
        let active = self.stream.borrow();
        if let Some(m) = active.as_ref() {
            m.set_muted(muted);
        }
        self.video_buttons(active.as_ref().is_some_and(|m| m.is_playing()));
    }
    pub(super) fn play_action(&self, a: &str) {
        if a == "mute" && self.ui.video.is_visible() {
            return self.set_muted(!self.muted.get());
        }
        let active = self.stream.borrow();
        let Some(m) = active.as_ref() else { return };
        match a {
            "play" => m.set_playing(!m.is_playing()),
            "loop" => {
                self.looping.set(!self.looping.get());
                m.set_loop(self.looping.get());
            }
            "rewind" | "forward" if m.is_seekable() => m.seek(
                (m.timestamp() + if a == "rewind" { -5_000_000 } else { 5_000_000 })
                    .clamp(0, m.duration().max(0)),
            ),
            _ => (),
        }
        self.video_buttons(m.is_playing());
    }
    pub(super) fn bind_playback(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.ui.seek.connect_value_changed(move |s| {
            if let Some(v) = weak.upgrade().filter(|v| !v.updating.get()) {
                if let Some(m) = v.stream.borrow().as_ref().filter(|m| m.is_seekable()) {
                    m.seek((m.duration() as f64 * s.value()) as i64);
                }
            }
        });
        let weak = Rc::downgrade(self);
        self.ui.volume.connect_value_changed(move |s| {
            if let Some(v) = weak.upgrade() {
                if let Some(m) = v.stream.borrow().as_ref() {
                    m.set_volume(s.value());
                }
                v.set_muted(false);
            }
        });
        let motion = gtk::EventControllerMotion::new();
        let weak = Rc::downgrade(self);
        motion.connect_motion(move |_, x, _| {
            if let Some(v) = weak.upgrade() {
                let id = v.peek_id.get() + 1;
                v.peek_id.set(id);
                let ratio = (x / v.ui.seek.width() as f64).clamp(0., 1.);
                v.later(180, move |v| {
                    if v.peek_id.get() != id {
                        return;
                    }
                    let Some(p) = v.path() else { return };
                    let Some(d) = v
                        .stream
                        .borrow()
                        .as_ref()
                        .map(|m| m.duration())
                        .filter(|d| *d > 0)
                    else {
                        return;
                    };
                    v.worker(
                        move || media::poster(&p, 192, ratio * d as f64 / 1e6),
                        move |v, pic| {
                            if v.peek_id.get() == id {
                                if let Some(pic) = pic {
                                    v.ui.peek.set_paintable(Some(&pic.texture()));
                                    v.ui.peek.set_visible(true);
                                }
                            }
                        },
                    );
                });
            }
        });
        let weak = Rc::downgrade(self);
        motion.connect_leave(move |_| {
            if let Some(v) = weak.upgrade() {
                v.peek_id.set(v.peek_id.get() + 1);
                v.ui.peek.set_visible(false);
            }
        });
        self.ui.seek.add_controller(motion);
    }
}
