//! Play-space move through libmonado (the C API in monado.h), loaded with dlopen so the demo
//! still runs without it.
//!
//! The offset used is the TRACKING ORIGIN offset (`mnd_root_{get,set}_tracking_origin_offset`):
//! it moves every device relative to the world root, so all apps and the floor move together.
//! Every origin moves by the same amount from where it is, so that devices of different tracking
//! systems stay aligned with each other. The first origin's translation is saved to
//! ~/.config/halcyon/playspace.json and restored at startup.

use std::ffi::{CStr, CString, c_char, c_void};
use std::path::PathBuf;

use anyhow::{Result, bail};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct MndPose {
    pub q: [f32; 4], // x y z w
    pub p: [f32; 3],
}

type Create = unsafe extern "C" fn(*mut *mut c_void) -> i32;
type Destroy = unsafe extern "C" fn(*mut *mut c_void);
type Count = unsafe extern "C" fn(*mut c_void, *mut u32) -> i32;
type Name = unsafe extern "C" fn(*mut c_void, u32, *mut *const c_char) -> i32;
type GetOff = unsafe extern "C" fn(*mut c_void, u32, *mut MndPose) -> i32;
type SetOff = unsafe extern "C" fn(*mut c_void, u32, *const MndPose) -> i32;

pub struct PlaySpace {
    root: *mut c_void,
    destroy: Destroy,
    get: GetOff,
    set: SetOff,
    pub origins: u32,
    grab: Option<Grab>,
    lib: *mut c_void,
    /// Clients whose inputs we blocked (undone on drop / unblock).
    blocked: Vec<u32>,
}

struct Grab {
    /// Where the hand was located at the start.
    hand_world: [f32; 3],
    /// Every origin's offset at the start.
    start: Vec<MndPose>,
    /// How far they have been moved since.
    shift: [f32; 3],
}

impl Grab {
    /// The first origin's translation now.
    fn translation(&self) -> [f32; 3] {
        moved(self.start.first().copied().unwrap_or_default(), self.shift).p
    }
}

fn moved(mut pose: MndPose, by: [f32; 3]) -> MndPose {
    for (p, d) in pose.p.iter_mut().zip(by) {
        *p += d;
    }
    pose
}

type UpdateClients = unsafe extern "C" fn(*mut c_void) -> i32;
type ClientCount = unsafe extern "C" fn(*mut c_void, *mut u32) -> i32;
type ClientAt = unsafe extern "C" fn(*mut c_void, u32, *mut u32) -> i32;
type ClientName = unsafe extern "C" fn(*mut c_void, u32, *mut *const c_char) -> i32;
type ClientState = unsafe extern "C" fn(*mut c_void, u32, *mut u32) -> i32;
type SetIoBlocks = unsafe extern "C" fn(*mut c_void, u32, u32) -> i32;

/// monado.h `mnd_client_flags` / `mnd_io_block_flags`.
const MND_CLIENT_PRIMARY_APP: u32 = 1 << 0;
const MND_CLIENT_SESSION_OVERLAY: u32 = 1 << 4;
const MND_IO_BLOCK_INPUTS: u32 = 1 << 2;

pub fn config_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"));
    base.join("halcyon").join("playspace.json")
}

fn dl<T: Copy>(h: *mut c_void, name: &str) -> Result<T> {
    let c = CString::new(name)?;
    let p = unsafe { libc::dlsym(h, c.as_ptr()) };
    if p.is_null() {
        bail!("libmonado lacks {name}");
    }
    Ok(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&p) })
}

/// Where libmonado may be, the first choice first: `LIBMONADO_PATH`, the system library, then
/// Envision's prefixes (~/.local/share/envision/prefixes/*/lib{,64}/libmonado.so).
fn libmonado_candidates(set: Option<String>, home: Option<PathBuf>) -> Vec<String> {
    let mut candidates: Vec<String> = set.into_iter().collect();
    candidates.extend(["libmonado.so.25", "libmonado.so", "/usr/lib/libmonado.so"].map(String::from));
    let prefixes = home.and_then(|h| std::fs::read_dir(h.join(".local/share/envision/prefixes")).ok());
    let mut built: Vec<_> = prefixes.into_iter().flatten().flatten()
        .flat_map(|e| ["lib", "lib64"].map(|lib| e.path().join(lib).join("libmonado.so")))
        .filter(|p| p.exists())
        .collect();
    built.sort();
    candidates.extend(built.iter().map(|p| p.display().to_string()));
    candidates
}

