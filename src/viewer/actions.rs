//! `$HVIEW_HOME/actions/<id>/action.toml` declares a trusted action: `name`, `exec`
//! (relative to the manifest or absolute), optional `extensions`, GTK `shortcut`,
//! and `probe = true` to hide the menu item unless `exec probe PATH` exits 0.
//! Shortcuts skip probing: `exec run PATH` must validate the file itself.
//! First line of stdout (success) or stderr (failure) becomes a toast. No shell.
use super::*;
use gdk::{Key, ModifierType};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Action {
    name: String,
    exec: PathBuf,
    #[serde(default)]
    extensions: Vec<String>,
    #[serde(default)]
    shortcut: String,
    #[serde(default)]
    probe: bool,
    #[serde(skip)]
    binding: Option<(Key, ModifierType)>,
    #[serde(skip)]
    busy: Cell<bool>,
}

pub(super) fn discover() -> Vec<Rc<Action>> {
    let Ok(entries) = fs::read_dir(home().join("actions")) else {
        return Vec::new();
    };
    let mut files: Vec<_> = entries
        .flatten()
        .map(|e| e.path().join("action.toml"))
        .filter(|p| p.is_file())
        .collect();
    files.sort();
    files
        .into_iter()
        .filter_map(|file| match Action::load(&file) {
            Ok(action) => Some(Rc::new(action)),
            Err(e) => {
                eprintln!("hview: {}: {e}", file.display());
                None
            }
        })
        .collect()
}

impl Action {
    fn load(file: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        let mut a: Self = toml::from_str(&fs::read_to_string(file)?)?;
        a.exec = file.parent().unwrap().join(a.exec);
        if !a.shortcut.is_empty() {
            let (key, mods) = gtk::accelerator_parse(&a.shortcut).ok_or("invalid shortcut")?;
            a.binding = Some((key.to_lower(), mods));
            a.shortcut = gtk::accelerator_get_label(key, mods).to_string();
        }
        Ok(a)
    }

    pub(super) fn help(&self) -> Option<(&str, &str)> {
        self.binding
            .map(|_| (self.name.as_str(), self.shortcut.as_str()))
    }

    fn accepts(&self, ext: &str) -> bool {
        self.extensions.is_empty() || self.extensions.iter().any(|x| x.eq_ignore_ascii_case(ext))
    }

    async fn call(&self, path: &Path, probe: bool) -> Result<String, String> {
        let launcher = gio::SubprocessLauncher::new(
            gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_PIPE,
        );
        for (k, val) in crate::ENV.get().unwrap() {
            match val {
                Some(value) => launcher.setenv(k, value, true),
                None => launcher.unsetenv(k),
            }
        }
        let verb = if probe { "probe" } else { "run" };
        let child = launcher
            .spawn(&[self.exec.as_os_str(), verb.as_ref(), path.as_os_str()])
            .map_err(|e| format!("{}：{e}", self.name))?;
        let timeout = Duration::from_secs(if probe { 2 } else { 20 });
        let (out, err) = glib::future_with_timeout(timeout, child.communicate_utf8_future(None))
            .await
            .map_err(|_| {
                child.force_exit();
                format!("{}：执行超时", self.name)
            })?
            .map_err(|e| e.to_string())?;
        if child.is_successful() {
            Ok(out.unwrap_or_default().to_string())
        } else {
            Err(err
                .filter(|s| !s.trim().is_empty())
                .map_or_else(|| format!("{}：执行失败", self.name), |s| s.to_string()))
        }
    }

    fn run(self: &Rc<Self>, v: &Rc<Viewer>, path: PathBuf) {
        if self.busy.replace(true) {
            return;
        }
        let action = self.clone();
        let weak = Rc::downgrade(v);
        let id = v.generation();
        glib::spawn_future_local(async move {
            let result = action.call(&path, false).await;
            action.busy.set(false);
            if let Some(v) = weak.upgrade().filter(|v| v.generation() == id) {
                let text = result.unwrap_or_else(|e| e);
                if let Some(line) = text.trim().lines().next() {
                    v.ui.note(&line.chars().take(96).collect::<String>());
                }
            }
        });
    }
}

impl Viewer {
    pub(super) fn external_key(self: &Rc<Self>, key: Key, mods: ModifierType) -> glib::Propagation {
        if self.external.is_empty() {
            return glib::Propagation::Proceed;
        }
        let key = key.to_lower();
        let binding = Some((key, mods & gtk::accelerator_get_default_mod_mask()));
        let Some(path) = self.path() else {
            return glib::Propagation::Proceed;
        };
        let ext = media::ext(&path);
        let mut matches = self
            .external
            .iter()
            .filter(|a| a.binding == binding && a.accepts(&ext));
        let Some(action) = matches.next() else {
            return glib::Propagation::Proceed;
        };
        // Ignore key repeat even when the previous invocation already finished.
        if self.external_down.replace(Some(key)) == Some(key) {
            return glib::Propagation::Stop;
        }
        if matches.next().is_some() {
            self.ui.note("外部动作快捷键冲突，请从菜单选择");
        } else {
            action.run(self, path);
        }
        glib::Propagation::Stop
    }

    pub(super) fn populate_actions(self: &Rc<Self>) {
        let slot = &self.ui.external;
        slot.set_visible(false);
        while let Some(child) = slot.first_child() {
            slot.remove(&child);
        }
        let Some(path) = self.path() else { return };
        let ext = media::ext(&path);
        for a in self.external.iter().filter(|a| a.accepts(&ext)) {
            let b = Ui::menu_button(&a.name, &a.shortcut);
            slot.append(&b);
            let action = a.clone();
            let weak = Rc::downgrade(self);
            let target = path.clone();
            b.connect_clicked(move |_| {
                if let Some(v) = weak.upgrade() {
                    v.menu_close();
                    action.run(&v, target.clone());
                }
            });
            if !a.probe {
                slot.set_visible(true);
                continue;
            }
            b.set_visible(false);
            let action = a.clone();
            let target = path.clone();
            // A later popup rebuilds the slot; stale probes never populate it.
            glib::spawn_future_local(async move {
                if action.call(&target, true).await.is_ok() {
                    if let Some(slot) = b.parent() {
                        b.set_visible(true);
                        slot.set_visible(true);
                    }
                }
            });
        }
    }
}
