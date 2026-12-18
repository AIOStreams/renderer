#![cfg(target_os = "linux")]
//! A .NET app hosts the library and runs Ecore's main loop, as the TVs refuse packages of native code alone.
extern crate emutls;

mod app;
mod dlog;
mod ecore;
mod keys;

pub use dlog::start_logging;

use browser::{Handle, Pointer, Window};
use ecore::Ptr;
use egl::Egl;
use std::collections::HashMap;
use std::ffi::{CStr, c_int};
use std::ptr::{null, null_mut};

const REFRESH_RATE: f32 = 60.0;

pub struct Tv {
    display: Ptr,
    window: Ptr,
    egl_window: Ptr,
    size: (u32, u32),
    keys: Option<Box<Keys>>,
    handlers: Vec<Ptr>,
}

struct Keys {
    page: Handle,
    window: usize,
    held: HashMap<String, u32>,
}

impl Tv {
    /// On the thread that runs Ecore's main loop.
    pub fn open(is_see_through: bool) -> Result<Self, String> {
        unsafe {
            if ecore::ecore_wl2_init() <= 0 {
                return Err("no Wayland".into());
            }
            let display = ecore::ecore_wl2_display_connect(null());
            if display.is_null() {
                return Err("no Wayland display".into());
            }
            let (mut w, mut h) = (0, 0);
            ecore::ecore_wl2_display_screen_size_get(display, &mut w, &mut h);
            let window = ecore::ecore_wl2_window_new(display, null_mut(), 0, 0, w, h);
            // The video plays beneath it, through the page's hole.
            ecore::ecore_wl2_window_alpha_set(window, is_see_through as u8);
            ecore::ecore_wl2_window_show(window);
            let surface = ecore::ecore_wl2_window_surface_get(window);
            let egl_window = ecore::wl_egl_window_create(surface, w, h);
            if egl_window.is_null() {
                return Err("no window for EGL".into());
            }
            for key in keys::GRABBED {
                let mode = ecore::KEYGRAB_TOPMOST;
                ecore::ecore_wl2_window_keygrab_set(window, key.as_ptr(), 0, 0, 0, mode);
            }
            Ok(Self {
                display,
                window,
                egl_window,
                size: (w as u32, h as u32),
                keys: None,
                handlers: Vec::new(),
            })
        }
    }

    pub fn screen(&self) -> Box<dyn browser::Screen> {
        let display = unsafe { ecore::ecore_wl2_display_get(self.display) };
        Box::new(Egl::new(display, None))
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn pointer(&self) -> Pointer {
        Pointer::None
    }

    pub fn show(&mut self, page: Handle) {
        page.attach(Window {
            native: self.egl_window,
            refresh_rate: REFRESH_RATE,
        });
        let mut keys = Box::new(Keys {
            page,
            window: unsafe { ecore::ecore_wl2_window_id_get(self.window) } as usize,
            held: HashMap::new(),
        });
        let data: Ptr = (&mut *keys as *mut Keys).cast();
        unsafe {
            for kind in [ecore::ECORE_EVENT_KEY_DOWN, ecore::ECORE_EVENT_KEY_UP] {
                let handler = ecore::ecore_event_handler_add(kind, on_key, data);
                self.handlers.push(handler);
            }
        }
        self.keys = Some(keys);
    }

    pub fn set_see_through(&mut self, is_see_through: bool) {
        unsafe { ecore::ecore_wl2_window_alpha_set(self.window, is_see_through as u8) };
    }

    /// The TV doesn't give the keys back when another window of the app closes, and that window took their releases.
    pub fn focus(&mut self) {
        if let Some(keys) = &mut self.keys {
            keys.held.clear();
        }
        // Not in every TV's Ecore.
        let activate = unsafe { ecore::dlsym(null_mut(), c"ecore_wl2_window_activate".as_ptr()) };
        if activate.is_null() {
            log::warn!("no ecore_wl2_window_activate");
            return;
        }
        let activate: unsafe extern "C" fn(Ptr) = unsafe { std::mem::transmute(activate) };
        unsafe { activate(self.window) };
    }
}

impl Drop for Tv {
    fn drop(&mut self) {
        unsafe {
            for handler in self.handlers.drain(..) {
                ecore::ecore_event_handler_del(handler);
            }
            if let Some(keys) = self.keys.take() {
                keys.page.detach();
            }
            ecore::wl_egl_window_destroy(self.egl_window);
            ecore::ecore_wl2_window_free(self.window);
            ecore::ecore_wl2_display_disconnect(self.display);
            ecore::ecore_wl2_shutdown();
        }
    }
}

fn text(pointer: *const std::ffi::c_char) -> Option<String> {
    (!pointer.is_null()).then(|| {
        unsafe { CStr::from_ptr(pointer) }
            .to_string_lossy()
            .into_owned()
    })
}

unsafe extern "C" fn on_key(data: Ptr, kind: c_int, event: Ptr) -> u8 {
    let keys = unsafe { &mut *data.cast::<Keys>() };
    let event = unsafe { &*event.cast::<ecore::EventKey>() };
    if event.window != keys.window {
        return ecore::CALLBACK_PASS_ON;
    }
    let Some(name) = text(event.keyname) else {
        return ecore::CALLBACK_PASS_ON;
    };
    let is_down = kind == unsafe { ecore::ECORE_EVENT_KEY_DOWN };
    // Ecore doesn't say whether a press repeats.
    let repeats = match is_down {
        true => {
            let count = keys.held.entry(name.clone()).or_insert(u32::MAX);
            *count = count.wrapping_add(1);
            *count
        }
        false => keys.held.remove(&name).unwrap_or(0),
    };
    let typed = text(event.string);
    if let Some(key) = keys::key_of(&name, typed.as_deref(), is_down, repeats) {
        keys.page.key(key);
    }
    ecore::CALLBACK_PASS_ON
}
