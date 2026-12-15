//! The X11 presenter has its own EGL display and unshared OpenGL ES context.
use crate::ring::{Images, Link};
use anyhow::{Context, Result, anyhow, ensure};
use glow::HasContext;
use khronos_egl as egl;
use std::{
    ffi::{c_ulong, c_void},
    os::fd::AsRawFd,
    ptr,
};
use x11_dl::xlib;

const XB24: i32 = i32::from_le_bytes(*b"XB24");
const PLATFORM_X11: u32 = 0x31d5;
const LINUX_DMA_BUF: u32 = 0x3270;
const DRM_FOURCC: usize = 0x3271;
const PLANE_FD: usize = 0x3272;
const PLANE_OFFSET: usize = 0x3273;
const PLANE_PITCH: usize = 0x3274;
const MODIFIER_LO: usize = 0x3443;
const MODIFIER_HI: usize = 0x3444;
const TEXTURE_EXTERNAL: u32 = 0x8d65;

type QueryModifiers = unsafe extern "system" fn(
    egl::EGLDisplay,
    i32,
    i32,
    *mut u64,
    *mut egl::Boolean,
    *mut i32,
) -> egl::Boolean;
type ImageTarget = unsafe extern "system" fn(u32, egl::EGLImage);

struct XDisplay(xlib::Xlib, *mut xlib::Display);
impl Drop for XDisplay {
    fn drop(&mut self) {
        // SAFETY: this display belongs to us and EGL has already terminated.
        unsafe {
            (self.0.XCloseDisplay)(self.1);
        }
    }
}

pub(super) struct Egl {
    _x: XDisplay,
    api: egl::DynamicInstance,
    display: egl::Display,
    config: Option<egl::Config>,
    surface: Option<egl::Surface>,
    context: Option<egl::Context>,
    pub modifiers: Vec<u64>,
    external: Vec<u64>,
    explicit: bool,
}

impl Egl {
    pub fn new() -> Result<Self> {
        let lib = xlib::Xlib::open()?;
        // SAFETY: null selects the same DISPLAY that GPUI opened.
        let raw = unsafe { (lib.XOpenDisplay)(ptr::null()) };
        ensure!(!raw.is_null(), "cannot open the X display for EGL");
        let x = XDisplay(lib, raw);
        // SAFETY: load the system EGL ABI and pass a live Xlib Display.
        let api = unsafe { egl::DynamicInstance::<egl::EGL1_5>::load_required()? };
        let display =
            unsafe { api.get_platform_display(PLATFORM_X11, raw.cast(), &[egl::ATTRIB_NONE])? };
        api.initialize(display)?;
        let mut this = Self {
            api,
            display,
            _x: x,
            config: None,
            surface: None,
            context: None,
            modifiers: Vec::new(),
            external: Vec::new(),
            explicit: false,
        };
        let extensions = this
            .api
            .query_string(Some(display), egl::EXTENSIONS)?
            .to_str()?;
        let has = |name| extensions.split_ascii_whitespace().any(|ext| ext == name);
        ensure!(
            has("EGL_EXT_image_dma_buf_import"),
            "X11 EGL cannot import dma-bufs"
        );
        if has("EGL_EXT_image_dma_buf_import_modifiers") {
            this.explicit = true;
            this.query_modifiers()?;
            ensure!(
                !this.modifiers.is_empty(),
                "X11 EGL cannot sample XB24 dma-bufs"
            );
        } else {
            this.modifiers.push(0);
        }
        this.config = Some(
            this.api
                .choose_first_config(
                    display,
                    &[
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
                        egl::NONE,
                    ],
                )?
                .context("no X11 EGL window config for GLES 3")?,
        );
        Ok(this)
    }

    fn query_modifiers(&mut self) -> Result<()> {
        let proc = self
            .api
            .get_proc_address("eglQueryDmaBufModifiersEXT")
            .context("missing EGL modifier query")?;
        // SAFETY: the extension is advertised. Both output arrays have capacity for count entries.
        unsafe {
            let query: QueryModifiers = std::mem::transmute(proc);
            let mut count = 0;
            let d = self.display.as_ptr();
            ensure!(
                query(d, XB24, 0, ptr::null_mut(), ptr::null_mut(), &mut count) == egl::TRUE
                    && count > 0,
                "no EGL modifiers for XB24"
            );
            let mut values = vec![0; count as usize];
            let mut external = vec![0; values.len()];
            ensure!(
                query(
                    d,
                    XB24,
                    count,
                    values.as_mut_ptr(),
                    external.as_mut_ptr(),
                    &mut count
                ) == egl::TRUE,
                "reading EGL modifiers failed"
            );
            for (value, only) in values.into_iter().zip(external).take(count as usize) {
                if value == 0x00ff_ffff_ffff_ffff {
                    continue;
                }
                if only != 0 {
                    self.external.push(value);
                }
                self.modifiers.push(value);
            }
        }
        Ok(())
    }

    pub fn visual(&self) -> Result<u32> {
        Ok(self
            .api
            .get_config_attrib(self.display, self.config.unwrap(), egl::NATIVE_VISUAL_ID)?
            as u32)
    }

