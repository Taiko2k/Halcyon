//! Halcyon's launcher: a window and a tray icon to start VR with Halcyon and other plugins, and to
//! set them up. It also does the work that must not end when VR does. There is only one: starting it again shows its window.

mod app;
mod config;
mod devices;
mod icon;
mod jobs;
mod overlays;
mod parts;
mod plugins;
mod runtime;
mod server;
mod settings;
mod size;
mod steam;
mod tray;
mod vr;
mod window;

const USAGE: &str = "\
halcyon-launcher [--hidden]

  --hidden   only the tray icon; Halcyon starts it so. Does nothing if it runs already.";

fn run() -> Result<(), String> {
    let mut hidden = false;
    for a in std::env::args().skip(1) {
        match a.as_str() {
            "--hidden" => hidden = true,
            "--help" | "-h" => {
                println!("{USAGE}");
                return Ok(());
            }
            _ => return Err(format!("unknown option {a}\n{USAGE}")),
        }
    }
    let token = std::env::var("XDG_ACTIVATION_TOKEN").ok().filter(|t| !t.is_empty());
    let (folder, socket) = halcyon_jobs::wire::folder().zip(halcyon_jobs::wire::socket()).ok_or("XDG_RUNTIME_DIR is not set")?;
    let only = server::only(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    if only.is_none() {
        return if hidden { Ok(()) } else { server::show(&socket, token).map_err(|e| format!("the launcher that runs doesn't answer: {e}")) };
    }
    let places = parts::Places::find().ok_or("the launcher has to be in the folder that Halcyon was built in")?;
    app::run(hidden, places, &socket, token)
}

fn main() {
    // SAFETY: there is no other thread yet.
    unsafe {
        std::env::remove_var("XDG_ACTIVATION_TOKEN");
        // So small a window needs nothing of the graphics card, which VR has better uses for.
        if std::env::var_os("GSK_RENDERER").is_none() {
            std::env::set_var("GSK_RENDERER", "cairo");
        }
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    // The name of its desktop file.
    gtk::glib::set_prgname(Some("org.halcyon.Launcher"));
    if let Err(e) = run() {
        eprintln!("halcyon-launcher: {e}");
        std::process::exit(1);
    }
}
