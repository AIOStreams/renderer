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

#[link(name = "ecore_wl2")]
unsafe extern "C" {
    pub fn ecore_wl2_init() -> c_int;
    pub fn ecore_wl2_shutdown() -> c_int;
    pub fn ecore_wl2_display_connect(name: *const c_char) -> Ptr;
    pub fn ecore_wl2_display_disconnect(display: Ptr);
    pub fn ecore_wl2_display_get(display: Ptr) -> Ptr;
    pub fn ecore_wl2_display_screen_size_get(display: Ptr, w: *mut c_int, h: *mut c_int);
    pub fn ecore_wl2_window_new(
        display: Ptr,
        parent: Ptr,
        x: c_int,
        y: c_int,
        w: c_int,
        h: c_int,
    ) -> Ptr;
    pub fn ecore_wl2_window_id_get(window: Ptr) -> c_int;
    pub fn ecore_wl2_window_surface_get(window: Ptr) -> Ptr;
    pub fn ecore_wl2_window_alpha_set(window: Ptr, alpha: u8);
    pub fn ecore_wl2_window_show(window: Ptr);
    pub fn ecore_wl2_window_free(window: Ptr);
    pub fn ecore_wl2_window_keygrab_set(
        window: Ptr,
        key: *const c_char,
        modifiers: c_int,
        not_modifiers: c_int,
        priority: c_int,
        mode: c_int,
    ) -> u8;
}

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
