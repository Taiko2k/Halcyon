//! KWin's Wayland side: the dashboard's virtual output and one stream per window (zkde_screencast),
//! VR's pointer and keyboard (org_kde_kwin_fake_input), and the outputs' places and scales
//! (kde_output_management_v2). KWin only offers these to a program whose installed desktop file
//! asks for them (tools/install-kde.sh).
//!
//! Requests go out from any thread; events arrive on a thread of their own as [`Event`]s.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::time::{Duration, Instant};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, anyhow};
use wayland_client::backend::ObjectId;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry, wl_seat::WlSeat};
use wayland_protocols::ext::data_control::v1::client::ext_data_control_device_v1::{self, ExtDataControlDeviceV1};
use wayland_protocols::ext::data_control::v1::client::ext_data_control_manager_v1::ExtDataControlManagerV1;
use wayland_protocols::ext::data_control::v1::client::ext_data_control_offer_v1::{self, ExtDataControlOfferV1};
use wayland_protocols::ext::data_control::v1::client::ext_data_control_source_v1::{self, ExtDataControlSourceV1};
use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notification_v1::{self, ExtIdleNotificationV1};
use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notifier_v1::ExtIdleNotifierV1;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, delegate_noop, event_created_child};
use wayland_protocols_plasma::screencast::v1::client::zkde_screencast_stream_unstable_v1::{self, ZkdeScreencastStreamUnstableV1};
use wayland_protocols_plasma::screencast::v1::client::zkde_screencast_unstable_v1::{Pointer, ZkdeScreencastUnstableV1};

use output_management::kde_output_configuration_v2::{self, KdeOutputConfigurationV2};
use output_device::kde_output_device_mode_v2::{self, KdeOutputDeviceModeV2};
use output_device::kde_output_device_registry_v2::{self, KdeOutputDeviceRegistryV2};
use output_device::kde_output_device_v2::{self, KdeOutputDeviceV2};
use output_management::kde_output_management_v2::KdeOutputManagementV2;
use fake_input::org_kde_kwin_fake_input::OrgKdeKwinFakeInput;

/// Bindings generated from the definitions in protocols/, which are newer than the crate's.
macro_rules! protocol {
    ($name:ident, $path:literal $(, $import:ident)?) => {
        #[allow(non_camel_case_types, non_upper_case_globals, clippy::all, dead_code, unused)]
        mod $name {
            use wayland_client;
            $(use super::$import::*;)?
            pub mod __interfaces {
                $(use super::super::$import::__interfaces::*;)?
                wayland_scanner::generate_interfaces!($path);
            }
            use self::__interfaces::*;
            wayland_scanner::generate_client_code!($path);
        }
    };
}
protocol!(fake_input, "./protocols/fake-input.xml");
protocol!(output_device, "./protocols/kde-output-device-v2.xml");
protocol!(output_management, "./protocols/kde-output-management-v2.xml", output_device);

/// The pause after which input counts as new.
pub const IDLE_MS: u32 = 250;

/// What copied text is offered as.
const TEXT: [&str; 3] = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"];

/// evdev button codes for the bridge's 1 left, 2 middle, 3 right.
const BUTTONS: [u32; 3] = [0x110, 0x112, 0x111];

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// A stream's PipeWire node, by the id it was asked with.
    Stream { id: u64, node: u32 },
    /// The stream ended or never started.
    StreamEnded { id: u64, error: Option<String> },
    /// The outputs changed: read [`Kwin::outputs`].
    Outputs,
    /// KWin accepted (true) or refused the last output configuration.
    Configured(bool),
    /// Any input at all began after a pause, or paused for [`IDLE_MS`].
    Input(bool),
    /// The connection to KWin is gone.
    Gone,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Output {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub transform: i32,
    pub scale: f64,
    /// Physical px of the current mode.
    pub mode: (i32, i32),
    pub enabled: bool,
}

#[derive(Default)]
struct Outputs {
    devices: HashMap<ObjectId, (KdeOutputDeviceV2, Output)>,
    modes: HashMap<ObjectId, (i32, i32)>,
}