/// dlopens the first libmonado that loads; returns the handle and the path that worked. The
/// handle is never closed (dlopen refcounts it).
fn open_libmonado() -> Result<(*mut c_void, String)> {
    let candidates = libmonado_candidates(std::env::var("LIBMONADO_PATH").ok(), std::env::var_os("HOME").map(PathBuf::from));
    for c in &candidates {
        let cs = CString::new(c.as_str())?;
        let h = unsafe { libc::dlopen(cs.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if !h.is_null() {
            return Ok((h, c.clone()));
        }
    }
    bail!("libmonado not found (tried {candidates:?}); set LIBMONADO_PATH")
}

impl PlaySpace {
    /// Loads libmonado and connects to the running Monado.
    pub fn connect() -> Result<Self> {
        let (h, used) = open_libmonado()?;
        let create: Create = dl(h, "mnd_root_create")?;
        let destroy: Destroy = dl(h, "mnd_root_destroy")?;
        let count: Count = dl(h, "mnd_root_get_tracking_origin_count")?;
        let name: Name = dl(h, "mnd_root_get_tracking_origin_name")?;
        let get: GetOff = dl(h, "mnd_root_get_tracking_origin_offset")?;
        let set: SetOff = dl(h, "mnd_root_set_tracking_origin_offset")?;
        let mut root = std::ptr::null_mut();
        let r = unsafe { create(&mut root) };
        if r != 0 {
            bail!("mnd_root_create failed ({r}; -3 = cannot connect: is Monado running?)");
        }
        let mut n = 0u32;
        let r = unsafe { count(root, &mut n) };
        if r != 0 {
            bail!("mnd_root_get_tracking_origin_count failed ({r})");
        }
        let mut names = Vec::new();
        for i in 0..n {
            let mut p: *const c_char = std::ptr::null();
            if unsafe { name(root, i, &mut p) } == 0 && !p.is_null() {
                names.push(unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned());
            }
        }
        log::info!("[playspace] libmonado loaded from {used}; {n} tracking origin(s): {names:?}");
        let ps = Self { root, destroy, get, set, origins: n, grab: None, lib: h, blocked: Vec::new() };
        if n > 0 {
            if let Ok(o) = ps.offsets() {
                log::info!("[playspace] current tracking-origin offsets: {:?}", o.iter().map(|p| (p.p, p.q)).collect::<Vec<_>>());
            }
        } else {
            bail!("Monado reports no tracking origins");
        }
        Ok(ps)
    }

    /// Blocks (or unblocks) controller inputs of the primary app while the dashboard is shown
    /// over it, through `mnd_root_set_client_io_blocks`. Overlay clients (us) are
    /// never blocked. Untested on hardware; off unless `--block-game-input`.
    pub fn block_game_inputs(&mut self, on: bool) -> Result<()> {
        let upd: UpdateClients = dl(self.lib, "mnd_root_update_client_list")?;
        let count: ClientCount = dl(self.lib, "mnd_root_get_number_clients")?;
        let at: ClientAt = dl(self.lib, "mnd_root_get_client_id_at_index")?;
        let name: ClientName = dl(self.lib, "mnd_root_get_client_name")?;
        let state: ClientState = dl(self.lib, "mnd_root_get_client_state")?;
        let set: SetIoBlocks = dl(self.lib, "mnd_root_set_client_io_blocks")?;
        if !on {
            for id in std::mem::take(&mut self.blocked) {
                let r = unsafe { set(self.root, id, 0) };
                log::info!("[input-block] client {id}: inputs unblocked ({r})");
            }
            return Ok(());
        }
        unsafe {
            if upd(self.root) != 0 {
                bail!("mnd_root_update_client_list failed");
            }
            let mut n = 0;
            count(self.root, &mut n);
            for i in 0..n {
                let mut id = 0;
                if at(self.root, i, &mut id) != 0 {
                    continue;
                }
                let mut flags = 0;
                state(self.root, id, &mut flags);
                let mut p: *const c_char = std::ptr::null();
                let nm = if name(self.root, id, &mut p) == 0 && !p.is_null() { CStr::from_ptr(p).to_string_lossy().into_owned() } else { String::new() };
                if flags & MND_CLIENT_PRIMARY_APP != 0 && flags & MND_CLIENT_SESSION_OVERLAY == 0 && !self.blocked.contains(&id) {
                    let r = set(self.root, id, MND_IO_BLOCK_INPUTS);
                    log::info!("[input-block] client {id} '{nm}' (flags {flags:#x}): inputs blocked ({r})");
                    if r == 0 {
                        self.blocked.push(id);
                    }
                }
            }
        }
        Ok(())
    }

    pub fn offsets(&self) -> Result<Vec<MndPose>> {
        let mut v = Vec::new();
        for i in 0..self.origins {
            let mut p = MndPose::default();
            let r = unsafe { (self.get)(self.root, i, &mut p) };
            if r != 0 {
                bail!("mnd_root_get_tracking_origin_offset({i}) failed ({r})");
            }
            v.push(p);
        }
        Ok(v)
    }

    /// Moves every origin by `by` from `start`.
    fn shift(&self, start: &[MndPose], by: [f32; 3]) -> Result<()> {
        for (i, pose) in start.iter().enumerate() {
            let r = unsafe { (self.set)(self.root, i as u32, &moved(*pose, by)) };
            if r != 0 {
                bail!("mnd_root_set_tracking_origin_offset({i}) failed ({r})");
            }
        }
        Ok(())
    }

    /// Moves all origins so that the first one has this translation.
    fn restore(&self, t: [f32; 3]) -> Result<()> {
        let start = self.offsets()?;
        let Some(first) = start.first() else { bail!("Monado reports no tracking origins") };
        self.shift(&start, std::array::from_fn(|k| t[k] - first.p[k]))
    }

    pub fn begin_grab(&mut self, hand_world: [f32; 3]) -> Result<()> {
        // Another program may have changed the offsets since the last grab.
        let grab = Grab { hand_world, start: self.offsets()?, shift: [0.0; 3] };
        log::info!("[playspace] grab start: hand at {:?}, offset {:?}", hand_world, grab.translation());
        self.grab = Some(grab);
        Ok(())
    }

    /// The hand is at `hand_world`, located in the app's reference space, so the shift so far is
    /// in it. The world follows the hand: the origins move against the hand's own movement.
    pub fn update_grab(&mut self, hand_world: [f32; 3]) -> Result<[f32; 3]> {
        let Some(g) = &self.grab else { bail!("no grab") };
        let by: [f32; 3] = std::array::from_fn(|k| g.hand_world[k] - (hand_world[k] - g.shift[k]));
        if (0..3).any(|k| (by[k] - g.shift[k]).abs() > 0.0005) {
            self.shift(&g.start, by)?;
            if let Some(g) = &mut self.grab {
                g.shift = by;
            }
        }
        Ok(self.grab.as_ref().map(Grab::translation).unwrap_or_default())
    }

    pub fn end_grab(&mut self) -> Option<[f32; 3]> {
        self.grab.take().map(|g| g.translation())
    }

    /// Restores the saved offset (call at startup).
    pub fn apply_saved(&mut self) {
        let path = config_path();
        let Ok(text) = std::fs::read_to_string(&path) else {
            log::info!("[playspace] no saved offset at {}", path.display());
            return;
        };
        match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(v) => {
                let a: Vec<f32> = v["translation"].as_array().map(|a| a.iter().filter_map(|x| x.as_f64()).map(|x| x as f32).collect()).unwrap_or_default();
                if a.len() != 3 {
                    log::error!("[playspace] {} has no 3-element \"translation\"", path.display());
                    return;
                }
                match self.restore([a[0], a[1], a[2]]) {
                    Ok(()) => log::info!("[playspace] reapplied saved offset {:?} from {}", [a[0], a[1], a[2]], path.display()),
                    Err(e) => log::error!("[playspace] reapplying the saved offset FAILED: {e:#}"),
                }
            }
            Err(e) => log::error!("[playspace] {} is not valid JSON: {e}", path.display()),
        }
    }

    pub fn save(&self, t: [f32; 3]) {
        let path = config_path();
        if let Some(d) = path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let json = format!("{{\n  \"translation\": [{}, {}, {}]\n}}\n", t[0], t[1], t[2]);
        match std::fs::write(&path, json) {
            Ok(()) => log::info!("[playspace] saved offset {t:?} to {}", path.display()),
            Err(e) => log::error!("[playspace] saving {} FAILED: {e}", path.display()),
        }
    }
}

impl Drop for PlaySpace {
    fn drop(&mut self) {
        if !self.blocked.is_empty() {
            let _ = self.block_game_inputs(false);
        }
        unsafe { (self.destroy)(&mut self.root) };
    }
}

// ---------------------------------------------------------------- client list (games sub-dock)

/// `mnd_client_flags` bits the games sub-dock reads.
pub const MND_CLIENT_SESSION_ACTIVE: u32 = 1 << 1;
pub const MND_CLIENT_SESSION_VISIBLE: u32 = 1 << 2;
pub const MND_CLIENT_SESSION_FOCUSED: u32 = 1 << 3;
pub const MND_CLIENT_OVERLAY: u32 = MND_CLIENT_SESSION_OVERLAY;

/// One Monado client as libmonado reports it: its id, the OpenXR application name and the
/// `mnd_client_flags`. monado.h (API 1.8) has no getter for the client's process id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonadoClient {
    pub id: u32,
    pub name: String,
    pub flags: u32,
}

