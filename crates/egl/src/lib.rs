#![cfg(any(target_os = "android", target_os = "linux"))]
use browser::{Screen, Window};
use std::ffi::{CString, c_char, c_void};
use std::ptr::null_mut;

type Ptr = *mut c_void;

#[link(name = "EGL")]
unsafe extern "C" {
    fn eglGetDisplay(id: Ptr) -> Ptr;
    fn eglInitialize(display: Ptr, major: *mut i32, minor: *mut i32) -> u32;
    fn eglChooseConfig(
        display: Ptr,
        attributes: *const i32,
        configs: *mut Ptr,
        size: i32,
        count: *mut i32,
    ) -> u32;
    fn eglCreateContext(display: Ptr, config: Ptr, share: Ptr, attributes: *const i32) -> Ptr;
    fn eglCreateWindowSurface(
        display: Ptr,
        config: Ptr,
        window: Ptr,
        attributes: *const i32,
    ) -> Ptr;
    fn eglMakeCurrent(display: Ptr, draw: Ptr, read: Ptr, context: Ptr) -> u32;
    fn eglSwapBuffers(display: Ptr, surface: Ptr) -> u32;
    fn eglDestroySurface(display: Ptr, surface: Ptr) -> u32;
    fn eglDestroyContext(display: Ptr, context: Ptr) -> u32;
    fn eglGetProcAddress(name: *const c_char) -> Ptr;
    fn eglGetError() -> i32;
}

// EGL 1.4 needn't give core OpenGL functions. A TV's host loads its OpenGL library with the others first.
#[cfg(target_os = "linux")]
#[link(name = "dl")]
unsafe extern "C" {
    fn dlsym(handle: Ptr, name: *const c_char) -> Ptr;
}

const ALPHA_SIZE: i32 = 0x3021;
const BLUE_SIZE: i32 = 0x3022;
const GREEN_SIZE: i32 = 0x3023;
const RED_SIZE: i32 = 0x3024;
const SURFACE_TYPE: i32 = 0x3033;
const WINDOW_BIT: i32 = 0x4;
const RENDERABLE_TYPE: i32 = 0x3040;
const OPENGL_ES2_BIT: i32 = 0x4;
const OPENGL_ES3_BIT: i32 = 0x40;
const CONTEXT_CLIENT_VERSION: i32 = 0x3098;
const NONE: i32 = 0x3038;

pub struct Egl {
    native_display: Ptr,
    release: Option<unsafe fn(Ptr)>,
    display: Ptr,
    config: Ptr,
    context: Ptr,
    surface: Ptr,
    window: Ptr,
}

unsafe impl Send for Egl {}

impl Egl {
    /// `native_display` null for the platform's own. `release` lets go of a window no longer drawn on.
    pub fn new(native_display: *mut c_void, release: Option<unsafe fn(*mut c_void)>) -> Self {
        Self {
            native_display,
            release,
            display: null_mut(),
            config: null_mut(),
            context: null_mut(),
            surface: null_mut(),
            window: null_mut(),
        }
    }

    fn create(&mut self) -> Result<(), String> {
        unsafe {
            let display = eglGetDisplay(self.native_display);
            if eglInitialize(display, null_mut(), null_mut()) == 0 {
                return Err(failed("no display"));
            }
            for (renderable, version) in [(OPENGL_ES3_BIT, 3), (OPENGL_ES2_BIT, 2)] {
                let attributes = [
                    RED_SIZE,
                    8,
                    GREEN_SIZE,
                    8,
                    BLUE_SIZE,
                    8,
                    ALPHA_SIZE,
                    8,
                    RENDERABLE_TYPE,
                    renderable,
                    SURFACE_TYPE,
                    WINDOW_BIT,
                    NONE,
                ];
                let (mut config, mut count) = (null_mut(), 0);
                eglChooseConfig(display, attributes.as_ptr(), &mut config, 1, &mut count);
                if count == 0 {
                    continue;
                }
                let version = [CONTEXT_CLIENT_VERSION, version, NONE];
                let context = eglCreateContext(display, config, null_mut(), version.as_ptr());
                if !context.is_null() {
                    (self.display, self.config, self.context) = (display, config, context);
                    return Ok(());
                }
            }
            Err(failed("no OpenGL ES context"))
        }
    }
}

impl Drop for Egl {
    fn drop(&mut self) {
        self.detach();
        if !self.context.is_null() {
            unsafe { eglDestroyContext(self.display, self.context) };
        }
    }
}

fn failed(what: &str) -> String {
    format!("{what}: {:#x}", unsafe { eglGetError() })
}

impl Screen for Egl {
    fn attach(&mut self, Window { native, .. }: Window) -> Result<(), String> {
        self.detach();
        self.window = native;
        if self.context.is_null() {
            self.create()?;
        }
        unsafe {
            self.surface =
                eglCreateWindowSurface(self.display, self.config, native, [NONE].as_ptr());
            if self.surface.is_null()
                || eglMakeCurrent(self.display, self.surface, self.surface, self.context) == 0
            {
                return Err(failed("no surface"));
            }
        }
        Ok(())
    }

    fn detach(&mut self) {
        unsafe {
            if !self.surface.is_null() {
                eglMakeCurrent(self.display, null_mut(), null_mut(), null_mut());
                eglDestroySurface(self.display, self.surface);
                self.surface = null_mut();
            }
            if !self.window.is_null() {
                if let Some(release) = self.release {
                    release(self.window);
                }
                self.window = null_mut();
            }
        }
    }

    fn swap(&mut self) {
        unsafe { eglSwapBuffers(self.display, self.surface) };
    }

    fn gl(&self) -> glow::Context {
        unsafe {
            glow::Context::from_loader_function(|name| {
                let name = CString::new(name).unwrap();
                let found = eglGetProcAddress(name.as_ptr());
                #[cfg(target_os = "linux")]
                let found = if found.is_null() {
                    dlsym(null_mut(), name.as_ptr())
                } else {
                    found
                };
                found.cast_const()
            })
        }
    }
}
