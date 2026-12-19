//! A directory (or explicit file selection) and its transient review state.
//! `Viewer::list` is always the visible subset, shared by navigation and the strip.
use super::*;
use crate::metadata;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Default, PartialEq)]
enum Filter {
    #[default]
    All,
    Marked,
    Contains(String),
    Same(String),
}

#[derive(Default)]
pub(super) struct Review {
    dir: RefCell<Option<PathBuf>>,
    monitor: RefCell<Option<gio::FileMonitor>>,
    scan_id: Cell<u64>,
    pending: RefCell<Vec<PathBuf>>,
    follow: Cell<bool>,
    files: RefCell<Vec<PathBuf>>,
    marked: RefCell<HashSet<PathBuf>>,
    filter: RefCell<Filter>,
    // Remember only match bits for the active query, never prompts or PNGs.
    matches: RefCell<HashMap<PathBuf, bool>>,
    query_id: Arc<AtomicU64>,
}

impl Review {
    pub(super) fn marked(&self, p: &Path) -> bool {
        self.marked.borrow().contains(p)
    }
    pub(super) fn status(&self, p: &Path) -> String {
        let mut status = String::new();
        if self.marked(p) {
            status.push_str("  ★");
        }
        if self.follow.get() {
            status.push_str("  ·  跟随");
        }
        status.push_str(match *self.filter.borrow() {
            Filter::All => "",
            Filter::Marked => "  ·  已标记",
            Filter::Same(_) => "  ·  同词",
            Filter::Contains(_) => "  ·  搜索",
        });
        status
    }
    pub(super) fn filtered(&self) -> bool {
        *self.filter.borrow() != Filter::All
    }
    pub(super) fn following(&self) -> bool {
        self.follow.get()
    }
    fn reset_filter(&self) {
        self.query_id.fetch_add(1, Ordering::Relaxed);
        self.matches.borrow_mut().clear();
        self.filter.replace(Filter::All);
    }
    fn visible(&self) -> Vec<PathBuf> {
        let filter = self.filter.borrow();
        let marked = self.marked.borrow();
        let matches = self.matches.borrow();
        self.files
            .borrow()
            .iter()
            .filter(|p| match *filter {
                Filter::All => true,
                Filter::Marked => marked.contains(*p),
                _ => matches.get(*p) == Some(&true),
            })
            .cloned()
            .collect()
    }
}

impl Viewer {
    pub(super) fn open_collection(self: &Rc<Self>, paths: Vec<PathBuf>, dir: Option<PathBuf>) {
        let r = &self.review;
        r.reset_filter();
        r.follow.set(false);
        r.pending.borrow_mut().clear();
        r.scan_id.set(r.scan_id.get() + 1);
        if let Some(m) = r.monitor.take() {
            m.cancel();
        }
        if dir.is_none() || *r.dir.borrow() != dir {
            r.marked.borrow_mut().clear();
        }
        r.dir.replace(dir.clone());
        r.files.replace(paths.clone());
        self.list.replace(paths);
        self.index.set(0);
        self.show();
        let Some(dir) = dir else { return };
        // Subscribe before the first scan so arrivals during startup aren't lost.
        if let Ok(monitor) = gio::File::for_path(&dir)
            .monitor_directory(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
        {
            let weak = Rc::downgrade(self);
            monitor.connect_changed(move |_, file, _, event| {
                use gio::FileMonitorEvent::*;
                if !matches!(event, Created | Deleted | ChangesDoneHint) {
                    return;
                }
                let Some(p) = file.path().filter(|p| media::supported(p)) else {
                    return;
                };
                if let Some(v) = weak.upgrade() {
                    v.review.pending.borrow_mut().push(p);
                    v.rescan(180);
                }
            });
            r.monitor.replace(Some(monitor));
        } else {
            self.ui.note("无法监听目录，按 F5 手动刷新");
        }
        self.rescan(0);
    }

    pub(super) fn refresh_collection(self: &Rc<Self>) {
        if self.review.dir.borrow().is_some() {
            self.review.matches.borrow_mut().clear();
            self.strip_cache.borrow_mut().clear();
            self.rescan(0);
        }
    }

    // Navigation epochs change on every arrow key; a scan belongs to the
    // directory instead. Only the newest scan can replace its contents.
    pub(super) fn rescan(self: &Rc<Self>, delay: u64) {
        let Some(dir) = self.review.dir.borrow().clone() else {
            return;
        };
        let seq = self.review.scan_id.get() + 1;
        self.review.scan_id.set(seq);
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_millis(delay), move || {
            let Some(v) = weak.upgrade().filter(|v| v.review.scan_id.get() == seq) else {
                return;
            };
            v.worker(
                move || media::scan(&dir),
                move |v, files| {
                    if v.review.scan_id.get() == seq {
                        v.apply_scan(files);
                    }
                },
            );
        });
    }

