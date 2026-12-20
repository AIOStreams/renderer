use crate::sdl;
use browser::Window;
use std::ffi::CString;
use std::ptr::null_mut;

pub struct Screen {
    window: sdl::Window,
    context: sdl::Context,
}

// SDL's contexts on Wayland may be used from any thread, one at a time.
unsafe impl Send for Screen {}

impl Screen {
    pub fn new(window: sdl::Window) -> Self {
        Self {
            window,
            context: null_mut(),
        }
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        if !self.context.is_null() {
            unsafe { sdl::SDL_GL_DeleteContext(self.context) };
        }
    }
}

impl browser::Screen for Screen {
    fn attach(&mut self, _: Window) -> Result<(), String> {
        unsafe {
            if self.context.is_null() {
                self.context = sdl::SDL_GL_CreateContext(self.window);
                if self.context.is_null() {
                    sdl::SDL_GL_SetAttribute(sdl::GL_CONTEXT_MAJOR_VERSION, 2);
                    self.context = sdl::SDL_GL_CreateContext(self.window);
                }
                if self.context.is_null() {
                    return Err(sdl::error());
                }
            } else if sdl::SDL_GL_MakeCurrent(self.window, self.context) != 0 {
                return Err(sdl::error());
            }
            sdl::SDL_GL_SetSwapInterval(1);
        }
        Ok(())
    }

    fn detach(&mut self) {
        unsafe { sdl::SDL_GL_MakeCurrent(self.window, null_mut()) };
    }

    fn swap(&mut self) {
        unsafe { sdl::SDL_GL_SwapWindow(self.window) };
    }

    fn gl(&self) -> glow::Context {
        unsafe {
            glow::Context::from_loader_function(|name| {
                let name = CString::new(name).unwrap();
                sdl::SDL_GL_GetProcAddress(name.as_ptr()).cast_const()
            })
        }
    }
}