/// A read-only libmonado connection of its own (for the games poller thread: a `mnd_root_t`
/// is not shared between threads). Only lists clients, never changes anything.
pub struct MonadoClients {
    root: *mut c_void,
    destroy: Destroy,
    upd: UpdateClients,
    count: ClientCount,
    at: ClientAt,
    name: ClientName,
    state: ClientState,
}

// The root is only used by the thread that owns this value; libmonado itself has no thread
// affinity, so moving it to the poller thread once is fine.
unsafe impl Send for MonadoClients {}

impl MonadoClients {
    pub fn connect() -> Result<Self> {
        let (h, _) = open_libmonado()?;
        let create: Create = dl(h, "mnd_root_create")?;
        let destroy: Destroy = dl(h, "mnd_root_destroy")?;
        let upd: UpdateClients = dl(h, "mnd_root_update_client_list")?;
        let count: ClientCount = dl(h, "mnd_root_get_number_clients")?;
        let at: ClientAt = dl(h, "mnd_root_get_client_id_at_index")?;
        let name: ClientName = dl(h, "mnd_root_get_client_name")?;
        let state: ClientState = dl(h, "mnd_root_get_client_state")?;
        let mut root = std::ptr::null_mut();
        let r = unsafe { create(&mut root) };
        if r != 0 {
            bail!("mnd_root_create failed ({r}; -3 = cannot connect: is Monado running?)");
        }
        Ok(MonadoClients { root, destroy, upd, count, at, name, state })
    }

