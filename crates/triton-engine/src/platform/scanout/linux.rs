//! Linux scanout allocation and explicit synchronization. Each slot has its
//! own timeline so an out-of-order release cannot free a different buffer.
#![allow(unsafe_code, reason = "GBM and DRM kernel ABI")]
use crate::image::{DmaBufData, DmaBufPlane};
use std::{
    ffi::c_void,
    fs::File,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
};

pub(super) const XRGB: u32 = u32::from_le_bytes(*b"XR24");

pub(super) fn render_node() -> Option<File> {
    // On multi-GPU systems let EGL handle device selection and PRIME.
    let mut nodes = std::fs::read_dir("/dev/dri")
        .ok()?
        .flatten()
        .filter(|e| e.file_name().as_encoded_bytes().starts_with(b"renderD"));
    let node = nodes.next()?;
    if nodes.next().is_some() {
        return None;
    }
    File::options()
        .read(true)
        .write(true)
        .open(node.path())
        .ok()
}

pub(super) fn allocate(w: u32, h: u32) -> Option<Vec<DmaBufData>> {
    type Ptr = *mut c_void;
    let node = render_node()?;
    // SAFETY: load all entry points before creating resources. The device
    // outlives every BO and the exported PRIME descriptors own the storage.
    unsafe {
        let lib = libloading::Library::new("libgbm.so.1").ok()?;
        let create = lib
            .get::<unsafe extern "C" fn(i32) -> Ptr>(b"gbm_create_device")
            .ok()?;
        let destroy = lib
            .get::<unsafe extern "C" fn(Ptr)>(b"gbm_device_destroy")
            .ok()?;
        let alloc = lib
            .get::<unsafe extern "C" fn(Ptr, u32, u32, u32, *const u64, u32, u32) -> Ptr>(
                b"gbm_bo_create_with_modifiers2",
            )
            .ok()?;
        let free = lib
            .get::<unsafe extern "C" fn(Ptr)>(b"gbm_bo_destroy")
            .ok()?;
        let export = lib
            .get::<unsafe extern "C" fn(Ptr) -> i32>(b"gbm_bo_get_fd")
            .ok()?;
        let stride = lib
            .get::<unsafe extern "C" fn(Ptr) -> u32>(b"gbm_bo_get_stride")
            .ok()?;
        let modifier = lib
            .get::<unsafe extern "C" fn(Ptr) -> u64>(b"gbm_bo_get_modifier")
            .ok()?;
        let dev = create(node.as_raw_fd());
        if dev.is_null() {
            return None;
        }
        let buffers = (0..3)
            .map(|_| {
                const SCANOUT_RENDER: u32 = 1 | 4;
                let bo = alloc(dev, w, h, XRGB, &0u64, 1, SCANOUT_RENDER);
                if bo.is_null() {
                    return None;
                }
                let pitch = stride(bo);
                let layout = modifier(bo);
                let raw = export(bo);
                free(bo);
                if raw < 0 {
                    return None;
                }
                let fd = OwnedFd::from_raw_fd(raw);
                if layout != 0 {
                    return None;
                }
                DmaBufData::single_plane(
                    w,
                    h,
                    XRGB,
                    layout,
                    false,
                    DmaBufPlane {
                        fd,
                        offset: 0,
                        stride: pitch,
                    },
                )
            })
            .collect();
        destroy(dev);
        buffers
    }
}

#[repr(C)]
struct Handle {
    handle: u32,
    flags: u32,
    fd: i32,
    pad: u32,
}
#[repr(C)]
struct Transfer {
    src: u32,
    dst: u32,
    from: u64,
    to: u64,
    flags: u32,
    pad: u32,
}
#[repr(C)]
struct Query {
    handles: u64,
    points: u64,
    count: u32,
    flags: u32,
}

fn drm<T>(file: &File, n: u32, data: &mut T) -> Option<()> {
    // SAFETY: all callers use the matching drm.h repr(C) request. No
    // pointers are retained by the kernel after these synchronous ioctls.
    (unsafe { libc::ioctl(file.as_raw_fd(), libc::_IOWR::<T>(b'd' as u32, n), data) } == 0)
        .then_some(())
}