type Sink = Arc<dyn Fn(Event) + Send + Sync>;

/// What lies on the clipboard: only which kinds of thing. It is read when the user pastes.
#[derive(Default)]
struct Offers {
    kinds: HashMap<ObjectId, Vec<String>>,
    copied: Option<ExtDataControlOfferV1>,
}

struct State {
    offers: Arc<Mutex<Offers>>,
    tx: Sink,
    outputs: Arc<Mutex<Outputs>>,
}

pub struct Stream(ZkdeScreencastStreamUnstableV1);

pub struct Kwin {
    conn: Connection,
    qh: QueueHandle<State>,
    cast: ZkdeScreencastUnstableV1,
    input: OrgKdeKwinFakeInput,
    management: KdeOutputManagementV2,
    outputs: Arc<Mutex<Outputs>>,
    clipboard: Option<(ExtDataControlManagerV1, ExtDataControlDeviceV1)>,
    offers: Arc<Mutex<Offers>>,
}

impl Kwin {
    pub fn connect(tx: impl Fn(Event) + Send + Sync + 'static) -> Result<Self> {
        let conn = Connection::connect_to_env().context("no Wayland display")?;
        let (globals, mut queue) = registry_queue_init::<State>(&conn)?;
        let qh = queue.handle();
        let refused = "KWin does not offer it: is Halcyon's desktop file installed (tools/install-kde.sh)?";
        let cast: ZkdeScreencastUnstableV1 = globals.bind(&qh, 2..=4, ()).map_err(|e| anyhow!("zkde_screencast: {e}. {refused}"))?;
        let input: OrgKdeKwinFakeInput = globals.bind(&qh, 4..=6, ()).map_err(|e| anyhow!("fake_input: {e}. {refused}"))?;
        input.authenticate("Halcyon".into(), "Pointer and keyboard of the VR dashboard".into());
        let _: KdeOutputDeviceRegistryV2 = globals.bind(&qh, 21..=26, ()).map_err(|e| anyhow!("KWin's output list: {e}. Halcyon needs Plasma 6.8 or newer"))?;
        let management = globals.bind(&qh, 12..=22, ()).map_err(|e| anyhow!("KWin's output management: {e}. {refused}"))?;
        // Tells the desk's own input apart from VR's. Without it, only the mouse is noticed.
        let seat = globals.bind::<WlSeat, _, _>(&qh, 1..=1, ());
        let clipboard = seat.as_ref().ok().zip(globals.bind::<ExtDataControlManagerV1, _, _>(&qh, 1..=1, ()).ok()).map(|(seat, m)| {
            let device = m.get_data_device(seat, &qh, ());
            (m, device)
        });
        if let (Ok(seat), Ok(idle)) = (seat, globals.bind::<ExtIdleNotifierV1, _, _>(&qh, 1..=2, ())) {
            if idle.version() >= 2 {
                idle.get_input_idle_notification(IDLE_MS, &seat, &qh, ());
            } else {
                idle.get_idle_notification(IDLE_MS, &seat, &qh, ());
            }
        }
        let outputs = Arc::<Mutex<Outputs>>::default();
        let tx: Sink = Arc::new(tx);
        let offers = Arc::<Mutex<Offers>>::default();
        let mut state = State { offers: offers.clone(), tx: tx.clone(), outputs: outputs.clone() };
        queue.roundtrip(&mut state)?;
        queue.roundtrip(&mut state)?;
        std::thread::Builder::new().name("wayland".into()).spawn(move || {
            let error = loop {
                if let Err(e) = queue.blocking_dispatch(&mut state) {
                    break e;
                }
            };
            log::warn!("connection to KWin ended: {error}");
            tx(Event::Gone);
        })?;
        Ok(Self { conn, qh, cast, input, management, outputs, clipboard, offers })
    }

    fn flush(&self) {
        if let Err(e) = self.conn.flush() {
            log::warn!("sending to KWin: {e}");
        }
    }

