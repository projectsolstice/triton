//! Dynamic EGL 1.5 / GLES3 setup over `khronos-egl` + `glow`.
//!
//! One `EGLDisplay` and one GLES3 context serve the entire process; each
//! Wayland layer surface binds its own `EglSurface`.

#![allow(unsafe_code, reason = "FFI to libEGL.so.1 and glow loader")]

use std::ffi::c_void;
use std::fmt;
use std::os::fd::AsRawFd as _;

use khronos_egl as egl;

use crate::error::EngineError;
use crate::image::{DRM_FORMAT_MOD_INVALID, DmaBufData};
use crate::platform::wl_egl::EglWindow;

/// `EGL_PLATFORM_WAYLAND_KHR` (0x31D8).
const PLATFORM_WAYLAND: egl::Enum = 0x31D8;

/// `EGL_PLATFORM_SURFACELESS_MESA` (0x31DD).
const PLATFORM_SURFACELESS_MESA: egl::Enum = 0x31DD;

/// `EGL_BUFFER_AGE_KHR` / `EGL_BUFFER_AGE_EXT` (0x313D).
const BUFFER_AGE_KHR: egl::Int = 0x313D;

// `EGL_EXT_image_dma_buf_import` / `EGL_EXT_image_dma_buf_import_modifiers` constants.
const EGL_LINUX_DMA_BUF_EXT: egl::Enum = 0x3270;
const EGL_LINUX_DRM_FOURCC_EXT: egl::Int = 0x3271;
const EGL_DMA_BUF_PLANE0_FD_EXT: egl::Int = 0x3272;
const EGL_DMA_BUF_PLANE0_OFFSET_EXT: egl::Int = 0x3273;
const EGL_DMA_BUF_PLANE0_PITCH_EXT: egl::Int = 0x3274;
const EGL_DMA_BUF_PLANE1_FD_EXT: egl::Int = 0x3275;
const EGL_DMA_BUF_PLANE1_OFFSET_EXT: egl::Int = 0x3276;
const EGL_DMA_BUF_PLANE1_PITCH_EXT: egl::Int = 0x3277;
const EGL_DMA_BUF_PLANE2_FD_EXT: egl::Int = 0x3278;
const EGL_DMA_BUF_PLANE2_OFFSET_EXT: egl::Int = 0x3279;
const EGL_DMA_BUF_PLANE2_PITCH_EXT: egl::Int = 0x327A;
const EGL_DMA_BUF_PLANE3_FD_EXT: egl::Int = 0x3440;
const EGL_DMA_BUF_PLANE3_OFFSET_EXT: egl::Int = 0x3441;
const EGL_DMA_BUF_PLANE3_PITCH_EXT: egl::Int = 0x3442;
const EGL_DMA_BUF_PLANE0_MODIFIER_LO_EXT: egl::Int = 0x3443;
const EGL_DMA_BUF_PLANE0_MODIFIER_HI_EXT: egl::Int = 0x3444;
const EGL_DMA_BUF_PLANE1_MODIFIER_LO_EXT: egl::Int = 0x3445;
const EGL_DMA_BUF_PLANE1_MODIFIER_HI_EXT: egl::Int = 0x3446;
const EGL_DMA_BUF_PLANE2_MODIFIER_LO_EXT: egl::Int = 0x3447;
const EGL_DMA_BUF_PLANE2_MODIFIER_HI_EXT: egl::Int = 0x3448;
const EGL_DMA_BUF_PLANE3_MODIFIER_LO_EXT: egl::Int = 0x3449;
const EGL_DMA_BUF_PLANE3_MODIFIER_HI_EXT: egl::Int = 0x344A;

type SwapWithDamageFn =
    unsafe extern "system" fn(*mut c_void, *mut c_void, *const egl::Int, egl::Int) -> egl::Boolean;

type CreateImageKhrFn = unsafe extern "system" fn(
    *mut c_void,
    *mut c_void,
    egl::Enum,
    *mut c_void,
    *const egl::Int,
) -> *mut c_void;

type DestroyImageKhrFn = unsafe extern "system" fn(*mut c_void, *mut c_void) -> egl::Boolean;

type EglImageTargetTexture2dOesFn = unsafe extern "system" fn(u32, *mut c_void);

