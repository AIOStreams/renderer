use super::Rect;
use crate::dl;
use std::ffi::{CStr, CString, c_char, c_int};
use std::ptr::null_mut;

type Create = unsafe extern "C" fn(kind: c_int) -> *const c_char;
type Place = unsafe extern "C" fn(id: *const c_char, source: *mut Rect, shown: *mut Rect) -> c_int;
type Destroy = unsafe extern "C" fn(id: *const c_char);

const VIDEO: c_int = 0;

/// SDL-webOS has these from webOS 5, so they're looked up rather than linked.
pub struct ExportedWindow {
    id: CString,
    place: Place,
    destroy: Destroy,
}

impl ExportedWindow {
    pub(super) fn open() -> Result<Self, String> {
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

    pub(super) fn id(&self) -> &str {
        self.id.to_str().unwrap_or_default()
    }

    pub(super) fn place(&self, size: (u32, u32), mut shown: Rect) {
        let mut source = Rect {
            x: 0,
            y: 0,
            w: size.0.max(1) as c_int,
            h: size.1.max(1) as c_int,
        };
        unsafe { (self.place)(self.id.as_ptr(), &mut source, &mut shown) };
    }
}

impl Drop for ExportedWindow {
    fn drop(&mut self) {
        unsafe { (self.destroy)(self.id.as_ptr()) };
    }
}