    // ---- streams

    /// A new output of `width`x`height` logical px at `scale`, and its stream. It exists until
    /// the stream is closed or this process ends.
    pub fn virtual_output(&self, id: u64, name: &str, width: i32, height: i32, scale: f64) -> Stream {
        let s = self.cast.stream_virtual_output(name.into(), width, height, scale, Pointer::Hidden.into(), &self.qh, id);
        self.flush();
        Stream(s)
    }

    /// A stream of one window, by KWin's internal id (a UUID).
    pub fn window(&self, id: u64, uuid: &str) -> Stream {
        let s = self.cast.stream_window(uuid.into(), Pointer::Hidden.into(), &self.qh, id);
        self.flush();
        Stream(s)
    }

    pub fn close(&self, stream: Stream) {
        stream.0.close();
        self.flush();
    }

    // ---- input

    /// Moves the pointer to a position in the workspace, logical px.
    pub fn motion(&self, x: f64, y: f64) {
        self.input.pointer_motion_absolute(x, y);
        self.flush();
    }

    pub fn button(&self, button: u32, pressed: bool) {
        let Some(&code) = button.checked_sub(1).and_then(|i| BUTTONS.get(i as usize)) else { return };
        self.input.button(code, pressed.into());
        self.flush();
    }

    /// Continuous scroll, positive `dy` = down.
    pub fn scroll(&self, dx: f64, dy: f64) {
        for (axis, value) in [(0, dy), (1, dx)] {
            if value != 0.0 {
                self.input.axis(axis, value);
            }
        }
        self.flush();
    }

    /// By evdev key code, read with the desktop's own keymap.
    pub fn key(&self, code: u32, pressed: bool) {
        self.input.keyboard_key(code, pressed.into());
        self.flush();
    }

    /// Whether [`Kwin::keysym`] works (KWin's fake-input version 6).
    pub fn has_keysyms(&self) -> bool {
        self.input.version() >= 6
    }

    pub fn keysym(&self, keysym: u32, pressed: bool) {
        if self.has_keysyms() {
            self.input.keyboard_keysym(keysym, pressed.into());
            self.flush();
        }
    }

    /// Puts text on the clipboard, until something else is copied. False: KWin doesn't let us.
    pub fn copy(&self, text: String) -> bool {
        let Some((manager, device)) = &self.clipboard else { return false };
        let source = manager.create_data_source(&self.qh, Arc::from(text));
        TEXT.into_iter().for_each(|t| source.offer(t.into()));
        device.set_selection(Some(&source));
        self.flush();
        true
    }

    /// Where the text on the clipboard comes from, for [`read_paste`]. `Ok(None)`: there is none.
    pub fn paste(&self) -> std::io::Result<Option<std::fs::File>> {
        let offers = self.offers.lock().unwrap();
        let Some(offer) = &offers.copied else { return Ok(None) };
        let kinds = offers.kinds.get(&offer.id());
        let Some(kind) = TEXT.into_iter().find(|t| kinds.is_some_and(|k| k.iter().any(|k| k == t))) else { return Ok(None) };
        let mut ends = [0; 2];
        // SAFETY: `ends` has room for the two descriptors, which are ours alone afterwards.
        let [from, to] = unsafe {
            if libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            ends.map(|fd| OwnedFd::from_raw_fd(fd))
        };
        offer.receive(kind.into(), to.as_fd());
        self.flush();
        Ok(Some(from.into()))
    }

    // ---- outputs

    pub fn outputs(&self) -> Vec<Output> {
        let mut all: Vec<_> = self.outputs.lock().unwrap().devices.values().map(|(_, o)| o.clone()).collect();
        all.sort_by(|a, b| a.name.cmp(&b.name));
        all
    }