/// Zero-copy `EGL_EXT_image_dma_buf_import` → `GL_TEXTURE_2D` binder resolved
/// from the active `EGLDisplay`.
#[derive(Clone, Copy)]
pub(crate) struct DmaBufImporter {
    display: *mut c_void,
    create_image: CreateImageKhrFn,
    destroy_image: DestroyImageKhrFn,
    image_target_tex_2d: EglImageTargetTexture2dOesFn,
    has_modifiers: bool,
}

impl fmt::Debug for DmaBufImporter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DmaBufImporter")
            .field("has_modifiers", &self.has_modifiers)
            .finish_non_exhaustive()
    }
}

impl DmaBufImporter {
    /// Import `data` as an `EGLImageKHR` and bind it to the currently bound
    /// `GL_TEXTURE_2D` target via `glEGLImageTargetTexture2DOES`.
    ///
    /// # Safety
    /// The EGL context belonging to `self.display` must be current on the
    /// calling thread, and a valid `GL_TEXTURE_2D` must be bound.
    pub(crate) unsafe fn bind_to_current_texture_2d(
        &self,
        data: &DmaBufData,
    ) -> Result<(), EngineError> {
        const PLANE_ATTRS: [(egl::Int, egl::Int, egl::Int, egl::Int, egl::Int); 4] = [
            (
                EGL_DMA_BUF_PLANE0_FD_EXT,
                EGL_DMA_BUF_PLANE0_OFFSET_EXT,
                EGL_DMA_BUF_PLANE0_PITCH_EXT,
                EGL_DMA_BUF_PLANE0_MODIFIER_LO_EXT,
                EGL_DMA_BUF_PLANE0_MODIFIER_HI_EXT,
            ),
            (
                EGL_DMA_BUF_PLANE1_FD_EXT,
                EGL_DMA_BUF_PLANE1_OFFSET_EXT,
                EGL_DMA_BUF_PLANE1_PITCH_EXT,
                EGL_DMA_BUF_PLANE1_MODIFIER_LO_EXT,
                EGL_DMA_BUF_PLANE1_MODIFIER_HI_EXT,
            ),
            (
                EGL_DMA_BUF_PLANE2_FD_EXT,
                EGL_DMA_BUF_PLANE2_OFFSET_EXT,
                EGL_DMA_BUF_PLANE2_PITCH_EXT,
                EGL_DMA_BUF_PLANE2_MODIFIER_LO_EXT,
                EGL_DMA_BUF_PLANE2_MODIFIER_HI_EXT,
            ),
            (
                EGL_DMA_BUF_PLANE3_FD_EXT,
                EGL_DMA_BUF_PLANE3_OFFSET_EXT,
                EGL_DMA_BUF_PLANE3_PITCH_EXT,
                EGL_DMA_BUF_PLANE3_MODIFIER_LO_EXT,
                EGL_DMA_BUF_PLANE3_MODIFIER_HI_EXT,
            ),
        ];

        let width = i32::try_from(data.width).map_err(|_| {
            EngineError::Egl(format!("DMA-BUF width overflows i32: {}", data.width))
        })?;
        let height = i32::try_from(data.height).map_err(|_| {
            EngineError::Egl(format!("DMA-BUF height overflows i32: {}", data.height))
        })?;

        let mut attribs: Vec<egl::Int> = Vec::with_capacity(6 + data.planes.len() * 10 + 1);
        attribs.extend_from_slice(&[
            egl::WIDTH,
            width,
            egl::HEIGHT,
            height,
            EGL_LINUX_DRM_FOURCC_EXT,
            data.fourcc.cast_signed(),
        ]);

        let has_explicit_modifier = data.modifier != DRM_FORMAT_MOD_INVALID;
        if has_explicit_modifier && data.modifier != 0 && !self.has_modifiers {
            return Err(EngineError::Egl(format!(
                "DMA-BUF requires non-linear modifier 0x{:016x}, but EGL_EXT_image_dma_buf_import_modifiers is unavailable",
                data.modifier
            )));
        }
        let use_modifier = self.has_modifiers && has_explicit_modifier;
        let mod_lo = (data.modifier as u32).cast_signed();
        let mod_hi = ((data.modifier >> 32) as u32).cast_signed();

        for (plane, &(fd_attr, off_attr, pitch_attr, mod_lo_attr, mod_hi_attr)) in
            data.planes.iter().zip(PLANE_ATTRS.iter())
        {
            attribs.extend_from_slice(&[
                fd_attr,
                plane.fd.as_raw_fd(),
                off_attr,
                plane.offset.cast_signed(),
                pitch_attr,
                plane.stride.cast_signed(),
            ]);
            if use_modifier {
                attribs.extend_from_slice(&[mod_lo_attr, mod_lo, mod_hi_attr, mod_hi]);
            }
        }
        attribs.push(egl::NONE);

        // SAFETY: `self.display` is a live EGLDisplay, `attribs` is `EGL_NONE`-terminated,
        // and all DMA-BUF fds remain open for the duration of `eglCreateImageKHR`.
        let img = unsafe {
            (self.create_image)(
                self.display,
                std::ptr::null_mut(),
                EGL_LINUX_DMA_BUF_EXT,
                std::ptr::null_mut(),
                attribs.as_ptr(),
            )
        };
        if img.is_null() {
            return Err(EngineError::Egl(format!(
                "eglCreateImageKHR(DMA-BUF {}x{}, fourcc=0x{:08x}, mod=0x{:016x}) failed",
                data.width, data.height, data.fourcc, data.modifier
            )));
        }

        // SAFETY: Caller guarantees a current GLES3 context with a bound `GL_TEXTURE_2D`.
        // Per `GL_OES_EGL_image`, destroying the `EGLImageKHR` immediately after binding
        // keeps the `GL_TEXTURE_2D` sibling alive with its own backing reference.
        unsafe {
            (self.image_target_tex_2d)(glow::TEXTURE_2D, img);
            let _ = (self.destroy_image)(self.display, img);
        }
        Ok(())
    }
}