    /// Every connected client (Halcyon, overlays, libmonado connections, apps).
    pub fn list(&mut self) -> Result<Vec<MonadoClient>> {
        let mut v = Vec::new();
        unsafe {
            let r = (self.upd)(self.root);
            if r != 0 {
                bail!("mnd_root_update_client_list failed ({r})");
            }
            let mut n = 0u32;
            if (self.count)(self.root, &mut n) != 0 {
                bail!("mnd_root_get_number_clients failed");
            }
            for i in 0..n {
                let mut id = 0u32;
                if (self.at)(self.root, i, &mut id) != 0 {
                    continue;
                }
                let mut flags = 0u32;
                if (self.state)(self.root, id, &mut flags) != 0 {
                    continue;
                }
                let mut p: *const c_char = std::ptr::null();
                let name = if (self.name)(self.root, id, &mut p) == 0 && !p.is_null() { CStr::from_ptr(p).to_string_lossy().into_owned() } else { String::new() };
                v.push(MonadoClient { id, name, flags });
            }
        }
        Ok(v)
    }
}

impl Drop for MonadoClients {
    fn drop(&mut self) {
        if !self.root.is_null() {
            unsafe { (self.destroy)(&mut self.root) };
        }
    }
}

// ---- device batteries (status row) ----------------------------------------------

type DeviceCount = unsafe extern "C" fn(*mut c_void, *mut u32) -> i32;
type DeviceFromRole = unsafe extern "C" fn(*mut c_void, *const c_char, *mut i32) -> i32;
type Battery = unsafe extern "C" fn(*mut c_void, u32, *mut bool, *mut bool, *mut f32) -> i32;