    pub fn attach(&mut self, child: u32) -> Result<Renderer> {
        let mut window = c_ulong::from(child);
        let config = self.config.unwrap();
        // SAFETY: the X11 platform takes a pointer to an Xlib Window with this visual.
        self.surface = Some(unsafe {
            self.api.create_platform_window_surface(
                self.display,
                config,
                ptr::from_mut(&mut window).cast(),
                &[egl::ATTRIB_NONE],
            )?
        });
        let previous = self.api.query_api();
        self.api.bind_api(egl::OPENGL_ES_API)?;
        let context = self.api.create_context(
            self.display,
            config,
            None,
            &[egl::CONTEXT_CLIENT_VERSION, 3, egl::NONE],
        );
        self.api.bind_api(previous)?;
        self.context = Some(context?);
        let _current = self.current()?;
        // GPUI drives cadence. Don't wait for another vblank in eglSwapBuffers.
        self.api.swap_interval(self.display, 0)?;
        // SAFETY: a GLES 3 context is current and the library lives with the presenter.
        let gl = unsafe {
            glow::Context::from_loader_function(|name| {
                self.api
                    .get_proc_address(name)
                    .map_or(ptr::null(), |p| p as *const c_void)
            })
        };
        ensure!(
            gl.supported_extensions().contains("GL_OES_EGL_image"),
            "missing GLES EGL image support"
        );
        Ok(Renderer {
            gl,
            slots: Vec::new(),
            target: glow::TEXTURE_2D,
        })
    }

    pub fn current(&self) -> Result<Current<'_>> {
        let api = &self.api;
        let previous = Current {
            api,
            client: api.query_api(),
            display: api.get_current_display().unwrap_or(self.display),
            context: api.get_current_context(),
            draw: api.get_current_surface(egl::DRAW),
            read: api.get_current_surface(egl::READ),
        };
        api.bind_api(egl::OPENGL_ES_API)?;
        api.make_current(self.display, self.surface, self.surface, self.context)?;
        Ok(previous)
    }
}

impl Drop for Egl {
    fn drop(&mut self) {
        // Reclaim all GL objects together, including any half-imported ring.
        if let Some(context) = self.context {
            let _ = self.api.destroy_context(self.display, context);
        }
        if let Some(surface) = self.surface {
            let _ = self.api.destroy_surface(self.display, surface);
        }
        let _ = self.api.terminate(self.display);
    }
}

// Restore any host binding even on a failed import or swap.
pub(super) struct Current<'a> {
    api: &'a egl::DynamicInstance,
    client: u32,
    display: egl::Display,
    context: Option<egl::Context>,
    draw: Option<egl::Surface>,
    read: Option<egl::Surface>,
}
impl Drop for Current<'_> {
    fn drop(&mut self) {
        let _ = self.api.bind_api(self.client);
        let _ = self
            .api
            .make_current(self.display, self.draw, self.read, self.context);
    }
}

struct Slot {
    texture: glow::NativeTexture,
    fence: Option<glow::NativeFence>,
}

pub(super) struct Renderer {
    gl: glow::Context,
    slots: Vec<Slot>,
    target: u32,
}

impl Renderer {
    pub fn ready(&self) -> bool {
        !self.slots.is_empty()
    }

    pub fn import(&mut self, egl: &Egl, images: Images) -> Result<()> {
        ensure!(
            egl.modifiers.contains(&images.modifier),
            "unsupported XB24 modifier {:#x}",
            images.modifier
        );
        let external = egl.external.contains(&images.modifier);
        let target = if external {
            TEXTURE_EXTERNAL
        } else {
            glow::TEXTURE_2D
        };
        if !self.ready() || self.target != target {
            self.prepare_shader(external)?;
            self.target = target;
        }
        // SAFETY: this context owns all old slots. GL retains backing storage
        // for queued draws. No fence from this ring can release a new image.
        unsafe {
            for slot in self.slots.drain(..) {
                if let Some(fence) = slot.fence {
                    self.gl.delete_sync(fence);
                }
                self.gl.delete_texture(slot.texture);
            }
        }
        let gl = &self.gl;
        let proc = egl
            .api
            .get_proc_address("glEGLImageTargetTexture2DOES")
            .context("missing GLES image import")?;
        // SAFETY: GL_OES_EGL_image defines this signature.
        let bind: ImageTarget = unsafe { std::mem::transmute(proc) };
        for (fd, offset, stride) in images.planes {
            let mut attrs = vec![
                egl::WIDTH as usize,
                images.width as usize,
                egl::HEIGHT as usize,
                images.height as usize,
                DRM_FOURCC,
                XB24 as usize,
                PLANE_FD,
                fd.as_raw_fd() as usize,
                PLANE_OFFSET,
                offset as usize,
                PLANE_PITCH,
                stride as usize,
            ];
            if egl.explicit {
                attrs.extend([
                    MODIFIER_LO,
                    images.modifier as u32 as usize,
                    MODIFIER_HI,
                    (images.modifier >> 32) as usize,
                ]);
            }
            attrs.push(egl::ATTRIB_NONE);
            // SAFETY: EGL_EXT_image_dma_buf_import requires null context and client buffer.
            unsafe {
                let texture = gl.create_texture().map_err(|e| anyhow!(e))?;
                let image = egl
                    .api
                    .create_image(
                        egl.display,
                        egl::Context::from_ptr(egl::NO_CONTEXT),
                        LINUX_DMA_BUF,
                        egl::ClientBuffer::from_ptr(ptr::null_mut()),
                        &attrs,
                    )
                    .context("importing X11 dma-buf")?;
                gl.bind_texture(self.target, Some(texture));
                bind(self.target, image.as_ptr());
                // The sibling texture retains the storage.
                egl.api.destroy_image(egl.display, image)?;
                for param in [glow::TEXTURE_MIN_FILTER, glow::TEXTURE_MAG_FILTER] {
                    gl.tex_parameter_i32(self.target, param, glow::LINEAR as i32);
                }
                for param in [glow::TEXTURE_WRAP_S, glow::TEXTURE_WRAP_T] {
                    gl.tex_parameter_i32(self.target, param, glow::CLAMP_TO_EDGE as i32);
                }
                let error = gl.get_error();
                ensure!(
                    error == glow::NO_ERROR,
                    "binding X11 dma-buf failed ({error:#x})"
                );
                self.slots.push(Slot {
                    texture,
                    fence: None,
                });
            }
        }
        eprintln!(
            "Game view: X11 EGL imported {} dma-bufs, modifier {:#x}, {}x{}",
            self.slots.len(),
            images.modifier,
            images.width,
            images.height
        );
        Ok(())
    }