fn resolve_dmabuf_importer(
    instance: &egl::DynamicInstance<egl::EGL1_5>,
    display: egl::Display,
    extensions: &str,
) -> Option<DmaBufImporter> {
    let has_import = extensions
        .split_whitespace()
        .any(|ext| ext == "EGL_EXT_image_dma_buf_import");
    if !has_import {
        return None;
    }
    let has_modifiers = extensions
        .split_whitespace()
        .any(|ext| ext == "EGL_EXT_image_dma_buf_import_modifiers");
    let create_raw = instance.get_proc_address("eglCreateImageKHR")?;
    let destroy_raw = instance.get_proc_address("eglDestroyImageKHR")?;
    let target_raw = instance.get_proc_address("glEGLImageTargetTexture2DOES")?;
    // SAFETY: Each function pointer matches its Khronos EGL/GLES extension signature.
    let (create_image, destroy_image, image_target_tex_2d) = unsafe {
        (
            std::mem::transmute::<extern "system" fn(), CreateImageKhrFn>(create_raw),
            std::mem::transmute::<extern "system" fn(), DestroyImageKhrFn>(destroy_raw),
            std::mem::transmute::<extern "system" fn(), EglImageTargetTexture2dOesFn>(target_raw),
        )
    };
    Some(DmaBufImporter {
        display: display.as_ptr(),
        create_image,
        destroy_image,
        image_target_tex_2d,
        has_modifiers,
    })
}

/// Process-wide EGL display and GLES3 context.
pub struct Egl {
    instance: egl::DynamicInstance<egl::EGL1_5>,
    dup_fence: Option<DupFence>,
    display: egl::Display,
    context: egl::Context,
    config: egl::Config,
    dummy_pbuffer: Option<egl::Surface>,
    swap_with_damage: Option<SwapWithDamageFn>,
    has_buffer_age: bool,
    dmabuf_importer: Option<DmaBufImporter>,
}

impl fmt::Debug for Egl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Egl")
            .field("display", &self.display)
            .field("swap_with_damage", &self.swap_with_damage.is_some())
            .field("has_buffer_age", &self.has_buffer_age)
            .finish_non_exhaustive()
    }
}

/// One `EGLSurface` backed by a `wl_egl_window`.
#[derive(Clone, Copy)]
pub struct EglSurface {
    pub(crate) raw: egl::Surface,
}

impl fmt::Debug for EglSurface {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EglSurface")
            .field("raw", &self.raw)
            .finish()
    }
}

