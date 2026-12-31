//! VR's scrolling as a mouse wheel of the kernel's (uinput). KWin's fake input can't say what kind
//! of device scrolls, and KWin then sends windows no `wl_pointer.axis_source`. The protocol allows
//! that, but some toolkits (GPUI: Zed, Discord) take such a scroll for a wheel without steps and
//! ignore it. A real wheel has both.
//!
//! Needs write access to /dev/uinput, which not every system gives its users.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;

use anyhow::{Context, Result};

const NAME: &[u8] = b"Halcyon VR scroll wheel";

// linux/input-event-codes.h
const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_REL: u16 = 2;
const REL_X: u16 = 0x00;
const REL_Y: u16 = 0x01;
const REL_HWHEEL: u16 = 0x06;
const REL_WHEEL: u16 = 0x08;
const REL_WHEEL_HI_RES: u16 = 0x0b;
const REL_HWHEEL_HI_RES: u16 = 0x0c;
const BTN_LEFT: u16 = 0x110;
const BUS_VIRTUAL: u16 = 0x06;

/// `PointerScroll`'s units in one notch of the wheel. More than the usual 10: apps scroll several
/// lines per notch, and a fully tilted stick (200 units a second) would race through 20 of them.
const NOTCH: f64 = 25.0;
/// The kernel's high-resolution units in one.
const HI_RES: i32 = 120;

/// linux/uinput.h: _IOC(dir, 'U', nr, size).
const fn ioc(dir: libc::c_ulong, nr: libc::c_ulong, size: usize) -> libc::c_ulong {
    (dir << 30) | ((size as libc::c_ulong) << 16) | ((b'U' as libc::c_ulong) << 8) | nr
}
const UI_DEV_CREATE: libc::c_ulong = ioc(0, 1, 0);
const UI_DEV_SETUP: libc::c_ulong = ioc(1, 3, size_of::<libc::uinput_setup>());
const UI_SET_EVBIT: libc::c_ulong = ioc(1, 100, size_of::<libc::c_int>());
const UI_SET_KEYBIT: libc::c_ulong = ioc(1, 101, size_of::<libc::c_int>());
const UI_SET_RELBIT: libc::c_ulong = ioc(1, 102, size_of::<libc::c_int>());
const fn ui_get_sysname(len: usize) -> libc::c_ulong {
    ioc(2, 44, len)
}

/// Turns scrolled distances into a wheel's steps, and keeps what is left over.
#[derive(Default)]
struct Steps {
    rest: f64,
    /// High-resolution units since the last whole notch.
    part: i32,
}

impl Steps {
    /// High-resolution units and whole notches for a distance.
    fn add(&mut self, distance: f64) -> (i32, i32) {
        self.rest += distance / NOTCH * f64::from(HI_RES);
        let fine = self.rest.trunc();
        self.rest -= fine;
        let fine = fine as i32;
        if fine.signum() * self.part.signum() < 0 {
            self.part = 0;
        }
        let part = self.part.saturating_add(fine);
        self.part = part % HI_RES;
        (fine, part / HI_RES)
    }
}

pub struct Wheel {
    device: File,
    /// Its name in /dev/input, which is also KWin's for it.
    event: String,
    x: Steps,
    y: Steps,
}

impl Wheel {
    /// The desktop takes a moment to find it. It is gone when this is dropped.
    pub fn new() -> Result<Self> {
        let device = OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open("/dev/uinput").context("opening /dev/uinput")?;
        // Without a button and movement, neither udev nor libinput takes it for a mouse.
        for (set, code) in [
            (UI_SET_EVBIT, EV_KEY),
            (UI_SET_KEYBIT, BTN_LEFT),
            (UI_SET_EVBIT, EV_REL),
            (UI_SET_RELBIT, REL_X),
            (UI_SET_RELBIT, REL_Y),
            (UI_SET_RELBIT, REL_WHEEL),
            (UI_SET_RELBIT, REL_WHEEL_HI_RES),
            (UI_SET_RELBIT, REL_HWHEEL),
            (UI_SET_RELBIT, REL_HWHEEL_HI_RES),
        ] {
            // SAFETY: these take an int by value.
            check(unsafe { libc::ioctl(device.as_raw_fd(), set as _, libc::c_int::from(code)) })?;
        }
        // SAFETY: plain numbers, for which zero is valid.
        let mut setup: libc::uinput_setup = unsafe { std::mem::zeroed() };
        setup.id.bustype = BUS_VIRTUAL;
        for (to, from) in setup.name.iter_mut().zip(NAME) {
            *to = *from as libc::c_char;
        }
        // SAFETY: a valid `uinput_setup`, only read; the other takes nothing.
        unsafe {
            check(libc::ioctl(device.as_raw_fd(), UI_DEV_SETUP as _, &setup))?;
            check(libc::ioctl(device.as_raw_fd(), UI_DEV_CREATE as _))?;
        }
        let event = event_name(&device).context("finding the new wheel")?;
        Ok(Self { device, event, x: Steps::default(), y: Steps::default() })
    }

