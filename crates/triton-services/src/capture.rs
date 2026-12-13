//! On-demand window thumbnails over `ext-image-copy-capture-v1` and
//! `ext-foreign-toplevel-image-capture-source-manager-v1`.
//!
//! Zero background polling: capture sessions are created only when asked by
//! [`Command::CaptureWindows`], run sequentially (one SHM buffer at a time so
//! memory stays bounded even on 4K displays), offload pixel conversion and
//! downscaling to Tokio's blocking pool, and tear down immediately. Sending an
//! empty list cancels any queued or in-flight capture. Compositors without
//! these protocols simply ignore capture requests.

use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::fd::AsFd;
use std::path::PathBuf;

use tokio::sync::mpsc;
use tracing::debug;
use wayland_client::protocol::{wl_buffer, wl_registry, wl_shm, wl_shm_pool};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::{
    ext_foreign_toplevel_handle_v1::{self, ExtForeignToplevelHandleV1},
    ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1},
};
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
    ext_image_capture_source_v1::ExtImageCaptureSourceV1,
};
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1},
    ext_image_copy_capture_manager_v1::{self, ExtImageCopyCaptureManagerV1},
    ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
};

use crate::model::{Command, Event, WindowPreview};
use crate::runtime::{Sink, drain_latest};
use crate::wire::{Failure, Wire};

/// Maximum windows queued in a single capture request.
const MAX_WINDOWS: usize = 16;
/// Longest side kept for a window preview thumbnail (2x switcher card size).
const MAX_PREVIEW_SIDE: u32 = 480;
/// Refuse absurd compositor-reported buffer dimensions.
const MAX_BUFFER_SIDE: u32 = 8192;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PixelOrder {
    Rgba,
    Rgbx,
    Bgra,
    Bgrx,
}

/// Supported SHM formats in preference order (first match wins).
const SUPPORTED_FORMATS: &[(wl_shm::Format, PixelOrder)] = &[
    (wl_shm::Format::Abgr8888, PixelOrder::Rgba),
    (wl_shm::Format::Xbgr8888, PixelOrder::Rgbx),
    (wl_shm::Format::Argb8888, PixelOrder::Bgra),
    (wl_shm::Format::Xrgb8888, PixelOrder::Bgrx),
];

fn format_rank(format: wl_shm::Format) -> Option<usize> {
    SUPPORTED_FORMATS.iter().position(|(f, _)| *f == format)
}

struct PendingBuffer {
    file: File,
    pool: wl_shm_pool::WlShmPool,
    buffer: wl_buffer::WlBuffer,
    frame: ExtImageCopyCaptureFrameV1,
    width: u32,
    height: u32,
    order: PixelOrder,
}

impl PendingBuffer {
    fn destroy(self) {
        self.frame.destroy();
        self.buffer.destroy();
        self.pool.destroy();
    }
}

struct ActiveCapture {
    token: u64,
    window: u64,
    source: ExtImageCaptureSourceV1,
    session: ExtImageCopyCaptureSessionV1,
    size: Option<(u32, u32)>,
    format_index: Option<usize>,
    pending: Option<PendingBuffer>,
}

impl ActiveCapture {
    fn destroy(mut self) {
        if let Some(pending) = self.pending.take() {
            pending.destroy();
        }
        self.session.destroy();
        self.source.destroy();
    }
}

struct State {
    shm: Option<wl_shm::WlShm>,
    toplevel_list: Option<ExtForeignToplevelListV1>,
    source_manager: Option<ExtForeignToplevelImageCaptureSourceManagerV1>,
    capture_manager: Option<ExtImageCopyCaptureManagerV1>,
    /// Live toplevels keyed by niri's numeric window id (parsed from `identifier`).
    toplevels: HashMap<u64, ExtForeignToplevelHandleV1>,
    /// Reverse lookup so `Closed` cleans up in O(1) without scanning.
    handle_ids: HashMap<wayland_client::backend::ObjectId, u64>,
    /// Windows waiting to be captured sequentially (one SHM buffer at a time).
    queue: VecDeque<u64>,
    /// The single in-flight one-shot capture, if any.
    active: Option<ActiveCapture>,
    next_token: u64,
    sink: Sink,
}