/// One device's battery as the status row shows it.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct DeviceBattery {
    /// "head", "left", "right" or "tracker".
    pub role: &'static str,
    /// 0..=100.
    pub percent: u8,
    pub charging: bool,
}

/// The role a device index plays, from the indices of the head and hand roles (-1: none).
pub fn battery_role(index: u32, head: i32, left: i32, right: i32) -> &'static str {
    let i = index as i32;
    if i == head {
        "head"
    } else if i == left {
        "left"
    } else if i == right {
        "right"
    } else {
        "tracker"
    }
}

/// Sorted for display: headset, left, right, then trackers in device order.
pub fn sort_batteries(v: &mut [DeviceBattery]) {
    let rank = |r: &str| match r {
        "head" => 0,
        "left" => 1,
        "right" => 2,
        _ => 3,
    };
    v.sort_by_key(|b| rank(b.role));
}

/// Polls device batteries on a thread of its own with its own read-only libmonado connection
/// (reconnects every 30 s while Monado is not reachable). Only reads; never changes anything.
pub struct Batteries {
    latest: std::sync::Arc<std::sync::Mutex<Vec<DeviceBattery>>>,
}

impl Batteries {
    pub fn start() -> Self {
        let latest = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let shared = latest.clone();
        let spawned = std::thread::Builder::new().name("batteries".into()).spawn(move || {
            let mut logged = false;
            loop {
                match Self::poll_once() {
                    Ok(v) => {
                        if !logged {
                            log::info!("[batteries] {} device(s) report a battery", v.len());
                            logged = true;
                        }
                        *shared.lock().unwrap() = v;
                        std::thread::sleep(std::time::Duration::from_secs(20));
                    }
                    Err(e) => {
                        if logged || shared.lock().unwrap().is_empty() {
                            log::debug!("[batteries] {e:#}");
                        }
                        shared.lock().unwrap().clear();
                        std::thread::sleep(std::time::Duration::from_secs(30));
                    }
                }
            }
        });
        if let Err(e) = spawned {
            log::warn!("[batteries] no poller thread: {e}");
        }
        Batteries { latest }
    }

    pub fn latest(&self) -> Vec<DeviceBattery> {
        self.latest.lock().unwrap().clone()
    }

    fn poll_once() -> Result<Vec<DeviceBattery>> {
        let (h, _) = open_libmonado()?;
        let create: Create = dl(h, "mnd_root_create")?;
        let destroy: Destroy = dl(h, "mnd_root_destroy")?;
        let count: DeviceCount = dl(h, "mnd_root_get_device_count")?;
        let from_role: DeviceFromRole = dl(h, "mnd_root_get_device_from_role")?;
        let battery: Battery = dl(h, "mnd_root_get_device_battery_status")?;
        let mut root = std::ptr::null_mut();
        if unsafe { create(&mut root) } != 0 {
            bail!("cannot connect to Monado");
        }
        let mut out = Vec::new();
        unsafe {
            let role = |name: &str| {
                let c = CString::new(name).unwrap();
                let mut i = -1i32;
                if from_role(root, c.as_ptr(), &mut i) != 0 { -1 } else { i }
            };
            let (head, left, right) = (role("head"), role("left"), role("right"));
            let mut n = 0u32;
            if count(root, &mut n) == 0 {
                for i in 0..n {
                    let (mut present, mut charging, mut charge) = (false, false, 0.0f32);
                    if battery(root, i, &mut present, &mut charging, &mut charge) == 0 && present && charge.is_finite() {
                        out.push(DeviceBattery {
                            role: battery_role(i, head, left, right),
                            percent: (charge.clamp(0.0, 1.0) * 100.0).round() as u8,
                            charging,
                        });
                    }
                }
            }
            destroy(&mut root);
        }
        sort_batteries(&mut out);
        Ok(out)
    }
}

#[cfg(test)]
mod playspace_tests {
    use super::*;

    unsafe extern "C" fn get(root: *mut c_void, i: u32, out: *mut MndPose) -> i32 {
        unsafe { *out = (&*root.cast::<Vec<MndPose>>())[i as usize] };
        0
    }

    unsafe extern "C" fn set(root: *mut c_void, i: u32, pose: *const MndPose) -> i32 {
        unsafe { (&mut *root.cast::<Vec<MndPose>>())[i as usize] = *pose };
        0
    }

