//! halcyon-host: the Halcyon VR dashboard host (phase 1). See README.md.

mod agent;
mod app;
mod bridge;
mod capture;
mod clock;
mod config;
mod context;
mod dev;
mod files;
mod film;
mod games;
mod gfx;
mod haptics;
mod input;
mod keymap;
mod launcher;
mod logging;
mod media;
mod modules;
#[cfg(feature = "openvr")]
mod openvr;
mod orb;
mod pages;
mod panels;
mod priority;
mod records;
mod runtime;
mod screenshot;
mod sound;
mod stats;
mod vram;
mod watch;
mod xr;

use std::sync::atomic::Ordering;

extern "C" fn on_signal(_: libc::c_int) {
    app::QUIT.store(true, Ordering::SeqCst);
}

fn main() {
    logging::init();
    unsafe {
        libc::signal(libc::SIGINT, on_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGTERM, on_signal as *const () as libc::sighandler_t);
    }
    let args = config::parse();
    // Until the process ends: as long as it is held, the launcher leaves the desktop's audio to us.
    let _audio = halcyon_audio::recovery::hold(|| app::QUIT.load(Ordering::SeqCst));
    // Asked to end while waiting for it: nothing has started yet.
    let r = args.and_then(|a| if app::QUIT.load(Ordering::SeqCst) { Ok(()) } else { app::run(a) });
    log::info!(
        "exit. Vulkan validation: {} errors, {} warnings",
        gfx::device::VALIDATION_ERRORS.load(Ordering::Relaxed),
        gfx::device::VALIDATION_WARNINGS.load(Ordering::Relaxed)
    );
    if let Err(e) = r {
        log::error!("FATAL: {e:#}");
        std::process::exit(1);
    }
}
