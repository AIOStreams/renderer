use crate::dl;
use std::ffi::{CStr, CString, c_char, c_int};
use std::ptr::null_mut;

const VIDEO: c_int = 0;

#[repr(C)]
struct Rect {
    x: c_int,
    y: c_int,
    w: c_int,
    h: c_int,
}

type Create = unsafe extern "C" fn(kind: c_int) -> *const c_char;
type Place = unsafe extern "C" fn(id: *const c_char, source: *mut Rect, shown: *mut Rect) -> c_int;
type Destroy = unsafe extern "C" fn(id: *const c_char);

/// SDL-webOS has these from webOS 5, so they're looked up rather than linked.
pub struct VideoWindow {
    id: CString,
    place: Place,
    destroy: Destroy,
}

impl VideoWindow {
    /// On the thread that runs the TV's loop.
    pub fn open() -> Result<Self, String> {
        let process = null_mut();
        let (create, place, destroy) = unsafe {
            (
                dl::function::<Create>(process, c"SDL_webOSCreateExportedWindow")?,
                dl::function::<Place>(process, c"SDL_webOSSetExportedWindow")?,
                dl::function::<Destroy>(process, c"SDL_webOSDestroyExportedWindow")?,
            )
        };
        let id = unsafe { create(VIDEO) };
        if id.is_null() {
            return Err("SDL made no video window".into());
        }
        let id = unsafe { CStr::from_ptr(id) }.to_owned();
        Ok(Self { id, place, destroy })
    }

    pub fn id(&self) -> &str {
        self.id.to_str().unwrap_or_default()
    }

    pub fn place(&self, size: (u32, u32), area: (u32, u32)) -> bool {
        let (w, h) = (size.0.max(1) as f64, size.1.max(1) as f64);
        let scale = (area.0 as f64 / w).min(area.1 as f64 / h);
        let (shown_w, shown_h) = ((w * scale).round() as c_int, (h * scale).round() as c_int);
        let mut source = Rect {
            x: 0,
            y: 0,
            w: w as c_int,
            h: h as c_int,
        };
        let mut shown = Rect {
            x: (area.0 as c_int - shown_w) / 2,
            y: (area.1 as c_int - shown_h) / 2,
            w: shown_w,
            h: shown_h,
        };
        unsafe { (self.place)(self.id.as_ptr(), &mut source, &mut shown) != 0 }
    }
}

impl Drop for VideoWindow {
    fn drop(&mut self) {
        unsafe { (self.destroy)(self.id.as_ptr()) };
    }
}