impl Egl {
    /// Open an EGL 1.5 display from a live Wayland [`wayland_client::Connection`].
    pub fn from_connection(conn: &wayland_client::Connection) -> Result<Self, EngineError> {
        let display_ptr: *mut c_void = conn.backend().display_ptr().cast();
        // SAFETY: `display_ptr` comes directly from `conn.backend().display_ptr()` on the `system` backend.
        unsafe { Self::new(display_ptr) }
    }

    /// Open an EGL 1.5 display on `wl_display` and create an RGBA8 GLES3 context.
    ///
    /// # Safety
    /// `wl_display` must be a live `*mut wl_display` pointer from `wayland-client`'s `system` backend.
    pub unsafe fn new(wl_display: *mut c_void) -> Result<Self, EngineError> {
        // SAFETY: Loads system `libEGL.so.1` via khronos-egl dynamic loader.
        let instance = unsafe {
            egl::DynamicInstance::<egl::EGL1_5>::load_required()
                .map_err(|e| EngineError::Egl(format!("failed to load libEGL: {e}")))?
        };
        // SAFETY: Caller guarantees `wl_display` is a live `*mut wl_display`.
        let display = unsafe {
            instance
                .get_platform_display(PLATFORM_WAYLAND, wl_display, &[egl::ATTRIB_NONE])
                .map_err(|e| EngineError::Egl(format!("eglGetPlatformDisplay: {e}")))?
        };
        let (maj, min) = instance
            .initialize(display)
            .map_err(|e| EngineError::Egl(format!("eglInitialize: {e}")))?;
        let version = instance
            .query_string(Some(display), egl::VERSION)
            .map_or_else(|_| "?".into(), |s| s.to_string_lossy().into_owned());
        tracing::info!(maj, min, %version, "initialized EGL display");

        instance
            .bind_api(egl::OPENGL_ES_API)
            .map_err(|e| EngineError::Egl(format!("eglBindAPI(GLES): {e}")))?;
        let config = choose_config(&instance, display, true)?;
        let ctx_attribs = [egl::CONTEXT_CLIENT_VERSION, 3, egl::NONE];
        let context = instance
            .create_context(display, config, None, &ctx_attribs)
            .map_err(|e| EngineError::Egl(format!("eglCreateContext(ES3): {e}")))?;

        let extensions = instance
            .query_string(Some(display), egl::EXTENSIONS)
            .map_or_else(|_| String::new(), |s| s.to_string_lossy().into_owned());
        let has_buffer_age = extensions
            .split_whitespace()
            .any(|ext| ext == "EGL_EXT_buffer_age" || ext == "EGL_KHR_partial_update");

        let swap_with_damage_symbol = if extensions
            .split_whitespace()
            .any(|ext| ext == "EGL_KHR_swap_buffers_with_damage")
        {
            Some("eglSwapBuffersWithDamageKHR")
        } else if extensions
            .split_whitespace()
            .any(|ext| ext == "EGL_EXT_swap_buffers_with_damage")
        {
            Some("eglSwapBuffersWithDamageEXT")
        } else {
            None
        };
        let swap_with_damage = swap_with_damage_symbol
            .and_then(|sym| instance.get_proc_address(sym))
            .map(|f| {
                // SAFETY: `eglSwapBuffersWithDamage{KHR,EXT}` share the `SwapWithDamageFn` C signature.
                unsafe { std::mem::transmute::<extern "system" fn(), SwapWithDamageFn>(f) }
            });
        let dmabuf_importer = resolve_dmabuf_importer(&instance, display, &extensions);
        tracing::debug!(
            swap_with_damage = swap_with_damage.is_some(),
            has_buffer_age,
            dmabuf_import = dmabuf_importer.is_some(),
            "queried EGL extensions"
        );

        Ok(Self {
            dup_fence: resolve_fence(&instance, &extensions),
            instance,
            display,
            context,
            config,
            dummy_pbuffer: None,
            swap_with_damage,
            has_buffer_age,
            dmabuf_importer,
        })
    }