    /// Puts outputs, by name, at a position, rotation and scale in one step.
    pub fn configure(&self, wanted: &[Output]) {
        let config = self.management.create_configuration(&self.qh, ());
        let known = self.outputs.lock().unwrap();
        for w in wanted {
            if let Some((device, _)) = known.devices.values().find(|(_, o)| o.name == w.name) {
                config.position(device, w.x, w.y);
                config.scale(device, w.scale);
                config.transform(device, w.transform);
            }
        }
        drop(known);
        config.apply();
        self.flush();
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<KdeOutputDeviceRegistryV2, ()> for State {
    fn event(state: &mut Self, _: &KdeOutputDeviceRegistryV2, event: kde_output_device_registry_v2::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let kde_output_device_registry_v2::Event::Output { output } = event {
            state.outputs.lock().unwrap().devices.insert(output.id(), (output, Output::default()));
        }
    }

    event_created_child!(State, KdeOutputDeviceRegistryV2, [
        kde_output_device_registry_v2::EVT_OUTPUT_OPCODE => (KdeOutputDeviceV2, ()),
    ]);
}

impl Dispatch<KdeOutputDeviceV2, ()> for State {
    fn event(state: &mut Self, device: &KdeOutputDeviceV2, event: kde_output_device_v2::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        use kde_output_device_v2::Event as E;
        let mut all = state.outputs.lock().unwrap();
        let Outputs { devices, modes } = &mut *all;
        let Some((_, o)) = devices.get_mut(&device.id()) else { return };
        match event {
            E::Geometry { x, y, transform, .. } => (o.x, o.y, o.transform) = (x, y, transform),
            E::CurrentMode { mode } => o.mode = modes.get(&mode.id()).copied().unwrap_or(o.mode),
            E::Scale { factor } => o.scale = factor,
            E::Enabled { enabled } => o.enabled = enabled != 0,
            E::Name { name } => o.name = name,
            E::Removed => {
                devices.remove(&device.id());
                device.release();
                (state.tx)(Event::Outputs);
            }
            E::Done => {
                (state.tx)(Event::Outputs);
            }
            _ => {}
        }
    }

    event_created_child!(State, KdeOutputDeviceV2, [
        kde_output_device_v2::EVT_MODE_OPCODE => (KdeOutputDeviceModeV2, ()),
    ]);
}

impl Dispatch<KdeOutputDeviceModeV2, ()> for State {
    fn event(state: &mut Self, mode: &KdeOutputDeviceModeV2, event: kde_output_device_mode_v2::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        let modes = &mut state.outputs.lock().unwrap().modes;
        match event {
            kde_output_device_mode_v2::Event::Size { width, height } => drop(modes.insert(mode.id(), (width, height))),
            kde_output_device_mode_v2::Event::Removed => {
                modes.remove(&mode.id());
                if mode.version() >= 26 {
                    mode.release();
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<KdeOutputConfigurationV2, ()> for State {
    fn event(state: &mut Self, config: &KdeOutputConfigurationV2, event: kde_output_configuration_v2::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        let ok = match event {
            kde_output_configuration_v2::Event::Applied => true,
            kde_output_configuration_v2::Event::Failed => false,
            kde_output_configuration_v2::Event::FailureReason { reason } => {
                log::warn!("KWin refused the output layout: {reason}");
                return;
            }
        };
        config.destroy();
        (state.tx)(Event::Configured(ok));
    }
}

impl Dispatch<ZkdeScreencastStreamUnstableV1, u64> for State {
    fn event(state: &mut Self, _: &ZkdeScreencastStreamUnstableV1, event: zkde_screencast_stream_unstable_v1::Event, &id: &u64, _: &Connection, _: &QueueHandle<Self>) {
        use zkde_screencast_stream_unstable_v1::Event as E;
        (state.tx)(match event {
            E::Created { node } => Event::Stream { id, node },
            E::Failed { error } => Event::StreamEnded { id, error: Some(error) },
            E::Closed => Event::StreamEnded { id, error: None },
            _ => return,
        });
    }
}

impl Dispatch<ExtIdleNotificationV1, ()> for State {
    fn event(state: &mut Self, _: &ExtIdleNotificationV1, event: ext_idle_notification_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        (state.tx)(Event::Input(matches!(event, ext_idle_notification_v1::Event::Resumed)));
    }
}

impl Dispatch<ExtDataControlSourceV1, Arc<str>> for State {
    fn event(_: &mut Self, source: &ExtDataControlSourceV1, event: ext_data_control_source_v1::Event, text: &Arc<str>, _: &Connection, _: &QueueHandle<Self>) {
        match event {
            ext_data_control_source_v1::Event::Send { fd, .. } => {
                let text = text.clone();
                // Whoever pastes may read slowly.
                let _ = std::thread::Builder::new().name("clipboard".into()).spawn(move || std::fs::File::from(fd).write_all(text.as_bytes()));
            }
            ext_data_control_source_v1::Event::Cancelled => source.destroy(),
            _ => {}
        }
    }
}

impl Dispatch<ExtDataControlOfferV1, ()> for State {
    fn event(state: &mut Self, offer: &ExtDataControlOfferV1, event: ext_data_control_offer_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let ext_data_control_offer_v1::Event::Offer { mime_type } = event {
            state.offers.lock().unwrap().kinds.entry(offer.id()).or_default().push(mime_type);
        }
    }
}

/// Reads it to its end. Whoever copied it may be slow, or never answer: so not for the bridge's thread.
pub fn read_paste(mut from: std::fs::File, most: usize) -> std::io::Result<String> {
    const PATIENCE: Duration = Duration::from_secs(2);
    let (until, mut all, mut part) = (Instant::now() + PATIENCE, Vec::new(), vec![0; 64 << 10]);
    loop {
        let left = until.saturating_duration_since(Instant::now());
        let mut wait = libc::pollfd { fd: from.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: one valid entry.
        if left.is_zero() || unsafe { libc::poll(&mut wait, 1, left.as_millis() as i32) } == 0 {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        match from.read(&mut part) {
            Ok(0) => return Ok(String::from_utf8_lossy(&all).into_owned()),
            Ok(n) => all.extend_from_slice(&part[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
        if all.len() > most {
            return Err(std::io::ErrorKind::FileTooLarge.into());
        }
    }
}

/// What others copy is only read when the user pastes it in Halcyon.
impl Dispatch<ExtDataControlDeviceV1, ()> for State {
    fn event(state: &mut Self, _: &ExtDataControlDeviceV1, event: ext_data_control_device_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        use ext_data_control_device_v1::Event as E;
        let mut offers = state.offers.lock().unwrap();
        let old = match event {
            E::Selection { id } => std::mem::replace(&mut offers.copied, id),
            E::PrimarySelection { id } => id,
            _ => None,
        };
        if let Some(offer) = old {
            offers.kinds.remove(&offer.id());
            offer.destroy();
        }
    }

    event_created_child!(State, ExtDataControlDeviceV1, [ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, ())]);
}

delegate_noop!(State: ignore ExtDataControlManagerV1);
delegate_noop!(State: ignore WlSeat);
delegate_noop!(State: ignore ExtIdleNotifierV1);
delegate_noop!(State: ignore ZkdeScreencastUnstableV1);
delegate_noop!(State: ignore OrgKdeKwinFakeInput);
delegate_noop!(State: ignore KdeOutputManagementV2);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_paste_is_read_to_its_end_and_not_beyond_the_limit() {
        let pipe = |text: &'static str| {
            let (from, mut to) = std::io::pipe().unwrap();
            std::thread::spawn(move || {
                for part in text.as_bytes().chunks(3) {
                    let _ = to.write_all(part);
                }
            });
            std::fs::File::from(OwnedFd::from(from))
        };
        assert_eq!(read_paste(pipe("zwölf Äpfel"), 100).unwrap(), "zwölf Äpfel");
        assert_eq!(read_paste(pipe(""), 100).unwrap(), "");
        assert_eq!(read_paste(pipe("zwölf Äpfel"), 5).unwrap_err().kind(), std::io::ErrorKind::FileTooLarge);
    }
}
