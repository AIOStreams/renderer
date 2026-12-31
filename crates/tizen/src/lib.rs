#![cfg(target_os = "linux")]
//! A .NET app hosts the library and runs Ecore's main loop, as the TVs refuse packages of native code alone.
extern crate emutls;

mod app;
mod dlog;
mod ecore;
mod keys;
mod wayland;

use browser::{Handle, Pointer, Window};
use ecore::Ptr;
use egl::Egl;
use std::collections::HashMap;
use std::ffi::{CStr, c_int};
use wayland::Wayland;

const REFRESH_RATE: f32 = 60.0;

pub struct Tv {
    wayland: Wayland,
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
        let wayland = Wayland::connect()?;
        let (w, h) = wayland.screen_size();
        let window = wayland.window(w, h);
        // The video plays beneath it, through the page's hole.
        wayland.set_alpha(window, is_see_through);
        wayland.show(window);
        let egl_window = unsafe { ecore::wl_egl_window_create(wayland.surface(window), w, h) };
        if egl_window.is_null() {
            return Err("no window for EGL".into());
        }
        for key in keys::GRABBED {
            wayland.grab_key(window, key.as_ptr(), ecore::KEYGRAB_TOPMOST);
        }
        Ok(Self {
            wayland,
            window,
            egl_window,
            size: (w as u32, h as u32),
            keys: None,
            handlers: Vec::new(),
        })
    }

    pub fn screen(&self) -> Box<dyn browser::Screen> {
        Box::new(Egl::new(self.wayland.display(), None))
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
            window: self.wayland.id(self.window) as usize,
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
        self.wayland.set_alpha(self.window, is_see_through);
    }

    /// The TV doesn't give the keys back when another window of the app closes, and that window took their releases.
    pub fn focus(&mut self) {
        if let Some(keys) = &mut self.keys {
            keys.held.clear();
        }
        if !self.wayland.activate(self.window) {
            log::warn!("no window activate");
        }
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
        }
        self.wayland.free(self.window);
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