impl State {
    fn new(sink: Sink) -> Self {
        Self {
            shm: None,
            toplevel_list: None,
            source_manager: None,
            capture_manager: None,
            toplevels: HashMap::new(),
            handle_ids: HashMap::new(),
            queue: VecDeque::new(),
            active: None,
            next_token: 1,
            sink,
        }
    }

    fn clear_captures(&mut self) {
        self.queue.clear();
        if let Some(active) = self.active.take() {
            active.destroy();
        }
    }

    fn cancel_active(&mut self, token: u64, qh: &QueueHandle<Self>) {
        if self.active.as_ref().is_some_and(|a| a.token == token)
            && let Some(active) = self.active.take()
        {
            active.destroy();
            self.start_next(qh);
        }
    }

    fn start_captures(&mut self, windows: &[u64], qh: &QueueHandle<Self>) {
        self.clear_captures();
        if self.shm.is_none() || self.source_manager.is_none() || self.capture_manager.is_none() {
            return;
        }
        self.queue.extend(windows.iter().copied().take(MAX_WINDOWS));
        self.start_next(qh);
    }

    fn start_next(&mut self, qh: &QueueHandle<Self>) {
        if self.active.is_some() {
            return;
        }
        let (Some(_), Some(source_mgr), Some(capture_mgr)) =
            (&self.shm, &self.source_manager, &self.capture_manager)
        else {
            self.queue.clear();
            return;
        };
        while let Some(window) = self.queue.pop_front() {
            let Some(handle) = self.toplevels.get(&window) else {
                continue;
            };
            let token = self.next_token;
            self.next_token = self.next_token.wrapping_add(1);
            let source = source_mgr.create_source(handle, qh, ());
            let session = capture_mgr.create_session(
                &source,
                ext_image_copy_capture_manager_v1::Options::empty(),
                qh,
                token,
            );
            self.active = Some(ActiveCapture {
                token,
                window,
                source,
                session,
                size: None,
                format_index: None,
                pending: None,
            });
            return;
        }
    }

    fn arm_frame(&mut self, token: u64, qh: &QueueHandle<Self>) {
        let Some(shm) = &self.shm else { return };
        let Some(active) = self.active.as_mut().filter(|a| a.token == token) else {
            return;
        };
        if active.pending.is_some() {
            return;
        }
        let Some(((width, height), fmt_idx)) = active.size.zip(active.format_index) else {
            return;
        };
        let (shm_format, order) = SUPPORTED_FORMATS[fmt_idx];
        let stride = width.saturating_mul(4);
        let byte_len = u64::from(stride).saturating_mul(u64::from(height));
        let valid_size =
            width > 0 && height > 0 && width <= MAX_BUFFER_SIDE && height <= MAX_BUFFER_SIDE;
        let setup = if valid_size {
            i32::try_from(byte_len).ok().and_then(|pool_size| {
                let file = tempfile::tempfile().ok()?;
                file.set_len(byte_len).ok()?;
                Some((file, pool_size))
            })
        } else {
            None
        };
        let Some((file, pool_size)) = setup else {
            self.cancel_active(token, qh);
            return;
        };
        let pool = shm.create_pool(file.as_fd(), pool_size, qh, ());
        let buffer = pool.create_buffer(
            0,
            width as i32,
            height as i32,
            stride as i32,
            shm_format,
            qh,
            (),
        );
        let frame = active.session.create_frame(qh, token);
        frame.attach_buffer(&buffer);
        frame.damage_buffer(0, 0, width as i32, height as i32);
        frame.capture();
        active.pending = Some(PendingBuffer {
            file,
            pool,
            buffer,
            frame,
            width,
            height,
            order,
        });
    }

