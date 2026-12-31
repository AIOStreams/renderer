//! Ecore's Wayland windows, from ecore_wl2 or, on Tizen 4, the ecore_wl before it: the host loads whichever the TV
//! has.
use crate::ecore::{Ptr, dlsym};
use std::ffi::{CString, c_char, c_int};
use std::ptr::{null, null_mut};

type Call = unsafe extern "C" fn(Ptr);

enum Calls {
    Wl2 {
        display: Ptr,
        display_get: unsafe extern "C" fn(Ptr) -> Ptr,
        screen_size_get: unsafe extern "C" fn(Ptr, *mut c_int, *mut c_int),
        window_new: unsafe extern "C" fn(Ptr, Ptr, c_int, c_int, c_int, c_int) -> Ptr,
        surface_get: unsafe extern "C" fn(Ptr) -> Ptr,
        display_disconnect: Call,
    },
    Wl {
        display_get: unsafe extern "C" fn() -> Ptr,
        screen_size_get: unsafe extern "C" fn(*mut c_int, *mut c_int),
        window_new: unsafe extern "C" fn(Ptr, c_int, c_int, c_int, c_int, c_int) -> Ptr,
        surface_create: unsafe extern "C" fn(Ptr) -> Ptr,
    },
}

pub struct Wayland {
    calls: Calls,
    shutdown: unsafe extern "C" fn() -> c_int,
    id_get: unsafe extern "C" fn(Ptr) -> c_int,
    alpha_set: unsafe extern "C" fn(Ptr, u8),
    show: Call,
    free: Call,
    keygrab_set: unsafe extern "C" fn(Ptr, *const c_char, c_int, c_int, c_int, c_int) -> u8,
    activate: Option<Call>,
}

/// `ECORE_WL_WINDOW_BUFFER_TYPE_EGL_WINDOW`.
const EGL_WINDOW: c_int = 0;

fn find<T: Copy>(name: &str) -> Option<T> {
    let name = CString::new(name).ok()?;
    let at = unsafe { dlsym(null_mut(), name.as_ptr()) };
    (!at.is_null()).then(|| unsafe { std::mem::transmute_copy(&at) })
}

fn need<T: Copy>(name: &str) -> Result<T, String> {
    find(name).ok_or_else(|| format!("no {name}"))
}

impl Wayland {
    pub fn connect() -> Result<Self, String> {
        let is_wl2 = find::<Call>("ecore_wl2_init").is_some();
        let prefix = if is_wl2 { "ecore_wl2" } else { "ecore_wl" };
        let own = |name: &str| format!("{prefix}_{name}");
        let calls = unsafe {
            if is_wl2 {
                let init: unsafe extern "C" fn() -> c_int = need("ecore_wl2_init")?;
                if init() <= 0 {
                    return Err("no Wayland".into());
                }
                let connect: unsafe extern "C" fn(*const c_char) -> Ptr =
                    need("ecore_wl2_display_connect")?;
                let display = connect(null());
                if display.is_null() {
                    return Err("no Wayland display".into());
                }
                Calls::Wl2 {
                    display,
                    display_get: need("ecore_wl2_display_get")?,
                    screen_size_get: need("ecore_wl2_display_screen_size_get")?,
                    window_new: need("ecore_wl2_window_new")?,
                    surface_get: need("ecore_wl2_window_surface_get")?,
                    display_disconnect: need("ecore_wl2_display_disconnect")?,
                }
            } else {
                let init: unsafe extern "C" fn(*const c_char) -> c_int = need("ecore_wl_init")?;
                if init(null()) <= 0 {
                    return Err("no Wayland".into());
                }
                Calls::Wl {
                    display_get: need("ecore_wl_display_get")?,
                    screen_size_get: need("ecore_wl_screen_size_get")?,
                    window_new: need("ecore_wl_window_new")?,
                    surface_create: need("ecore_wl_window_surface_create")?,
                }
            }
        };
        Ok(Self {
            calls,
            shutdown: need(&own("shutdown"))?,
            id_get: need(&own("window_id_get"))?,
            alpha_set: need(&own("window_alpha_set"))?,
            show: need(&own("window_show"))?,
            free: need(&own("window_free"))?,
            keygrab_set: need(&own("window_keygrab_set"))?,
            activate: find(&own("window_activate")),
        })
    }

    /// The `wl_display`, for EGL.
    pub fn display(&self) -> Ptr {
        unsafe {
            match self.calls {
                Calls::Wl2 {
                    display,
                    display_get,
                    ..
                } => display_get(display),
                Calls::Wl { display_get, .. } => display_get(),
            }
        }
    }

    pub fn screen_size(&self) -> (c_int, c_int) {
        let (mut w, mut h) = (0, 0);
        unsafe {
            match self.calls {
                Calls::Wl2 {
                    display,
                    screen_size_get,
                    ..
                } => screen_size_get(display, &mut w, &mut h),
                Calls::Wl {
                    screen_size_get, ..
                } => screen_size_get(&mut w, &mut h),
            }
        }
        (w, h)
    }

    pub fn window(&self, w: c_int, h: c_int) -> Ptr {
        unsafe {
            match self.calls {
                Calls::Wl2 {
                    display,
                    window_new,
                    ..
                } => window_new(display, null_mut(), 0, 0, w, h),
                Calls::Wl {
                    window_new,
                    surface_create,
                    ..
                } => {
                    let window = window_new(null_mut(), 0, 0, w, h, EGL_WINDOW);
                    // Its alpha is set on a surface it only makes when asked.
                    surface_create(window);
                    window
                }
            }
        }
    }

    /// The window's `wl_surface`, once shown.
    pub fn surface(&self, window: Ptr) -> Ptr {
        unsafe {
            match self.calls {
                Calls::Wl2 { surface_get, .. } => surface_get(window),
                Calls::Wl { surface_create, .. } => surface_create(window),
            }
        }
    }

    pub fn id(&self, window: Ptr) -> c_int {
        unsafe { (self.id_get)(window) }
    }

    pub fn set_alpha(&self, window: Ptr, alpha: bool) {
        unsafe { (self.alpha_set)(window, alpha as u8) }
    }

    pub fn show(&self, window: Ptr) {
        unsafe { (self.show)(window) }
    }

    pub fn grab_key(&self, window: Ptr, key: *const c_char, mode: c_int) {
        unsafe { (self.keygrab_set)(window, key, 0, 0, 0, mode) };
    }

    /// False on a TV whose Ecore can't.
    pub fn activate(&self, window: Ptr) -> bool {
        self.activate
            .map(|activate| unsafe { activate(window) })
            .is_some()
    }

    pub fn free(&self, window: Ptr) {
        unsafe { (self.free)(window) }
    }
}

impl Drop for Wayland {
    fn drop(&mut self) {
        unsafe {
            if let Calls::Wl2 {
                display,
                display_disconnect,
                ..
            } = self.calls
            {
                display_disconnect(display);
            }
            (self.shutdown)();
        }
    }
}
