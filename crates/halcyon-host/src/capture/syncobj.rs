//! Whether Vulkan really shares a DRM syncobj, which explicit sync with the desktop needs. Vulkan
//! has no handle type for one: Mesa's drivers take it as an OPAQUE_FD, others need not, and saying
//! that they import OPAQUE_FD timelines doesn't tell. So one is made, imported and signalled here,
//! before any stream asks for them.

use std::ffi::CStr;
use std::fs::File;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

use anyhow::{Context, Result, ensure};
use ash::vk;

use super::dmabuf::Importer;

#[repr(C)]
#[derive(Default)]
struct Create {
    handle: u32,
    flags: u32,
}

#[repr(C)]
#[derive(Default)]
struct Destroy {
    handle: u32,
    pad: u32,
}

#[repr(C)]
#[derive(Default)]
struct HandleToFd {
    handle: u32,
    flags: u32,
    fd: i32,
    pad: u32,
}

#[repr(C)]
#[derive(Default)]
struct TimelineArray {
    handles: u64,
    points: u64,
    count_handles: u32,
    flags: u32,
}

/// drm.h: DRM_IOWR(nr, T).
const fn iowr<T>(nr: libc::c_ulong) -> libc::c_ulong {
    (3 << 30) | ((size_of::<T>() as libc::c_ulong) << 16) | ((b'd' as libc::c_ulong) << 8) | nr
}

fn call<T>(card: &File, nr: libc::c_ulong, arg: &mut T, what: &str) -> Result<()> {
    let r = unsafe { libc::ioctl(card.as_raw_fd(), iowr::<T>(nr), arg as *mut T) };
    if r == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()).with_context(|| what.to_string()) }
}

/// A syncobj on the GPU's render node.
struct Syncobj<'a> {
    card: &'a File,
    handle: u32,
}

impl<'a> Syncobj<'a> {
    fn new(card: &'a File) -> Result<Self> {
        let mut c = Create::default();
        call(card, 0xBF, &mut c, "creating a syncobj")?;
        Ok(Self { card, handle: c.handle })
    }

    fn open(card: &'a File, fd: RawFd) -> Result<Self> {
        let mut h = HandleToFd { fd, ..Default::default() };
        call(card, 0xC2, &mut h, "opening a syncobj")?;
        Ok(Self { card, handle: h.handle })
    }

    fn fd(&self) -> Result<OwnedFd> {
        let mut h = HandleToFd { handle: self.handle, fd: -1, ..Default::default() };
        call(self.card, 0xC1, &mut h, "exporting a syncobj")?;
        Ok(unsafe { OwnedFd::from_raw_fd(h.fd) })
    }

    fn signal(&self, point: u64) -> Result<()> {
        let mut a = TimelineArray { handles: &raw const self.handle as u64, points: &raw const point as u64, count_handles: 1, flags: 0 };
        call(self.card, 0xCD, &mut a, "signalling a syncobj")
    }
}

/// Signals a point from the CPU, where Vulkan can't.
pub fn signal(card: &File, fd: RawFd, point: u64) -> Result<()> {
    Syncobj::open(card, fd)?.signal(point)
}

impl Drop for Syncobj<'_> {
    fn drop(&mut self) {
        let _ = call(self.card, 0xC0, &mut Destroy { handle: self.handle, pad: 0 }, "destroying a syncobj");
    }
}

pub fn render_node(instance: &ash::Instance, pdev: vk::PhysicalDevice) -> Result<File> {
    let exts = unsafe { instance.enumerate_device_extension_properties(pdev)? };
    let name: &CStr = ash::ext::physical_device_drm::NAME;
    ensure!(exts.iter().any(|e| e.extension_name_as_c_str() == Ok(name)), "the driver doesn't name its render node");
    let mut drm = vk::PhysicalDeviceDrmPropertiesEXT::default();
    let mut props = vk::PhysicalDeviceProperties2::default().push_next(&mut drm);
    unsafe { instance.get_physical_device_properties2(pdev, &mut props) };
    ensure!(drm.has_render != 0, "the GPU has no render node");
    let path = format!("/dev/dri/renderD{}", drm.render_minor);
    File::options().read(true).write(true).open(&path).with_context(|| format!("opening {path}"))
}

/// Fails if a point signalled on a syncobj isn't seen by the semaphore imported from it.
pub fn check(importer: &Importer, card: &File, device: &ash::Device) -> Result<()> {
    let obj = Syncobj::new(card)?;
    let sem = importer.import_timeline(obj.fd()?.as_raw_fd())?;
    let seen = signal(card, obj.fd()?.as_raw_fd(), 7).and_then(|()| Ok(unsafe { device.get_semaphore_counter_value(sem) }?));
    importer.destroy_semaphore(sem);
    let seen = seen?;
    ensure!(seen == 7, "the imported semaphore is at {seen}, not at the 7 that was signalled");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::device::VkContext;

    #[test]
    fn the_ioctl_numbers_are_those_of_drm_h() {
        assert_eq!(iowr::<Create>(0xBF), 0xC008_64BF);
        assert_eq!(iowr::<Destroy>(0xC0), 0xC008_64C0);
        assert_eq!(iowr::<HandleToFd>(0xC1), 0xC010_64C1);
        assert_eq!(iowr::<TimelineArray>(0xCD), 0xC018_64CD);
    }

    #[test]
    #[ignore = "requires a GPU whose driver shares syncobjs (Mesa)"]
    fn a_shared_syncobj_passes_and_another_fd_fails() {
        let vkc = VkContext::standalone().unwrap();
        let importer = Importer::new(&vkc);
        check(&importer, &render_node(&vkc.instance, vkc.physical_device).unwrap(), &vkc.device).unwrap();
        let other = File::open("/dev/null").unwrap();
        assert!(importer.import_timeline(other.as_raw_fd()).is_err());
    }
}