    pub fn event(&self) -> &str {
        &self.event
    }

    /// In `PointerScroll`'s units: positive is right and down.
    pub fn scroll(&mut self, dx: f64, dy: f64) -> std::io::Result<()> {
        // A wheel's own direction is up.
        let (fine_y, notches_y) = self.y.add(-dy);
        let (fine_x, notches_x) = self.x.add(dx);
        let mut events: Vec<libc::input_event> = [
            (REL_WHEEL_HI_RES, fine_y),
            (REL_WHEEL, notches_y),
            (REL_HWHEEL_HI_RES, fine_x),
            (REL_HWHEEL, notches_x),
        ]
        .into_iter()
        .filter(|(_, value)| *value != 0)
        .map(|(code, value)| event(EV_REL, code, value))
        .collect();
        if events.is_empty() {
            return Ok(());
        }
        events.push(event(EV_SYN, 0, 0));
        // SAFETY: the events' own memory, in the layout the kernel reads.
        let bytes = unsafe { std::slice::from_raw_parts(events.as_ptr().cast::<u8>(), size_of_val(&events[..])) };
        self.device.write_all(bytes)
    }
}

/// The kernel puts the time in.
fn event(type_: u16, code: u16, value: i32) -> libc::input_event {
    // SAFETY: plain numbers, for which zero is valid.
    let mut e: libc::input_event = unsafe { std::mem::zeroed() };
    (e.type_, e.code, e.value) = (type_, code, value);
    e
}

fn check(result: libc::c_int) -> std::io::Result<()> {
    if result < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
}

fn event_name(device: &File) -> Result<String> {
    let mut name = [0u8; 64];
    // SAFETY: the kernel writes at most the length the request carries.
    check(unsafe { libc::ioctl(device.as_raw_fd(), ui_get_sysname(name.len()) as _, name.as_mut_ptr()) })?;
    let name = std::ffi::CStr::from_bytes_until_nul(&name)?.to_str()?;
    std::fs::read_dir(format!("/sys/devices/virtual/input/{name}"))?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .find(|n| n.starts_with("event"))
        .context("it has no event device")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ioctl_numbers_are_those_of_uinput_h() {
        assert_eq!(UI_DEV_CREATE, 0x5501);
        assert_eq!(UI_DEV_SETUP, 0x405C_5503);
        assert_eq!(UI_SET_EVBIT, 0x4004_5564);
        assert_eq!(UI_SET_KEYBIT, 0x4004_5565);
        assert_eq!(UI_SET_RELBIT, 0x4004_5566);
        assert_eq!(ui_get_sysname(64), 0x8040_552C);
    }

    #[test]
    fn small_distances_add_up_to_whole_notches() {
        let mut s = Steps::default();
        let (mut fine, mut notches) = (0, 0);
        for _ in 0..90 {
            let (f, n) = s.add(NOTCH / 30.0 + 1e-9);
            fine += f;
            notches += n;
        }
        assert_eq!((fine, notches), (360, 3));
    }

    #[test]
    fn a_turn_back_starts_a_new_notch() {
        let mut s = Steps::default();
        assert_eq!(s.add(0.9 * NOTCH), (108, 0));
        assert_eq!(s.add(-0.9 * NOTCH), (-108, 0));
        assert_eq!(s.add(-0.1 * NOTCH), (-12, -1));
        assert_eq!(s.add(2.5 * NOTCH), (300, 2));
    }

    #[test]
    #[ignore = "requires access to /dev/uinput; the desktop sees a new mouse for a moment"]
    fn the_kernel_takes_it_for_a_wheel() {
        let wheel = Wheel::new().unwrap();
        let relative = std::fs::read_to_string(format!("/sys/class/input/{}/device/capabilities/rel", wheel.event())).unwrap();
        // X, Y and both wheels, each also in high resolution.
        assert_eq!(relative.trim(), "1943");
    }
}