    fn finish_frame(&mut self, token: u64, qh: &QueueHandle<Self>) {
        if !self.active.as_ref().is_some_and(|a| a.token == token) {
            return;
        }
        let Some(mut capture) = self.active.take() else {
            return;
        };
        if let Some(pending) = capture.pending.take() {
            let PendingBuffer {
                mut file,
                pool,
                buffer,
                frame,
                width,
                height,
                order,
            } = pending;
            frame.destroy();
            buffer.destroy();
            pool.destroy();
            let window = capture.window;
            let sink = self.sink.clone();
            // Offload file read, swizzle, and box-filter downscaling off the Tokio reactor.
            tokio::task::spawn_blocking(move || {
                let expected = (width as usize) * (height as usize) * 4;
                let mut raw = vec![0_u8; expected];
                if file.seek(SeekFrom::Start(0)).is_ok() && file.read_exact(&mut raw).is_ok() {
                    convert_to_rgba(&mut raw, order);
                    let (out_w, out_h, rgba) =
                        downscale_rgba(&raw, width, height, MAX_PREVIEW_SIDE);
                    sink.event(Event::WindowPreview(WindowPreview {
                        window,
                        width: out_w,
                        height: out_h,
                        rgba,
                    }));
                }
            });
        }
        capture.destroy();
        self.start_next(qh);
    }
}

fn convert_to_rgba(bytes: &mut [u8], order: PixelOrder) {
    match order {
        PixelOrder::Rgba => {}
        PixelOrder::Rgbx => {
            for px in bytes.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
        }
        PixelOrder::Bgra => {
            for px in bytes.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
            }
        }
        PixelOrder::Bgrx => {
            for px in bytes.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
                px[3] = 255;
            }
        }
    }
}

/// Area-averaged downscale so window thumbnails stay crisp and small in RAM/VRAM.
fn downscale_rgba(src: &[u8], width: u32, height: u32, max_side: u32) -> (u32, u32, Vec<u8>) {
    if width <= max_side && height <= max_side {
        return (width, height, src.to_vec());
    }
    let scale = f64::from(max_side) / f64::from(width.max(height));
    let dst_w = ((f64::from(width) * scale).round() as u32).max(1);
    let dst_h = ((f64::from(height) * scale).round() as u32).max(1);
    let mut dst = vec![0_u8; (dst_w as usize) * (dst_h as usize) * 4];
    let src_w = width as usize;
    let src_h = height as usize;
    let dw = dst_w as usize;
    let dh = dst_h as usize;

    for dy in 0..dh {
        let y0 = dy * src_h / dh;
        let y1 = ((dy + 1) * src_h / dh).max(y0 + 1).min(src_h);
        for dx in 0..dw {
            let x0 = dx * src_w / dw;
            let x1 = ((dx + 1) * src_w / dw).max(x0 + 1).min(src_w);
            let mut sum = [0_u64; 4];
            let count = ((y1 - y0) * (x1 - x0)) as u64;
            for sy in y0..y1 {
                let row = sy * src_w * 4;
                for sx in x0..x1 {
                    let off = row + sx * 4;
                    sum[0] += u64::from(src[off]);
                    sum[1] += u64::from(src[off + 1]);
                    sum[2] += u64::from(src[off + 2]);
                    sum[3] += u64::from(src[off + 3]);
                }
            }
            let out = (dy * dw + dx) * 4;
            let half = count / 2;
            dst[out] = ((sum[0] + half) / count) as u8;
            dst[out + 1] = ((sum[1] + half) / count) as u8;
            dst[out + 2] = ((sum[2] + half) / count) as u8;
            dst[out + 3] = ((sum[3] + half) / count) as u8;
        }
    }
    (dst_w, dst_h, dst)
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        (): &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        else {
            return;
        };
        if interface == wl_shm::WlShm::interface().name && state.shm.is_none() {
            state.shm = Some(registry.bind(name, version.min(1), qh, ()));
        } else if interface == ExtForeignToplevelListV1::interface().name
            && state.toplevel_list.is_none()
        {
            state.toplevel_list = Some(registry.bind(name, version.min(1), qh, ()));
        } else if interface == ExtForeignToplevelImageCaptureSourceManagerV1::interface().name
            && state.source_manager.is_none()
        {
            state.source_manager = Some(registry.bind(name, version.min(1), qh, ()));
        } else if interface == ExtImageCopyCaptureManagerV1::interface().name
            && state.capture_manager.is_none()
        {
            state.capture_manager = Some(registry.bind(name, version.min(1), qh, ()));
        }
    }
}

