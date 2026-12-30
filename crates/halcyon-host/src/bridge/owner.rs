//! Who is behind `org.halcyon.Bridge`. Any program can take that name while the bridge isn't running,
//! and would get our token and all that is typed in VR. So before `Hello` its owner has to be
//! halcyon-kde-bridge from our own folder, or GNOME Shell, which the extension runs in. From then on
//! only that owner's unique name is called, which the bus never gives to anyone else.

use std::fs;
use std::path::{Path, PathBuf};

use zbus::blocking::{Connection, fdo::DBusProxy};
use zbus::names::BusName;

use super::BUS;
use super::connect::Desktop;

const SHELL: &str = "org.gnome.Shell";
const KDE_BRIDGE: &str = "halcyon-kde-bridge";

#[derive(Debug)]
pub enum Fault {
    /// The program that has the name, as far as it can be told.
    Impostor(String),
    Bus(String),
}

fn bus_fault(e: impl std::fmt::Display) -> Fault {
    Fault::Bus(e.to_string())
}

fn pid_of(bus: &DBusProxy, name: &str) -> Result<u32, Fault> {
    bus.get_connection_unix_process_id(BusName::try_from(name).map_err(bus_fault)?).map_err(bus_fault)
}

/// The path without what Linux adds once the file was replaced, as by a build.
fn plain(exe: &Path) -> PathBuf {
    let text = exe.to_string_lossy();
    text.strip_suffix(" (deleted)").map_or_else(|| exe.to_path_buf(), PathBuf::from)
}

/// The program of a process. Its path only means something in our own mount namespace.
fn exe_of(pid: u32) -> Option<PathBuf> {
    let ns = |p: &str| fs::read_link(format!("/proc/{p}/ns/mnt")).ok();
    if ns(&pid.to_string())? != ns("self")? {
        return None;
    }
    Some(plain(&fs::read_link(format!("/proc/{pid}/exe")).ok()?))
}

fn beside(ours: &Path, theirs: &Path) -> bool {
    plain(ours).parent().is_some_and(|dir| dir.join(KDE_BRIDGE) == theirs)
}

/// The unique name of the bridge, once it is known to be the bridge.
pub fn verified(conn: &Connection, desktop: Desktop) -> Result<String, Fault> {
    let bus = DBusProxy::new(conn).map_err(bus_fault)?;
    let owner = bus.get_name_owner(BusName::try_from(BUS).map_err(bus_fault)?).map_err(bus_fault)?.to_string();
    let pid = pid_of(&bus, &owner)?;
    let exe = exe_of(pid);
    let genuine = match desktop {
        Desktop::Kde => exe.as_deref().is_some_and(|theirs| fs::read_link("/proc/self/exe").is_ok_and(|ours| beside(&ours, theirs))),
        Desktop::Gnome => pid_of(&bus, SHELL).is_ok_and(|shell| shell == pid),
    };
    // Still connected, so the process number was not reused meanwhile.
    if pid_of(&bus, &owner)? == pid && genuine {
        return Ok(owner);
    }
    Err(Fault::Impostor(exe.map_or_else(|| format!("process {pid}"), |e| e.display().to_string())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_bridge_in_our_own_folder_will_do() {
        let is = |ours: &str, theirs: &str| beside(Path::new(ours), &plain(Path::new(theirs)));
        assert!(is("/a/halcyon-host", "/a/halcyon-kde-bridge"));
        assert!(is("/a/halcyon-host (deleted)", "/a/halcyon-kde-bridge (deleted)"));
        assert!(!is("/a/halcyon-host", "/b/halcyon-kde-bridge"));
        assert!(!is("/a/halcyon-host", "/a/python3"));
    }

    #[test]
    fn a_process_is_known_by_its_program() {
        assert_eq!(exe_of(std::process::id()), std::env::current_exe().ok());
        assert_eq!(exe_of(u32::MAX), None);
    }
}
