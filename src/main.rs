mod canvas;
mod media;
mod metadata;
mod ui;
mod viewer;

use gtk::{gdk, gio, glib, prelude::*};
use std::{env, ffi::OsString, path::PathBuf, rc::Rc, sync::OnceLock};
use viewer::Viewer;

fn home() -> PathBuf {
    env::var_os("HVIEW_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| glib::home_dir().join(".hview"))
}

static ENV: OnceLock<Vec<(&str, Option<OsString>)>> = OnceLock::new();
fn runtime() {
    let cache = home().join("cache");
    let mut original = Vec::new();
    for (var, sub) in [
        ("MESA_SHADER_CACHE_DIR", "gpu/mesa"),
        ("__GL_SHADER_DISK_CACHE_PATH", "gpu/nvidia"),
        ("CUDA_CACHE_PATH", "gpu/cuda"),
        ("GST_REGISTRY_1_0", "gstreamer.bin"),
    ] {
        let path = cache.join(sub);
        if std::fs::create_dir_all(if sub.ends_with(".bin") { &cache } else { &path }).is_ok() {
            original.push((var, env::var_os(var)));
            env::set_var(var, path);
        }
    }
    // GTK 4.14's GL renderer has a cheaper first paint on X11. Respect an
    // explicit backend/renderer and don't leak the override to other apps.
    if gtk::minor_version() == 14
        && env::var("GDK_BACKEND")
            .or_else(|_| env::var("XDG_SESSION_TYPE"))
            .as_deref()
            == Ok("x11")
        && env::var_os("GSK_RENDERER").is_none()
    {
        original.push(("GSK_RENDERER", None));
        env::set_var("GSK_RENDERER", "gl");
    }
    let _ = ENV.set(original);
}

fn main() -> glib::ExitCode {
    let mut flags = gio::ApplicationFlags::HANDLES_OPEN;
    let mut literal = false;
    let mut args = vec!["hview".to_owned()];
    for arg in env::args_os().skip(1) {
        if !literal && arg == "--" {
            literal = true;
            continue;
        }
        if !literal && arg == "--new-window" {
            flags |= gio::ApplicationFlags::NON_UNIQUE;
            continue;
        }
        if !literal && (arg == "--help" || arg == "-h") {
            println!("hview [--new-window] [FILE ... | DIRECTORY]\nTab: filmstrip   0: fit   1: actual size   F: fullscreen   Esc: close\nI: metadata   A: compare   V: switch mode   hold D: show A   Ctrl+C: copy image/frame\nShift+End: follow   S: mark   Shift+S: marked only   Ctrl+Shift+S: copy marked files\nCtrl+F: search prompt   G: same prompt   F1: all shortcuts");
            return glib::ExitCode::SUCCESS;
        }
        let path = match std::path::absolute(arg) {
            Ok(p) if p.exists() => p,
            _ => {
                eprintln!("hview: expected an existing file or directory");
                return glib::ExitCode::FAILURE;
            }
        };
        args.push(gio::File::for_path(path).uri().to_string());
    }
    runtime();
    glib::set_prgname(Some("hview"));
    glib::set_application_name("hview");
    let app = gtk::Application::builder()
        .application_id("com.huanfly.hview")
        .flags(flags)
        .build();
    // Registration distinguishes the primary process from a forwarding client
    // before GtkApplication's startup handler initializes the display.
    let startup = Rc::new(std::cell::Cell::new(None));
    if args.len() == 2 {
        let file = gio::File::for_uri(&args[1]);
        let pending = startup.clone();
        app.connect_is_registered_notify(move |app| {
            if app.is_registered() && !app.is_remote() {
                pending.set(Some(viewer::Startup::prepare(file.path())));
            }
        });
    }
    app.connect_startup(|_| {
        let css = gtk::CssProvider::new();
        css.load_from_string(include_str!("../assets/style.css"));
        gtk::style_context_add_provider_for_display(
            &gdk::Display::default().unwrap(),
            &css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    });
    let current = Rc::new(std::cell::RefCell::new(std::rc::Weak::<Viewer>::new()));
    let show = move |app: &gtk::Application, files: Vec<PathBuf>| {
        let existing = current.borrow().upgrade();
        let viewer = existing.unwrap_or_else(|| {
            let v = Viewer::new(app, startup.take());
            current.replace(Rc::downgrade(&v));
            v
        });
        viewer.open(files);
    };
    let activate = show.clone();
    app.connect_activate(move |app| activate(app, vec![]));
    app.connect_open(move |app, files, _| {
        show(app, files.iter().filter_map(|f| f.path()).collect())
    });
    app.run_with_args(&args)
}
