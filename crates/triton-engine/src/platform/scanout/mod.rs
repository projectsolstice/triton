//! Scanout-capable fullscreen presentation. A synchronized child keeps Mesa's
//! wl_egl_window and its buffer-age history separate from direct attachments.
pub(crate) mod linux;
use super::*;
use crate::image::ImageId;
use smithay_client_toolkit::{
    dispatch2::Dispatch2,
    reexports::protocols::wp::{
        linux_dmabuf::zv1::client::{
            zwp_linux_buffer_params_v1 as params, zwp_linux_dmabuf_v1 as dma,
        },
        linux_drm_syncobj::v1::client::{
            wp_linux_drm_syncobj_manager_v1 as manager,
            wp_linux_drm_syncobj_surface_v1 as surface_sync,
            wp_linux_drm_syncobj_timeline_v1 as timeline,
        },
    },
};
use std::{
    os::fd::AsFd,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use wayland_client::{
    Proxy,
    protocol::{wl_buffer, wl_subcompositor, wl_subsurface},
};
type Manager = manager::WpLinuxDrmSyncobjManagerV1;
type Timeline = timeline::WpLinuxDrmSyncobjTimelineV1;
type SurfaceSync = surface_sync::WpLinuxDrmSyncobjSurfaceV1;
type Params = params::ZwpLinuxBufferParamsV1;
type Buffer = wl_buffer::WlBuffer;

pub(super) struct Globals {
    sub: wl_subcompositor::WlSubcompositor,
    dma: dma::ZwpLinuxDmabufV1,
    sync: Option<Manager>,
}
impl Globals {
    pub(super) fn bind<A: ShellApp>(
        g: &wayland_client::globals::GlobalList,
        q: &QueueHandle<Runtime<A>>,
    ) -> Option<Self> {
        Some(Self {
            sub: g.bind(q, 1..=1, GlobalData).ok()?,
            dma: g.bind(q, 3..=3, GlobalData).ok()?,
            sync: g.bind(q, 1..=1, GlobalData).ok(),
        })
    }
}

macro_rules! passive {
    ($module:ident,$name:ident) => {
        impl<A: ShellApp> Dispatch2<$module::$name, Runtime<A>> for GlobalData {
            fn event(
                &self,
                _: &mut Runtime<A>,
                _: &$module::$name,
                _: $module::Event,
                _: &Connection,
                _: &QueueHandle<Runtime<A>>,
            ) {
            }
        }
    };
}
passive!(wl_subsurface, WlSubsurface);
passive!(dma, ZwpLinuxDmabufV1);
passive!(manager, WpLinuxDrmSyncobjManagerV1);
passive!(timeline, WpLinuxDrmSyncobjTimelineV1);
passive!(surface_sync, WpLinuxDrmSyncobjSurfaceV1);

#[derive(Default)]
struct Busy(AtomicBool);
impl<A: ShellApp> Dispatch2<Buffer, Runtime<A>> for Busy {
    fn event(
        &self,
        _: &mut Runtime<A>,
        _: &Buffer,
        event: wl_buffer::Event,
        _: &Connection,
        _: &QueueHandle<Runtime<A>>,
    ) {
        if matches!(event, wl_buffer::Event::Release) {
            self.0.store(false, Ordering::Relaxed);
        }
    }
}

impl<A: ShellApp> Dispatch2<Params, Runtime<A>> for SurfaceTag<A::SurfaceId> {
    fn event(
        &self,
        rt: &mut Runtime<A>,
        p: &Params,
        event: params::Event,
        _: &Connection,
        q: &QueueHandle<Runtime<A>>,
    ) {
        // Creation is asynchronous: an unsupported format/modifier must
        // never cause a fatal create_immed protocol error.
        p.destroy();
        let plane = rt
            .hosts
            .get_mut(&self.0)
            .and_then(|host| host.scanout.as_mut());
        let slot = plane.and_then(|plane| plane.slots.iter_mut().find(|s| s.params == *p));
        match (slot, event) {
            (Some(s), params::Event::Created { buffer }) => s.buffer = Some(buffer),
            (None, params::Event::Created { buffer }) => buffer.destroy(),
            (Some(_), params::Event::Failed) => rt.scanout_globals = None,
            _ => return,
        }
        if let Some(host) = rt.hosts.get_mut(&self.0) {
            host.damage.mark_full();
            present::redraw(host, q);
        }
    }
    fn event_created_child(
        _: u16,
        q: &QueueHandle<Runtime<A>>,
    ) -> Arc<dyn wayland_client::backend::ObjectData> {
        q.make_data::<Buffer, _>(Busy::default())
    }
}

struct Slot {
    image: ImageId,
    params: Params,
    buffer: Option<Buffer>,
    timeline: Option<(linux::Timeline, Timeline)>,
}
impl Slot {
    fn available(&self) -> bool {
        let Some(b) = &self.buffer else { return false };
        match &self.timeline {
            Some((t, _)) => t.available(),
            None => b
                .data::<Busy>()
                .is_some_and(|s| !s.0.load(Ordering::Relaxed)),
        }
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        if let Some(b) = self.buffer.take() {
            b.destroy()
        }
        if let Some((_, t)) = self.timeline.take() {
            t.destroy()
        }
    }
}

pub(super) struct Plane {
    surface: wl_surface::WlSurface,
    sub: wl_subsurface::WlSubsurface,
    viewport: wp_viewport::WpViewport,
    sync: Option<SurfaceSync>,
    size: (u32, u32),
    logical: (u32, u32),
    slots: Vec<Slot>,
    shown: bool,
}
impl Drop for Plane {
    fn drop(&mut self) {
        if let Some(s) = self.sync.take() {
            s.destroy()
        }
        self.viewport.destroy();
        self.sub.destroy();
        self.surface.destroy();
    }
}
impl Plane {
    pub(super) fn remove_images(&self, images: &mut ImageStore) {
        for s in &self.slots {
            images.remove(s.image);
        }
    }
    fn create<A: ShellApp>(
        rt: &mut Runtime<A>,
        id: A::SurfaceId,
        q: &QueueHandle<Runtime<A>>,
    ) -> Option<Self> {
        let host = rt.hosts.get(&id)?;
        let g = rt.scanout_globals.as_ref()?;
        let viewporter = rt.viewporter.as_ref()?;
        let (w, h) = host.buffer;
        let buffers = linux::allocate(w, h)?;
        let mut timelines = g.sync.as_ref().and_then(|_| {
            (0..buffers.len())
                .map(|_| linux::Timeline::new())
                .collect::<Option<Vec<_>>>()
        });
        let input = Region::new(&rt.compositor).ok()?;
        let opaque = Region::new(&rt.compositor).ok()?;
        opaque.add(0, 0, host.logical.0 as i32, host.logical.1 as i32);
        let surface = rt.compositor.create_surface(q);
        surface.set_input_region(Some(input.wl_region()));
        surface.set_opaque_region(Some(opaque.wl_region()));
        let sub = g
            .sub
            .get_subsurface(&surface, host.wl_surface(), q, GlobalData);
        let viewport = viewporter.get_viewport(&surface, q, SurfaceTag(id));
        viewport.set_destination(host.logical.0 as i32, host.logical.1 as i32);
        let sync = g
            .sync
            .as_ref()
            .filter(|_| timelines.is_some())
            .map(|m| m.get_surface(&surface, q, GlobalData));
        let slots = buffers
            .into_iter()
            .map(|data| {
                let timeline = timelines.as_mut().and_then(Vec::pop).map(|(local, fd)| {
                    let remote = g
                        .sync
                        .as_ref()
                        .expect("validated scanout state")
                        .import_timeline(fd.as_fd(), q, GlobalData);
                    (local, remote)
                });
                let p = g.dma.create_params(q, SurfaceTag(id));
                let plane = &data.planes[0];
                p.add(plane.fd.as_fd(), 0, plane.offset, plane.stride, 0, 0);
                p.create(w as i32, h as i32, data.fourcc, params::Flags::empty());
                Slot {
                    image: rt.images.insert_dmabuf(data),
                    params: p,
                    buffer: None,
                    timeline,
                }
            })
            .collect();
        Some(Self {
            surface,
            sub,
            viewport,
            sync,
            size: (w, h),
            logical: host.logical,
            slots,
            shown: false,
        })
    }
}

impl<A: ShellApp> Runtime<A> {
    pub(super) fn try_scanout(&mut self, id: A::SurfaceId, q: &QueueHandle<Self>) -> bool {
        let Some(host) = self.hosts.get(&id) else {
            return false;
        };
        let size = host.buffer;
        let candidate = self
            .draw_list
            .scanout_image(size.0, size.1)
            .filter(|(src, _)| {
                host.window_fullscreen
                    && self.scanout_globals.is_some()
                    && self.viewporter.is_some()
                    && self
                        .gpu
                        .as_ref()
                        .is_some_and(|gpu| gpu.can_scanout(*src, size))
            });
        if host
            .scanout
            .as_ref()
            .is_some_and(|p| candidate.is_none() || p.size != size || p.logical != host.logical)
        {
            let host = self.hosts.get_mut(&id).expect("validated scanout state");
            let plane = host.scanout.take().expect("validated scanout state");
            plane.remove_images(&mut self.images);
            host.damage.mark_full();
        }
        let Some((src, flip)) = candidate else {
            return false;
        };
        if self.hosts[&id].scanout.is_none() {
            let Some(plane) = Plane::create(self, id, q) else {
                self.scanout_globals = None;
                return false;
            };
            self.hosts
                .get_mut(&id)
                .expect("validated scanout state")
                .scanout = Some(plane);
            return false;
        }
        let host = self.hosts.get_mut(&id).expect("validated scanout state");
        let plane = host.scanout.as_mut().expect("validated scanout state");
        let Some(slot) = plane.slots.iter_mut().find(|s| s.available()) else {
            if plane.shown {
                // All buffers leased. Fall back immediately; a stalled output
                // must never hold up input or lose the final guest frame.
                plane.remove_images(&mut self.images);
                host.scanout = None;
                host.damage.mark_full();
            }
            return false;
        };
        let b = slot.buffer.as_ref().expect("validated scanout state");
        let fence = self
            .gpu
            .as_ref()
            .expect("validated scanout state")
            .scanout_blit(
                &self.egl,
                src,
                slot.image,
                flip,
                self.draw_list.scanout_cursor(size.0, size.1),
            );
        let ready = fence.is_some_and(|fd| {
            if let (Some(sync), Some((t, remote))) = (&plane.sync, &mut slot.timeline) {
                let Some((a, r)) = t.submit(&fd) else {
                    return false;
                };
                sync.set_acquire_point(remote, (a >> 32) as u32, a as u32);
                sync.set_release_point(remote, (r >> 32) as u32, r as u32);
            } else {
                b.data::<Busy>()
                    .expect("validated scanout state")
                    .0
                    .store(true, Ordering::Relaxed);
            }
            true
        });
        if !ready {
            plane.remove_images(&mut self.images);
            host.scanout = None;
            host.damage.mark_full();
            self.scanout_globals = None;
            return false;
        }
        if !plane.shown {
            tracing::info!(
                ?size,
                explicit = plane.sync.is_some(),
                "presenting fullscreen DMA-BUF plane"
            );
        }
        #[cfg(test)]
        nested::ATTACHMENTS.fetch_add(1, Ordering::Relaxed);
        plane.shown = true;
        plane.surface.attach(Some(b), 0, 0);
        plane.surface.damage(0, 0, i32::MAX, i32::MAX);
        plane.surface.commit();
        if !host.frame_pending {
            host.wl_surface()
                .frame(q, FrameCallbackData(host.wl_surface().clone()));
            host.frame_pending = true;
        }
        host.wl_surface().commit();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires DRM render node, native EGL fences and GBM"]
    fn blit_and_timeline() {
        let egl = egl::Egl::headless().unwrap();
        egl.make_current(None).unwrap();
        let mut gpu = crate::gpu::Gpu::new(egl.glow()).unwrap();
        gpu.set_dmabuf_importer(egl.dmabuf_importer());
        let mut store = ImageStore::new();
        let mut buffers = linux::allocate(256, 256).expect("GBM linear XRGB");
        let src = store.insert_dmabuf(buffers.pop().unwrap());
        let dst = store.insert_dmabuf(buffers.pop().unwrap());
        gpu.sync_images(&mut store);
        assert!(gpu.can_scanout(src, (256, 256)));
        let fence = gpu
            .scanout_blit(&egl, src, dst, false, None)
            .expect("native fence");
        let (mut timeline, _fd) = linux::Timeline::new().unwrap();
        assert!(timeline.available());
        assert_eq!(timeline.submit(&fence), Some((1, 2)));
        assert!(!timeline.available());
        timeline.signal_release(&fence);
        assert!(timeline.available());
        assert_eq!(timeline.submit(&fence), Some((3, 4)));
        assert!(!timeline.available());
        timeline.signal_release(&fence);
        assert!(timeline.available());
    }
}

#[cfg(test)]
mod nested {
    use super::*;
    use crate::{Element, ImageStyle, image};
    use std::{cell::Cell, time::Duration};

    pub(super) static ATTACHMENTS: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);
    #[derive(Default)]
    struct Stream {
        requested: Cell<(u32, u32)>,
        image: Option<(ImageId, (u32, u32))>,
        ticks: u32,
    }
    impl DesktopApp for Stream {
        type Message = ();
        type Timer = ();
        fn window(&self) -> (WindowSpec, (u32, u32)) {
            (
                WindowSpec {
                    title: "Scanout test".into(),
                    app_id: "triton.scanout".into(),
                    min_size: None,
                },
                (640, 480),
            )
        }
        fn on_start(&mut self, _: Instant) -> Vec<AppCommand<DesktopWindow, ()>> {
            vec![
                AppCommand::SetFullscreen(DesktopWindow, true),
                AppCommand::ScheduleTimer {
                    tag: (),
                    delay: Duration::from_millis(50),
                },
            ]
        }
        fn update(&mut self, _: (), _: Instant) -> Vec<AppCommand<DesktopWindow, ()>> {
            vec![]
        }
        fn on_timer(&mut self, _: (), _: Instant) -> Vec<AppCommand<DesktopWindow, ()>> {
            self.ticks += 1;
            if self.ticks == 500 {
                return vec![AppCommand::Quit];
            }
            vec![
                AppCommand::Redraw(DesktopWindow),
                AppCommand::ScheduleTimer {
                    tag: (),
                    delay: Duration::from_millis(50),
                },
            ]
        }
        fn view(&self, c: &mut ViewContext<'_>) -> Element<()> {
            let px = |v: u32| (v as f32 * c.scale).round() as u32;
            self.requested
                .set((px(c.logical_size.0), px(c.logical_size.1)));
            if let Some((id, _)) = self.image
                && !(190..270).contains(&self.ticks)
            {
                image(id, ImageStyle::default()).w_full().h_full()
            } else {
                crate::box_().w_full().h_full()
            }
        }
        fn sync_frame_images(&mut self, images: &mut ImageStore) {
            let size = self.requested.get();
            if size.0 == 0 {
                return;
            }
            if let Some((id, old)) = self.image {
                if old == size {
                    images.mark_updated(id);
                    return;
                }
                images.remove(id);
            }
            let data = linux::allocate(size.0, size.1).unwrap().pop().unwrap();
            self.image = Some((images.insert_dmabuf(data), size));
        }
    }
    #[test]
    #[ignore = "run inside an isolated nested Wayland compositor with hardware EGL"]
    fn fullscreen_plane_cycle() {
        let _ = tracing_subscriber::fmt().try_init();
        run_desktop(Stream::default()).unwrap();
        assert!(ATTACHMENTS.load(Ordering::Relaxed) > 3, "no buffer reuse");
    }
}