impl Dispatch<wl_shm::WlShm, ()> for State {
    fn event(
        _: &mut Self,
        _: &wl_shm::WlShm,
        _: wl_shm::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_shm_pool::WlShmPool, ()> for State {
    fn event(
        _: &mut Self,
        _: &wl_shm_pool::WlShmPool,
        _: wl_shm_pool::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_buffer::WlBuffer, ()> for State {
    fn event(
        _: &mut Self,
        _: &wl_buffer::WlBuffer,
        _: wl_buffer::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtForeignToplevelListV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtForeignToplevelListV1,
        event: ext_foreign_toplevel_list_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_foreign_toplevel_list_v1::Event::Finished = event {
            state.clear_captures();
            state.toplevels.clear();
            state.handle_ids.clear();
        }
    }

    wayland_client::event_created_child!(State, ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ExtForeignToplevelHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        handle: &ExtForeignToplevelHandleV1,
        event: ext_foreign_toplevel_handle_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_foreign_toplevel_handle_v1::Event::Identifier { identifier } => {
                if let Ok(window_id) = identifier.parse::<u64>() {
                    state.handle_ids.insert(handle.id(), window_id);
                    state.toplevels.insert(window_id, handle.clone());
                }
            }
            ext_foreign_toplevel_handle_v1::Event::Closed => {
                if let Some(window_id) = state.handle_ids.remove(&handle.id()) {
                    state.toplevels.remove(&window_id);
                }
                handle.destroy();
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtForeignToplevelImageCaptureSourceManagerV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &ExtForeignToplevelImageCaptureSourceManagerV1,
        _: wayland_protocols::ext::image_capture_source::v1::client::ext_foreign_toplevel_image_capture_source_manager_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtImageCaptureSourceV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &ExtImageCaptureSourceV1,
        _: wayland_protocols::ext::image_capture_source::v1::client::ext_image_capture_source_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtImageCopyCaptureManagerV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &ExtImageCopyCaptureManagerV1,
        _: ext_image_copy_capture_manager_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, u64> for State {
    fn event(
        state: &mut Self,
        _: &ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        &token: &u64,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            ext_image_copy_capture_session_v1::Event::BufferSize { width, height } => {
                if let Some(active) = state.active.as_mut().filter(|a| a.token == token) {
                    active.size = Some((width, height));
                }
            }
            ext_image_copy_capture_session_v1::Event::ShmFormat {
                format: WEnum::Value(format),
            } => {
                if let Some(rank) = format_rank(format)
                    && let Some(active) = state.active.as_mut().filter(|a| a.token == token)
                    && active.format_index.is_none_or(|cur| rank < cur)
                {
                    active.format_index = Some(rank);
                }
            }
            ext_image_copy_capture_session_v1::Event::Done => {
                state.arm_frame(token, qh);
            }
            ext_image_copy_capture_session_v1::Event::Stopped => {
                state.cancel_active(token, qh);
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, u64> for State {
    fn event(
        state: &mut Self,
        _: &ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        &token: &u64,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            ext_image_copy_capture_frame_v1::Event::Ready => {
                state.finish_frame(token, qh);
            }
            ext_image_copy_capture_frame_v1::Event::Failed { .. } => {
                state.cancel_active(token, qh);
            }
            _ => {}
        }
    }
}

pub(crate) async fn run(socket: PathBuf, mut commands: mpsc::Receiver<Command>, sink: Sink) {
    if let Err(err) = drive(&socket, &mut commands, sink).await {
        debug!(%err, "window capture client ended");
    }
}

async fn drive(
    socket: &std::path::Path,
    commands: &mut mpsc::Receiver<Command>,
    sink: Sink,
) -> Result<(), Failure> {
    let mut wire = Wire::connect(socket)?;
    let qh = wire.handle();
    let mut state = State::new(sink);
    wire.settle(&mut state)?;
    loop {
        tokio::select! {
            result = wire.read() => {
                result?;
                wire.settle(&mut state)?;
            }
            maybe = commands.recv() => {
                let Some(first) = maybe else {
                    state.clear_captures();
                    break;
                };
                for command in drain_latest(first, commands) {
                    if let Command::CaptureWindows(windows) = command {
                        state.start_captures(&windows, &qh);
                    }
                }
                wire.settle(&mut state)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::os::unix::net::UnixListener;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use wayland_protocols::ext::foreign_toplevel_list::v1::server::{
        ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1 as SrvHandle,
        ext_foreign_toplevel_list_v1::{self as srv_list, ExtForeignToplevelListV1 as SrvList},
    };
    use wayland_protocols::ext::image_capture_source::v1::server::{
        ext_foreign_toplevel_image_capture_source_manager_v1::{
            self as srv_src_mgr, ExtForeignToplevelImageCaptureSourceManagerV1 as SrvSrcMgr,
        },
        ext_image_capture_source_v1::ExtImageCaptureSourceV1 as SrvSrc,
    };
    use wayland_protocols::ext::image_copy_capture::v1::server::{
        ext_image_copy_capture_frame_v1::{
            self as srv_frame, ExtImageCopyCaptureFrameV1 as SrvFrame,
        },
        ext_image_copy_capture_manager_v1::{
            self as srv_cap_mgr, ExtImageCopyCaptureManagerV1 as SrvCapMgr,
        },
        ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1 as SrvSession,
    };
    use wayland_server::protocol::{
        wl_buffer::{self as srv_buf, WlBuffer as SrvBuf},
        wl_shm::{self as srv_shm, WlShm as SrvShm},
        wl_shm_pool::{self as srv_pool, WlShmPool as SrvPool},
    };
    use wayland_server::{
        Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New, Resource,
    };

    use super::*;

    struct MockServer {
        pool_files: HashMap<wayland_server::backend::ObjectId, File>,
        buf_pools: HashMap<wayland_server::backend::ObjectId, wayland_server::backend::ObjectId>,
        frame_bufs: HashMap<wayland_server::backend::ObjectId, wayland_server::backend::ObjectId>,
    }

    impl GlobalDispatch<SrvShm, ()> for MockServer {
        fn bind(
            _: &mut Self,
            _: &DisplayHandle,
            _: &Client,
            resource: New<SrvShm>,
            _: &(),
            data_init: &mut DataInit<'_, Self>,
        ) {
            let shm = data_init.init(resource, ());
            shm.format(srv_shm::Format::Xrgb8888);
        }
    }

    impl Dispatch<SrvShm, ()> for MockServer {
        fn request(
            state: &mut Self,
            _: &Client,
            _: &SrvShm,
            request: srv_shm::Request,
            _: &(),
            _: &DisplayHandle,
            data_init: &mut DataInit<'_, Self>,
        ) {
            if let srv_shm::Request::CreatePool { id, fd, .. } = request {
                let pool = data_init.init(id, ());
                state.pool_files.insert(pool.id(), File::from(fd));
            }
        }
    }

    impl Dispatch<SrvPool, ()> for MockServer {
        fn request(
            state: &mut Self,
            _: &Client,
            pool: &SrvPool,
            request: srv_pool::Request,
            _: &(),
            _: &DisplayHandle,
            data_init: &mut DataInit<'_, Self>,
        ) {
            if let srv_pool::Request::CreateBuffer { id, .. } = request {
                let buf = data_init.init(id, ());
                state.buf_pools.insert(buf.id(), pool.id());
            }
        }
    }

    impl Dispatch<SrvBuf, ()> for MockServer {
        fn request(
            _: &mut Self,
            _: &Client,
            _: &SrvBuf,
            _: srv_buf::Request,
            _: &(),
            _: &DisplayHandle,
            _: &mut DataInit<'_, Self>,
        ) {
        }
    }

    impl GlobalDispatch<SrvList, ()> for MockServer {
        fn bind(
            _: &mut Self,
            dh: &DisplayHandle,
            client: &Client,
            resource: New<SrvList>,
            _: &(),
            data_init: &mut DataInit<'_, Self>,
        ) {
            let list = data_init.init(resource, ());
            let handle = client
                .create_resource::<SrvHandle, (), Self>(dh, 1, ())
                .expect("handle");
            list.toplevel(&handle);
            handle.identifier("42".to_owned());
            handle.title("Ghostty".to_owned());
            handle.app_id("com.mitchellh.ghostty".to_owned());
            handle.done();
        }
    }

    impl Dispatch<SrvList, ()> for MockServer {
        fn request(
            _: &mut Self,
            _: &Client,
            _: &SrvList,
            _: srv_list::Request,
            _: &(),
            _: &DisplayHandle,
            _: &mut DataInit<'_, Self>,
        ) {
        }
    }

    impl Dispatch<SrvHandle, ()> for MockServer {
        fn request(
            _: &mut Self,
            _: &Client,
            _: &SrvHandle,
            _: wayland_protocols::ext::foreign_toplevel_list::v1::server::ext_foreign_toplevel_handle_v1::Request,
            _: &(),
            _: &DisplayHandle,
            _: &mut DataInit<'_, Self>,
        ) {
        }
    }

    impl GlobalDispatch<SrvSrcMgr, ()> for MockServer {
        fn bind(
            _: &mut Self,
            _: &DisplayHandle,
            _: &Client,
            resource: New<SrvSrcMgr>,
            _: &(),
            data_init: &mut DataInit<'_, Self>,
        ) {
            data_init.init(resource, ());
        }
    }

    impl Dispatch<SrvSrcMgr, ()> for MockServer {
        fn request(
            _: &mut Self,
            _: &Client,
            _: &SrvSrcMgr,
            request: srv_src_mgr::Request,
            _: &(),
            _: &DisplayHandle,
            data_init: &mut DataInit<'_, Self>,
        ) {
            if let srv_src_mgr::Request::CreateSource { source, .. } = request {
                data_init.init(source, ());
            }
        }
    }

    impl Dispatch<SrvSrc, ()> for MockServer {
        fn request(
            _: &mut Self,
            _: &Client,
            _: &SrvSrc,
            _: wayland_protocols::ext::image_capture_source::v1::server::ext_image_capture_source_v1::Request,
            _: &(),
            _: &DisplayHandle,
            _: &mut DataInit<'_, Self>,
        ) {
        }
    }

    impl GlobalDispatch<SrvCapMgr, ()> for MockServer {
        fn bind(
            _: &mut Self,
            _: &DisplayHandle,
            _: &Client,
            resource: New<SrvCapMgr>,
            _: &(),
            data_init: &mut DataInit<'_, Self>,
        ) {
            data_init.init(resource, ());
        }
    }

    impl Dispatch<SrvCapMgr, ()> for MockServer {
        fn request(
            _: &mut Self,
            _: &Client,
            _: &SrvCapMgr,
            request: srv_cap_mgr::Request,
            _: &(),
            _: &DisplayHandle,
            data_init: &mut DataInit<'_, Self>,
        ) {
            if let srv_cap_mgr::Request::CreateSession { session, .. } = request {
                let s = data_init.init(session, ());
                s.buffer_size(4, 2);
                s.shm_format(srv_shm::Format::Xrgb8888);
                s.done();
            }
        }
    }

    impl Dispatch<SrvSession, ()> for MockServer {
        fn request(
            _: &mut Self,
            _: &Client,
            _: &SrvSession,
            request: wayland_protocols::ext::image_copy_capture::v1::server::ext_image_copy_capture_session_v1::Request,
            _: &(),
            _: &DisplayHandle,
            data_init: &mut DataInit<'_, Self>,
        ) {
            if let wayland_protocols::ext::image_copy_capture::v1::server::ext_image_copy_capture_session_v1::Request::CreateFrame { frame } = request {
                data_init.init(frame, ());
            }
        }
    }

    impl Dispatch<SrvFrame, ()> for MockServer {
        fn request(
            state: &mut Self,
            _: &Client,
            frame: &SrvFrame,
            request: srv_frame::Request,
            _: &(),
            _: &DisplayHandle,
            _: &mut DataInit<'_, Self>,
        ) {
            match request {
                srv_frame::Request::AttachBuffer { buffer } => {
                    state.frame_bufs.insert(frame.id(), buffer.id());
                }
                srv_frame::Request::Capture => {
                    if let Some(buf_id) = state.frame_bufs.get(&frame.id())
                        && let Some(pool_id) = state.buf_pools.get(buf_id)
                        && let Some(file) = state.pool_files.get_mut(pool_id)
                    {
                        // Write XRGB8888 (little-endian BGRX): B=10, G=20, R=30, X=0.
                        let pixels: Vec<u8> = [10_u8, 20, 30, 0].repeat(4 * 2);
                        let _ = file.seek(SeekFrom::Start(0));
                        let _ = file.write_all(&pixels);
                    }
                    frame.ready();
                }
                _ => {}
            }
        }
    }

    #[test]
    fn captures_window_preview_over_ext_image_copy_capture() {
        let dir = tempfile::tempdir().expect("tempdir");
        let socket = dir.path().join("wayland-test");
        let listener = UnixListener::bind(&socket).expect("bind");
        let server_thread = std::thread::spawn(move || {
            let mut display: Display<MockServer> = Display::new().expect("display");
            let mut dh = display.handle();
            dh.create_global::<MockServer, SrvShm, ()>(1, ());
            dh.create_global::<MockServer, SrvList, ()>(1, ());
            dh.create_global::<MockServer, SrvSrcMgr, ()>(1, ());
            dh.create_global::<MockServer, SrvCapMgr, ()>(1, ());
            let mut state = MockServer {
                pool_files: HashMap::new(),
                buf_pools: HashMap::new(),
                frame_bufs: HashMap::new(),
            };
            let (stream, _) = listener.accept().expect("accept");
            dh.insert_client(stream, Arc::new(())).expect("insert");
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            while std::time::Instant::now() < deadline {
                let _ = display.dispatch_clients(&mut state);
                let _ = display.flush_clients();
                let fd = display.backend().poll_fd();
                let mut fds = [rustix::event::PollFd::new(
                    &fd,
                    rustix::event::PollFlags::IN,
                )];
                let wait = rustix::event::Timespec {
                    tv_sec: 0,
                    tv_nsec: 20_000_000,
                };
                if rustix::event::poll(&mut fds, Some(&wait)).is_err() {
                    break;
                }
            }
        });

        let events: Arc<Mutex<Vec<Event>>> = Arc::new(Mutex::new(Vec::new()));
        let seen = events.clone();
        let sink = Sink::new(Arc::new(move |ev| {
            seen.lock().expect("lock").push(ev);
        }));
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("rt");
        rt.block_on(async move {
            let (tx, rx) = mpsc::channel(8);
            let task = tokio::spawn(run(socket, rx, sink));
            tokio::time::sleep(Duration::from_millis(80)).await;
            tx.send(Command::CaptureWindows(vec![42]))
                .await
                .expect("send");
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            let preview = loop {
                if let Some(preview) = events.lock().expect("lock").iter().find_map(|e| match e {
                    Event::WindowPreview(p) => Some(p.clone()),
                    _ => None,
                }) {
                    break preview;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "timed out waiting for WindowPreview"
                );
                tokio::time::sleep(Duration::from_millis(10)).await;
            };
            assert_eq!(preview.window, 42);
            assert_eq!((preview.width, preview.height), (4, 2));
            // BGRX [10, 20, 30, 0] -> RGBA [30, 20, 10, 255].
            assert_eq!(&preview.rgba[0..4], &[30, 20, 10, 255]);
            drop(tx);
            let _ = task.await;
        });
        let _ = server_thread.join();
    }

    #[test]
    fn downscale_averages_pixels_and_respects_max_side() {
        let src: Vec<u8> = [100_u8, 150, 200, 255].repeat(8);
        let (w, h, out) = downscale_rgba(&src, 4, 2, 2);
        assert_eq!((w, h), (2, 1));
        assert_eq!(out, [100_u8, 150, 200, 255].repeat(2));
    }
}