    unsafe extern "C" fn destroy(root: *mut *mut c_void) {
        drop(unsafe { Box::from_raw((*root).cast::<Vec<MndPose>>()) });
    }

    fn space(origins: &[[f32; 3]]) -> PlaySpace {
        let all: Vec<_> = origins.iter().map(|p| MndPose { q: [0.0, 0.6, 0.0, 0.8], p: *p }).collect();
        let root = Box::into_raw(Box::new(all)).cast();
        PlaySpace { root, destroy, get, set, origins: origins.len() as u32, grab: None, lib: std::ptr::null_mut(), blocked: Vec::new() }
    }

    fn at(s: &PlaySpace) -> Vec<[f32; 3]> {
        let all = s.offsets().unwrap();
        assert!(all.iter().all(|o| o.q == [0.0, 0.6, 0.0, 0.8]), "the rotation stays");
        all.iter().map(|o| o.p).collect()
    }

    #[test]
    fn a_drag_keeps_the_origins_aligned() {
        let mut s = space(&[[0.0; 3], [2.0, 0.5, -1.0]]);
        s.begin_grab([1.0, 1.0, 1.0]).unwrap();
        // The hand moves by 0.5 and then rests. It is located with the shift so far.
        for x in [1.5, 1.0, 1.0] {
            assert_eq!(s.update_grab([x, 1.0, 1.0]).unwrap(), [-0.5, 0.0, 0.0]);
        }
        assert_eq!(at(&s), [[-0.5, 0.0, 0.0], [1.5, 0.5, -1.0]]);
        assert_eq!(s.end_grab(), Some([-0.5, 0.0, 0.0]));
    }

    #[test]
    fn a_drag_starts_from_where_the_origins_are() {
        let mut s = space(&[[0.0; 3]]);
        s.begin_grab([0.0; 3]).unwrap();
        s.end_grab();
        // Another program moves it by 3 m.
        unsafe { set(s.root, 0, &MndPose { q: [0.0, 0.6, 0.0, 0.8], p: [3.0, 0.0, 0.0] }) };
        s.begin_grab([3.0, 0.0, 0.0]).unwrap();
        assert_eq!(s.update_grab([3.25, 0.0, 0.0]).unwrap(), [2.75, 0.0, 0.0]);
    }

    #[test]
    fn restoring_keeps_the_origins_aligned() {
        let s = space(&[[1.0, 0.0, 0.0], [3.0, 0.5, 0.0]]);
        // The second time, nothing is left to do.
        for _ in 0..2 {
            s.restore([0.0, 0.25, 0.0]).unwrap();
            assert_eq!(at(&s), [[0.0, 0.25, 0.0], [2.0, 0.75, 0.0]]);
        }
    }
}

#[cfg(test)]
mod battery_tests {
    use super::*;

    #[test]
    fn roles_and_order() {
        assert_eq!(battery_role(0, 0, 1, 2), "head");
        assert_eq!(battery_role(2, 0, 1, 2), "right");
        assert_eq!(battery_role(5, 0, -1, -1), "tracker");
        let b = |role, percent| DeviceBattery { role, percent, charging: false };
        let mut v = vec![b("tracker", 52), b("right", 14), b("head", 68), b("left", 90)];
        sort_batteries(&mut v);
        assert_eq!(v.iter().map(|b| b.role).collect::<Vec<_>>(), ["head", "left", "right", "tracker"]);
    }
}

#[cfg(test)]
mod library_tests {
    use super::*;

    #[test]
    fn a_set_path_then_the_system_library_come_before_built_ones() {
        let home = std::env::temp_dir().join(format!("halcyon-libmonado-{}", std::process::id()));
        let built = ["a/lib", "b/lib64"].map(|p| home.join(".local/share/envision/prefixes").join(p));
        for d in &built {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("libmonado.so"), "").unwrap();
        }
        let all = libmonado_candidates(Some("/mine/libmonado.so".into()), Some(home.clone()));
        std::fs::remove_dir_all(&home).unwrap();
        let built = built.map(|d| d.join("libmonado.so").display().to_string());
        assert_eq!(all, ["/mine/libmonado.so", "libmonado.so.25", "libmonado.so", "/usr/lib/libmonado.so", &built[0], &built[1]]);
        assert_eq!(libmonado_candidates(None, None)[0], "libmonado.so.25");
    }
}