    fn apply_scan(self: &Rc<Self>, files: Vec<PathBuf>) {
        let r = &self.review;
        let changed = r.pending.take();
        let present: HashSet<_> = files.iter().collect();
        // Explicitly opened hidden files and symlinks aren't in directory scans.
        if r.files.borrow().len() == 1
            && self
                .path()
                .is_some_and(|p| !present.contains(&p) && p.is_file())
        {
            return;
        }
        r.marked.borrow_mut().retain(|p| present.contains(p));
        let latest = if r.follow.get() {
            let old = r.files.borrow();
            changed
                .iter()
                .rev()
                .find(|p| present.contains(*p) && !old.contains(*p))
                .cloned()
        } else {
            None
        };
        let dirty: HashSet<_> = changed.iter().collect();
        r.matches
            .borrow_mut()
            .retain(|p, _| present.contains(p) && !dirty.contains(p));
        self.strip_cache
            .borrow_mut()
            .retain(|(p, ..)| present.contains(p) && !dirty.contains(p));
        r.files.replace(files);
        if matches!(*r.filter.borrow(), Filter::Contains(_) | Filter::Same(_)) {
            self.match_prompts();
        } else {
            self.rebuild(latest, self.index.get());
        }
    }

    // Keep looking at the same path even if inserts shift every index. Avoid
    // restarting video, zoom, decoding or the info panel on an unrelated event.
    fn rebuild(self: &Rc<Self>, preferred: Option<PathBuf>, fallback: usize) {
        let r = &self.review;
        let mut files = r.visible();
        let empty_filter = files.is_empty() && r.filtered();
        if empty_filter {
            r.reset_filter();
            files = r.visible();
        }
        let current = self.path();
        let wanted = preferred.as_ref().or(current.as_ref());
        let mut index = wanted
            .and_then(|p| files.iter().position(|q| q == p))
            .unwrap_or_else(|| fallback.min(files.len().saturating_sub(1)));
        if let Some(a) = self.pin.borrow().as_ref() {
            if let Some(i) = (index..files.len())
                .chain(0..index)
                .find(|&i| &files[i] != a && !media::video(&files[i]))
            {
                index = i;
            }
        }
        self.index.set(index);
        self.list.replace(files);
        let next = self.path();
        if next.is_none() || next != current {
            self.show();
            if next.is_none() {
                self.ui.message.set_label("此目录没有可查看的图片或视频");
            }
        } else {
            self.caption();
            self.strip();
            self.prefetch();
        }
        if empty_filter {
            self.ui.note("筛选为空，已显示全部");
        }
    }

    pub(super) fn removed(self: &Rc<Self>, p: &Path) {
        let r = &self.review;
        r.files.borrow_mut().retain(|q| q != p);
        r.marked.borrow_mut().remove(p);
        r.matches.borrow_mut().remove(p);
        self.cache.borrow_mut().remove(p);
        self.strip_cache.borrow_mut().retain(|(q, ..)| q != p);
        self.rebuild(None, self.index.get());
        self.rescan(180);
    }
    pub(super) fn stop_follow(&self) {
        if self.review.follow.replace(false) {
            self.caption();
            self.ui.note("已停止跟随");
        }
    }
    pub(super) fn jump_end(self: &Rc<Self>, follow: bool) {
        if follow {
            if self.review.follow.get() {
                return self.stop_follow();
            }
            if self.review.monitor.borrow().is_none()
                || self.review.filtered()
                || self.pin.borrow().is_some()
            {
                self.ui.note("请在未筛选的目录中开启跟随，先退出对比");
                return;
            }
            self.review.follow.set(true);
        }
        let pin = self.pin.borrow();
        let index = self
            .list
            .borrow()
            .iter()
            .rposition(|p| pin.as_ref().is_none_or(|a| a != p && !media::video(p)));
        drop(pin);
        if let Some(i) = index {
            if self.index.replace(i) != i {
                self.show();
            } else {
                self.caption();
            }
        }
        if follow {
            self.ui.note("跟随新文件  ·  手动翻页停止");
        }
    }
    pub(super) fn toggle_mark(self: &Rc<Self>) {
        let Some(p) = self.path() else { return };
        let r = &self.review;
        let mut marks = r.marked.borrow_mut();
        let on = !marks.remove(&p);
        if on {
            marks.insert(p);
        }
        let count = marks.len();
        drop(marks);
        if *r.filter.borrow() == Filter::Marked {
            self.rebuild(None, self.index.get());
        } else {
            self.caption();
            self.strip();
        }
        let action = if on {
            "★ 已标记"
        } else {
            "已取消标记"
        };
        self.ui.note(&format!("{action}  ·  共 {count} 项"));
    }
    pub(super) fn toggle_marked(self: &Rc<Self>) {
        if *self.review.filter.borrow() == Filter::Marked {
            return self.clear_filter();
        }
        if self.review.marked.borrow().is_empty() {
            self.ui.note("尚无标记  ·  按 S 标记当前文件");
            return;
        }
        self.stop_follow();
        self.review.reset_filter();
        self.review.filter.replace(Filter::Marked);
        self.rebuild(None, 0);
        self.ui.note("只看已标记  ·  Esc 返回全部");
    }
    pub(super) fn marked_files(&self) -> Vec<PathBuf> {
        self.review
            .files
            .borrow()
            .iter()
            .filter(|p| self.review.marked(p))
            .cloned()
            .collect()
    }
    pub(super) fn clear_filter(self: &Rc<Self>) {
        self.review.reset_filter();
        self.rebuild(None, 0);
        self.ui.note("显示全部");
    }