    /// Open a displayless EGL 1.5 context for offscreen FBO rendering (no Wayland
    /// or X11 display server required).
    ///
    /// Tries `EGL_PLATFORM_SURFACELESS_MESA` first and falls back to
    /// `EGL_DEFAULT_DISPLAY` (creating a 1×1 pbuffer if the driver lacks
    /// `EGL_KHR_surfaceless_context`).
    pub fn headless() -> Result<Self, EngineError> {
        // SAFETY: Loads system `libEGL.so.1` via khronos-egl dynamic loader.
        let instance = unsafe {
            egl::DynamicInstance::<egl::EGL1_5>::load_required()
                .map_err(|e| EngineError::Egl(format!("failed to load libEGL: {e}")))?
        };

        let display = {
            // SAFETY: `EGL_DEFAULT_DISPLAY` is the standard sentinel pointer for surfaceless Mesa.
            let surfaceless = unsafe {
                instance.get_platform_display(
                    PLATFORM_SURFACELESS_MESA,
                    egl::DEFAULT_DISPLAY,
                    &[egl::ATTRIB_NONE],
                )
            };
            match surfaceless {
                Ok(d) if instance.initialize(d).is_ok() => d,
                _ => {
                    // SAFETY: `EGL_DEFAULT_DISPLAY` is a valid sentinel for `eglGetDisplay`.
                    let fallback = unsafe {
                        instance.get_display(egl::DEFAULT_DISPLAY).ok_or_else(|| {
                            EngineError::Egl("no headless EGL display available".into())
                        })?
                    };
                    instance
                        .initialize(fallback)
                        .map_err(|e| EngineError::Egl(format!("eglInitialize(headless): {e}")))?;
                    fallback
                }
            }
        };

        instance
            .bind_api(egl::OPENGL_ES_API)
            .map_err(|e| EngineError::Egl(format!("eglBindAPI(GLES): {e}")))?;
        let config = choose_config(&instance, display, false)?;
        let ctx_attribs = [egl::CONTEXT_CLIENT_VERSION, 3, egl::NONE];
        let context = instance
            .create_context(display, config, None, &ctx_attribs)
            .map_err(|e| EngineError::Egl(format!("eglCreateContext(headless ES3): {e}")))?;

        let dummy_pbuffer = if instance
            .make_current(display, None, None, Some(context))
            .is_ok()
        {
            None
        } else {
            let pb_attribs = [egl::WIDTH, 1, egl::HEIGHT, 1, egl::NONE];
            let pb = instance
                .create_pbuffer_surface(display, config, &pb_attribs)
                .map_err(|e| {
                    let _ = instance.destroy_context(display, context);
                    let _ = instance.terminate(display);
                    EngineError::Egl(format!("eglCreatePbufferSurface(1x1): {e}"))
                })?;
            instance
                .make_current(display, Some(pb), Some(pb), Some(context))
                .map_err(|e| {
                    let _ = instance.destroy_surface(display, pb);
                    let _ = instance.destroy_context(display, context);
                    let _ = instance.terminate(display);
                    EngineError::Egl(format!("eglMakeCurrent(pbuffer): {e}"))
                })?;
            Some(pb)
        };

        let extensions = instance
            .query_string(Some(display), egl::EXTENSIONS)
            .map_or_else(|_| String::new(), |s| s.to_string_lossy().into_owned());
        let dmabuf_importer = resolve_dmabuf_importer(&instance, display, &extensions);

        Ok(Self {
            dup_fence: resolve_fence(&instance, &extensions),
            instance,
            display,
            context,
            config,
            dummy_pbuffer,
            swap_with_damage: None,
            has_buffer_age: false,
            dmabuf_importer,
        })
    }

    /// Return the resolved `EGL_EXT_image_dma_buf_import` binder if supported by
    /// this EGL display and GLES3 driver.
    pub(crate) fn dmabuf_importer(&self) -> Option<DmaBufImporter> {
        self.dmabuf_importer
    }

    /// Create a `glow::Context` resolving GLES3 entry points via
    /// `eglGetProcAddress`. Calling GL through it needs this context current
    /// (see [`crate::gpu::Gpu`]).
    pub fn glow(&self) -> glow::Context {
        // SAFETY: the loader must give, for each name, null or a pointer to
        // that GL function. EGL 1.5's `eglGetProcAddress` does so for core and
        // extension functions alike, with or without a current context.
        unsafe {
            glow::Context::from_loader_function(|name| {
                self.instance
                    .get_proc_address(name)
                    .map_or(std::ptr::null(), |f| f as usize as *const c_void)
            })
        }
    }

