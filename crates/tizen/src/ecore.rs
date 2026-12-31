use std::ffi::{c_char, c_int, c_void};

pub type Ptr = *mut c_void;

pub const KEYGRAB_TOPMOST: c_int = 2;
pub const CALLBACK_PASS_ON: u8 = 1;

/// The start of `Ecore_Event_Key`, which has more after it.
#[repr(C)]
pub struct EventKey {
    pub keyname: *const c_char,
    pub key: *const c_char,
    pub string: *const c_char,
    pub compose: *const c_char,
    pub window: usize,
}

pub type Handler = unsafe extern "C" fn(data: Ptr, kind: c_int, event: Ptr) -> u8;

#[link(name = "ecore_input")]
unsafe extern "C" {
    pub static ECORE_EVENT_KEY_DOWN: c_int;
    pub static ECORE_EVENT_KEY_UP: c_int;
}

#[link(name = "ecore")]
unsafe extern "C" {
    pub fn ecore_event_handler_add(kind: c_int, handler: Handler, data: Ptr) -> Ptr;
    pub fn ecore_event_handler_del(handler: Ptr) -> Ptr;
}

#[link(name = "dl")]
unsafe extern "C" {
    pub fn dlsym(handle: Ptr, name: *const c_char) -> Ptr;
}

// Ecore's own EGL windows came with Tizen 6.0.
#[link(name = "wayland-egl")]
unsafe extern "C" {
    pub fn wl_egl_window_create(surface: Ptr, w: c_int, h: c_int) -> Ptr;
    pub fn wl_egl_window_destroy(window: Ptr);
}