pub(super) struct Timeline {
    // Closing this private DRM file also drops both syncobj handles.
    file: File,
    timeline: u32,
    binary: u32,
    release: u64,
}
impl Timeline {
    pub(super) fn new() -> Option<(Self, OwnedFd)> {
        let file = render_node()?;
        let create = || {
            let mut args = [0u32; 2];
            drm(&file, 0xbf, &mut args)?;
            Some(args[0])
        };
        let timeline = create()?;
        let binary = create()?;
        let mut arg = Handle {
            handle: timeline,
            flags: 0,
            fd: -1,
            pad: 0,
        };
        drm(&file, 0xc1, &mut arg)?;
        if arg.fd < 0 {
            return None;
        }
        // SAFETY: DRM_IOCTL_SYNCOBJ_HANDLE_TO_FD returned a fresh syncobj fd.
        let fd = unsafe { OwnedFd::from_raw_fd(arg.fd) };
        Some((
            Self {
                file,
                timeline,
                binary,
                release: 0,
            },
            fd,
        ))
    }
    #[cfg(test)]
    pub(super) fn signal_release(&self, fence: &OwnedFd) {
        // Model a compositor that has completed its wait for the GPU blit.
        let mut p = libc::pollfd {
            fd: fence.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one initialized descriptor, held until poll returns.
        assert_eq!(unsafe { libc::poll(&mut p, 1, 3000) }, 1);
        assert_eq!(p.revents, libc::POLLIN);
        let mut args = Query {
            handles: std::ptr::addr_of!(self.timeline) as u64,
            points: std::ptr::addr_of!(self.release) as u64,
            count: 1,
            flags: 0,
        };
        drm(&self.file, 0xcd, &mut args).expect("signal release point");
    }
    pub(super) fn available(&self) -> bool {
        if self.release == 0 {
            return true;
        }
        let mut point = 0u64;
        let mut args = Query {
            handles: std::ptr::addr_of!(self.timeline) as u64,
            points: std::ptr::addr_of_mut!(point) as u64,
            count: 1,
            flags: 0,
        };
        drm(&self.file, 0xcb, &mut args).is_some() && point >= self.release
    }
    pub(super) fn submit(&mut self, fence: &OwnedFd) -> Option<(u64, u64)> {
        let release = self.release.checked_add(2)?;
        let acquire = release - 1;
        let mut arg = Handle {
            handle: self.binary,
            flags: 1,
            fd: fence.as_raw_fd(),
            pad: 0,
        };
        drm(&self.file, 0xc2, &mut arg)?;
        drm(
            &self.file,
            0xcc,
            &mut Transfer {
                src: self.binary,
                dst: self.timeline,
                from: 0,
                to: acquire,
                flags: 0,
                pad: 0,
            },
        )?;
        self.release = release;
        Some((acquire, release))
    }
}

#[repr(C)]
struct SyncFile {
    flags: u32,
    fd: i32,
}
/// Publish the GPU read completion to subsequent implicit-sync writers.
pub(crate) fn publish_read(data: &DmaBufData, fence: &OwnedFd) -> bool {
    import_fence(data, fence, 1)
}
/// Bridge the blit to compositors which rely on implicit DMA-BUF synchronization.
pub(crate) fn publish_write(data: &DmaBufData, fence: &OwnedFd) -> bool {
    import_fence(data, fence, 2)
}
fn import_fence(data: &DmaBufData, fence: &OwnedFd, flags: u32) -> bool {
    let args = SyncFile {
        flags,
        fd: fence.as_raw_fd(),
    };
    data.planes.iter().all(|p| {
        // SAFETY: DMA_BUF_IOCTL_IMPORT_SYNC_FILE takes this input struct by reference.
        unsafe {
            libc::ioctl(
                p.fd.as_raw_fd(),
                libc::_IOW::<SyncFile>(b'b' as u32, 3),
                &args,
            ) == 0
        }
    })
}