    /// Wrap a `wl_egl_window` in an `EGLSurface`.
    pub fn create_surface(&self, window: &EglWindow) -> Result<EglSurface, EngineError> {
        // SAFETY: `window.native_window()` is a valid `wl_egl_window` for `self.display`.
        let raw = unsafe {
            self.instance
                .create_platform_window_surface(
                    self.display,
                    self.config,
                    window.native_window(),
                    &[egl::ATTRIB_NONE],
                )
                .map_err(|e| EngineError::Egl(format!("eglCreatePlatformWindowSurface: {e}")))?
        };
        Ok(EglSurface { raw })
    }

    /// Destroy an `EGLSurface` before its `wl_egl_window` is dropped.
    pub fn destroy_surface(&self, surface: EglSurface) {
        let _ = self.instance.destroy_surface(self.display, surface.raw);
    }

    /// Bind `surface` (or surfaceless / fallback pbuffer) as current on the calling thread.
    pub fn make_current(&self, surface: Option<EglSurface>) -> Result<(), EngineError> {
        let s = surface.map(|s| s.raw).or(self.dummy_pbuffer);
        self.instance
            .make_current(self.display, s, s, Some(self.context))
            .map_err(|e| egl_error("eglMakeCurrent", e))
    }

    /// Disable swap-interval blocking (`eglSwapInterval(0)`) so Wayland
    /// `wl_surface.frame` callbacks pace presentation without stalling inside Mesa.
    pub fn set_swap_interval(&self, interval: i32) {
        let _ = self.instance.swap_interval(self.display, interval);
    }

    /// Query `EGL_BUFFER_AGE_KHR` for `surface` when the buffer-age extension is supported.
    ///
    /// Returns `None` if the extension is unavailable, the query fails, or EGL reports a negative age.
    pub fn buffer_age(&self, surface: EglSurface) -> Option<u32> {
        if !self.has_buffer_age {
            return None;
        }
        let age = self
            .instance
            .query_surface(self.display, surface.raw, BUFFER_AGE_KHR)
            .ok()?;
        u32::try_from(age).ok()
    }

    /// Present `surface`, reporting buffer-pixel damage rects when supported.
    pub fn swap(&self, surface: EglSurface, damage: &[[i32; 4]]) -> Result<(), EngineError> {
        if let Some(swap_fn) = self.swap_with_damage
            && !damage.is_empty()
        {
            let mut flat = Vec::with_capacity(damage.len() * 4);
            for rect in damage {
                flat.extend_from_slice(rect);
            }
            // SAFETY: `self.display` and `surface.raw` are live EGL handles and
            // `flat` holds `damage.len() * 4` contiguous ints.
            let ok = unsafe {
                swap_fn(
                    self.display.as_ptr(),
                    surface.raw.as_ptr(),
                    flat.as_ptr(),
                    i32::try_from(damage.len()).unwrap_or(0),
                )
            };
            if ok == egl::FALSE {
                let err = self
                    .instance
                    .get_error()
                    .unwrap_or(egl::Error::BadParameter);
                return Err(egl_error("eglSwapBuffersWithDamageKHR", err));
            }
            return Ok(());
        }
        self.instance
            .swap_buffers(self.display, surface.raw)
            .map_err(|e| egl_error("eglSwapBuffers", e))
    }
}

/// An EGL failure as an engine error: a lost context is [`EngineError::GpuLost`].
fn egl_error(call: &str, err: egl::Error) -> EngineError {
    match err {
        egl::Error::ContextLost => EngineError::GpuLost,
        err => EngineError::Egl(format!("{call}: {err}")),
    }
}