    pub(super) fn close_search(&self) {
        self.ui.search.set_visible(false);
        self.ui.canvas.grab_focus();
    }
    pub(super) fn search(self: &Rc<Self>) {
        self.stop_follow();
        self.ui.toast.set_visible(false);
        self.ui.search.set_visible(true);
        self.ui.search.grab_focus();
        self.ui.search.select_region(0, -1);
    }
    pub(super) fn submit_search(self: &Rc<Self>) {
        let q = self.ui.search.text().trim().to_lowercase();
        self.close_search();
        if q.is_empty() {
            return self.clear_filter();
        }
        self.review.reset_filter();
        self.review.filter.replace(Filter::Contains(q));
        self.match_prompts();
    }
    pub(super) fn same_prompt(self: &Rc<Self>) {
        if matches!(*self.review.filter.borrow(), Filter::Same(_)) {
            return self.clear_filter();
        }
        let Some(p) = self.path() else { return };
        self.stop_follow();
        let id = self.generation();
        let query = self.review.query_id.load(Ordering::Relaxed);
        self.worker(
            move || positive(&p),
            move |v, text| {
                if id != v.generation() || v.review.query_id.load(Ordering::Relaxed) != query {
                    return;
                }
                let Some(text) = text else {
                    v.ui.note("当前文件没有可用的正向提示词");
                    return;
                };
                v.review.reset_filter();
                v.review.filter.replace(Filter::Same(text));
                v.match_prompts();
            },
        );
    }
    fn match_prompts(self: &Rc<Self>) {
        let r = &self.review;
        let gate = r.query_id.clone();
        let id = gate.fetch_add(1, Ordering::Relaxed) + 1;
        let filter = r.filter.borrow().clone();
        let known = r.matches.borrow();
        let pending: Vec<_> = r
            .files
            .borrow()
            .iter()
            .filter(|p| !known.contains_key(*p))
            .cloned()
            .collect();
        let first = known.is_empty();
        drop(known);
        if first {
            self.ui.note("正在检索正向提示词…");
        }
        self.worker(
            move || {
                let mut results = Vec::new();
                for p in pending {
                    if gate.load(Ordering::Relaxed) != id {
                        break;
                    }
                    let hit = positive(&p).is_some_and(|text| match &filter {
                        Filter::Contains(q) => text.to_lowercase().contains(q),
                        Filter::Same(q) => &text == q,
                        _ => false,
                    });
                    results.push((p, hit));
                }
                results
            },
            move |v, results| {
                if v.review.query_id.load(Ordering::Relaxed) != id {
                    return;
                }
                v.review.matches.borrow_mut().extend(results);
                v.rebuild(None, if first { 0 } else { v.index.get() });
                if first && v.review.filtered() {
                    v.ui.note(&format!(
                        "匹配 {} 项  ·  Esc 返回全部",
                        v.list.borrow().len()
                    ));
                }
            },
        );
    }
}

fn positive(p: &Path) -> Option<String> {
    if !matches!(media::ext(p).as_str(), "png" | "apng") {
        return None;
    }
    metadata::read(p)?.positive.filter(|s| !s.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_keep_collection_order_and_marks_are_independent_of_search() {
        let review = Review::default();
        let files: Vec<_> = ["2.png", "9.png", "10.png"].map(PathBuf::from).into();
        review.files.replace(files.clone());
        review
            .marked
            .borrow_mut()
            .extend([files[2].clone(), files[0].clone()]);
        review.filter.replace(Filter::Marked);
        assert_eq!(review.visible(), [files[0].clone(), files[2].clone()]);
        review.filter.replace(Filter::Contains("sky".into()));
        review
            .matches
            .borrow_mut()
            .extend([(files[0].clone(), false), (files[1].clone(), true)]);
        assert_eq!(review.visible(), [files[1].clone()]);
        review.reset_filter();
        assert_eq!(review.visible(), files);
        assert_eq!(review.marked.borrow().len(), 2);
        assert!(review.matches.borrow().is_empty());
    }
}