    fn prepare_shader(&self, external: bool) -> Result<()> {
        let vertex = r#"#version 300 es
out vec2 uv;
void main() {
    vec2 p = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2);
    gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
    uv = vec2(p.x, 1.0 - p.y);
}"#;
        let sampler = if external {
            "#extension GL_OES_EGL_image_external_essl3 : require\nuniform highp samplerExternalOES frame;"
        } else {
            "uniform highp sampler2D frame;"
        };
        let fragment = format!(
            "#version 300 es\n{sampler}\nprecision highp float;
in vec2 uv;
out vec4 color;
void main() {{ color = vec4(texture(frame, uv).rgb, 1.0); }}"
        );
        let gl = &self.gl;
        // SAFETY: the private GLES context is current for the entire import.
        unsafe {
            let program = gl.create_program().map_err(|e| anyhow!(e))?;
            for (kind, source) in [
                (glow::VERTEX_SHADER, vertex),
                (glow::FRAGMENT_SHADER, &fragment),
            ] {
                let shader = gl.create_shader(kind).map_err(|e| anyhow!(e))?;
                gl.shader_source(shader, source);
                gl.compile_shader(shader);
                ensure!(
                    gl.get_shader_compile_status(shader),
                    "X11 preview shader: {}",
                    gl.get_shader_info_log(shader)
                );
                gl.attach_shader(program, shader);
                gl.delete_shader(shader);
            }
            gl.link_program(program);
            ensure!(
                gl.get_program_link_status(program),
                "X11 preview program: {}",
                gl.get_program_info_log(program)
            );
            gl.use_program(Some(program));
            // GL retires the program when it is no longer current.
            gl.delete_program(program);
        }
        Ok(())
    }

    pub fn release_completed(&mut self, current: Option<usize>, link: &Link) -> Result<()> {
        for (i, slot) in self.slots.iter_mut().enumerate() {
            // Keep the last image for Expose and resize, even while the world is paused.
            if current == Some(i) {
                continue;
            }
            let Some(fence) = slot.fence else { continue };
            // SAFETY: each fence belongs to this context and is retired once.
            unsafe {
                match self.gl.client_wait_sync(fence, 0, 0) {
                    glow::TIMEOUT_EXPIRED => continue,
                    glow::ALREADY_SIGNALED | glow::CONDITION_SATISFIED => {}
                    _ => anyhow::bail!("X11 GPU fence wait failed"),
                }
                self.gl.delete_sync(fence);
            }
            slot.fence = None;
            link.release(i);
        }
        Ok(())
    }

    pub fn draw(&mut self, egl: &Egl, index: usize, width: i32, height: i32) -> Result<()> {
        let slot = &mut self.slots[index];
        let gl = &self.gl;
        // SAFETY: the ring owns this imported texture until the last sampling fence signals.
        unsafe {
            gl.viewport(0, 0, width, height);
            gl.bind_texture(self.target, Some(slot.texture));
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            let error = gl.get_error();
            ensure!(
                error == glow::NO_ERROR,
                "drawing X11 frame failed ({error:#x})"
            );
            if let Some(old) = slot.fence.take() {
                gl.delete_sync(old);
            }
            slot.fence = Some(
                gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0)
                    .map_err(|e| anyhow!(e))?,
            );
        }
        egl.api.swap_buffers(egl.display, egl.surface.unwrap())?;
        Ok(())
    }
}