fn choose_config(
    instance: &egl::DynamicInstance<egl::EGL1_5>,
    display: egl::Display,
    require_window: bool,
) -> Result<egl::Config, EngineError> {
    let attribs_window = [
        egl::SURFACE_TYPE,
        egl::WINDOW_BIT,
        egl::RENDERABLE_TYPE,
        egl::OPENGL_ES3_BIT,
        egl::RED_SIZE,
        8,
        egl::GREEN_SIZE,
        8,
        egl::BLUE_SIZE,
        8,
        egl::ALPHA_SIZE,
        8,
        egl::NONE,
    ];
    let attribs_pbuffer = [
        egl::SURFACE_TYPE,
        egl::PBUFFER_BIT,
        egl::RENDERABLE_TYPE,
        egl::OPENGL_ES3_BIT,
        egl::RED_SIZE,
        8,
        egl::GREEN_SIZE,
        8,
        egl::BLUE_SIZE,
        8,
        egl::ALPHA_SIZE,
        8,
        egl::NONE,
    ];
    let attribs_any = [
        egl::SURFACE_TYPE,
        egl::DONT_CARE,
        egl::RENDERABLE_TYPE,
        egl::OPENGL_ES3_BIT,
        egl::RED_SIZE,
        8,
        egl::GREEN_SIZE,
        8,
        egl::BLUE_SIZE,
        8,
        egl::ALPHA_SIZE,
        8,
        egl::NONE,
    ];
    let mut configs = Vec::with_capacity(64);
    if require_window {
        instance
            .choose_config(display, &attribs_window, &mut configs)
            .map_err(|e| EngineError::Egl(format!("eglChooseConfig: {e}")))?;
    } else {
        let _ = instance.choose_config(display, &attribs_pbuffer, &mut configs);
        if configs.is_empty() {
            instance
                .choose_config(display, &attribs_any, &mut configs)
                .map_err(|e| EngineError::Egl(format!("eglChooseConfig(headless): {e}")))?;
        }
    }
    // Prefer an 8-8-8-8 RGBA config (avoid 10-10-10-2 or non-alpha configs).
    let chosen = configs
        .iter()
        .copied()
        .find(|&c| {
            instance.get_config_attrib(display, c, egl::RED_SIZE) == Ok(8)
                && instance.get_config_attrib(display, c, egl::ALPHA_SIZE) == Ok(8)
        })
        .or_else(|| configs.first().copied())
        .ok_or_else(|| EngineError::Egl("no matching RGBA8 GLES3 EGLConfig".into()))?;
    Ok(chosen)
}

impl Drop for Egl {
    fn drop(&mut self) {
        let _ = self.instance.make_current(self.display, None, None, None);
        if let Some(pb) = self.dummy_pbuffer.take() {
            let _ = self.instance.destroy_surface(self.display, pb);
        }
        let _ = self.instance.destroy_context(self.display, self.context);
        let _ = self.instance.terminate(self.display);
    }
}

type DupFence = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;
fn resolve_fence(instance: &egl::DynamicInstance<egl::EGL1_5>, ext: &str) -> Option<DupFence> {
    if !ext
        .split_whitespace()
        .any(|s| s == "EGL_ANDROID_native_fence_sync")
    {
        return None;
    }
    let f = instance.get_proc_address("eglDupNativeFenceFDANDROID")?;
    // SAFETY: the advertised extension defines this entry point and ABI.
    Some(unsafe { std::mem::transmute::<extern "system" fn(), DupFence>(f) })
}

impl Egl {
    pub(crate) fn read_fence(&self, gl: &glow::Context) -> Option<std::os::fd::OwnedFd> {
        use glow::HasContext;
        use std::os::fd::{FromRawFd, OwnedFd};
        let dup = self.dup_fence?;
        const NATIVE_FENCE: u32 = 0x3144;
        // SAFETY: runtime holds this display's context current. Flush submits
        // the fence without waiting. The dup remains valid after EGL teardown.
        unsafe {
            let sync = self
                .instance
                .create_sync(self.display, NATIVE_FENCE, &[egl::ATTRIB_NONE])
                .ok()?;
            gl.flush();
            let fd = dup(self.display.as_ptr(), sync.as_ptr());
            let _ = self.instance.destroy_sync(self.display, sync);
            if fd < 0 {
                return None;
            }
            Some(OwnedFd::from_raw_fd(fd))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lost_context_is_told_apart() {
        assert!(matches!(
            egl_error("eglSwapBuffers", egl::Error::ContextLost),
            EngineError::GpuLost
        ));
        assert!(matches!(
            egl_error("eglSwapBuffers", egl::Error::BadSurface),
            EngineError::Egl(_)
        ));
    }
}
